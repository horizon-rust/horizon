//! Opt-in `[tick_guards]` limits (`server.toml`), read by both `horizon-server` and the dedicated
//! game engine (`horizon-client --dedicated`).
//!
//! Every key is unset by default, which keeps vanilla's behavior. A set key bounds what one kind of
//! lag machine may cost a tick.

use serde::{Deserialize, Deserializer, Serialize};
use std::ops::RangeInclusive;

/// Declares the keys: each an `i32` that may be unset, refused outside its range.
macro_rules! tick_guards {
    ($($(#[$doc:meta])* $key:ident: $range:expr;)*) => {
        /// `[tick_guards]`: opt-in limits on the work of a tick. Every key unset is vanilla.
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
        pub struct TickGuards {
            $($(#[$doc])* #[serde(skip_serializing_if = "Option::is_none")] pub $key: Option<i32>,)*
        }

        /// The values the key `name` takes, `None` for an unknown key.
        pub fn range(name: &str) -> Option<RangeInclusive<i64>> {
            $(if name == stringify!($key) {
                return Some($range);
            })*
            None
        }

        impl<'de> Deserialize<'de> for TickGuards {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                #[derive(Default, Deserialize)]
                #[serde(default, deny_unknown_fields)]
                struct Keys {
                    $($key: Option<i64>,)*
                }
                let keys = Keys::deserialize(deserializer)?;
                Ok(Self {
                    $($key: within(stringify!($key), keys.$key, $range).map_err(serde::de::Error::custom)?,)*
                })
            }
        }
    };
}

tick_guards! {
    /// Ticks an awake hopper waits after a try that moved nothing, where vanilla tries again the next
    /// tick: up to the eight it waits after a move.
    hopper_miss_cooldown_ticks: 1..=8;
    /// Scheduled block ticks, and as many fluid ticks, a level runs in one tick (`ServerLevel`'s
    /// `MAX_SCHEDULED_TICKS_PER_TICK`, 65,536). The rest stay due for the next tick.
    scheduled_ticks_per_tick: 1024..=65536;
    /// Chunks of one level `/forceload` may hold loaded at once.
    max_forced_chunks: 1..=1_000_000;
    /// Ticks an arrow may stay in flight before it is removed. Vanilla only counts the ones it is stuck.
    arrow_flight_life_ticks: 1200..=72000;
    /// Ticks a Loyalty trident stuck in a block waits for an owner who isn't there before it drops as an item.
    trident_orphan_timeout_ticks: 1200..=1_728_000;
    /// The lowest `Age` a dropped item keeps: an item that never ages (-32,768) is raised to it.
    item_age_floor: -32767..=0;
    /// As `chat-spam-threshold-seconds`, for sign texts: each counts a second, and a player who isn't an
    /// operator is kicked at this many.
    sign_spam_threshold_seconds: 2..=600;
    /// The same for saved and signed books.
    book_spam_threshold_seconds: 2..=600;
}

impl TickGuards {
    /// Whether every limit is unset, as in vanilla.
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

fn within(
    key: &str,
    value: Option<i64>,
    range: RangeInclusive<i64>,
) -> Result<Option<i32>, String> {
    let Some(value) = value else { return Ok(None) };
    i32::try_from(value)
        .ok()
        .filter(|_| range.contains(&value))
        .map(Some)
        .ok_or_else(|| {
            format!(
                "{key} = {value} is not within {} to {}",
                range.start(),
                range.end()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::{TickGuards, range};

    #[test]
    fn unset_is_vanilla_and_values_are_checked() {
        let unset: TickGuards = toml::from_str("").unwrap();
        assert!(unset.is_default());
        assert_eq!(toml::to_string(&unset).unwrap(), "");

        let text = "hopper_miss_cooldown_ticks = 8\n";
        let set: TickGuards = toml::from_str(text).unwrap();
        assert_eq!(set.hopper_miss_cooldown_ticks, Some(8));
        assert!(!set.is_default());
        assert_eq!(toml::to_string(&set).unwrap(), text);

        for bad in [
            "hopper_miss_cooldown_ticks = 0",
            "hopper_miss_cooldown_ticks = 9",
            "hopper_miss_cooldown_ticks = true",
            "hopper_miss_cooldown = 8",
        ] {
            assert!(toml::from_str::<TickGuards>(bad).is_err(), "{bad}");
        }
        assert_eq!(range("hopper_miss_cooldown_ticks"), Some(1..=8));
        assert_eq!(range("hopper_miss_cooldown"), None);
    }
}
