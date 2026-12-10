//! Mutes on the server side (docs/mutes.md): a muted player's chat and message commands reach nobody,
//! and they are told why in private. The list is `horizon_server_files::mutes`, set on dedicated
//! servers; the commands that change it are the gameplay's (`game/administration/mutes.rs`).
use super::{Hub, chat::now_millis};
use horizon_core::nbt::{JavaString, Tag};
use horizon_protocol::{
    packets::play::{self, Clientbound as C},
    text::literal,
};
use horizon_server_files::{
    duration::duration_text,
    mutes::{Mute, MuteList},
};

/// The server's mutes, shared by its hub and the hubs of its regions: a region
/// refuses its own players' chat on its own thread, against the server's list.
pub type SharedMutes = std::sync::Arc<std::sync::Mutex<MuteList>>;

fn locked(mutes: &SharedMutes) -> std::sync::MutexGuard<'_, MuteList> {
    mutes
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What a muted player reads: when they try to chat, and when they are muted.
pub fn muted_notice(mute: &Mute, now: i64) -> String {
    let time = match mute.until {
        // "2 more minutes".
        Some(until) => format!(
            "for {}",
            duration_text(until - now).replacen(' ', " more ", 1)
        ),
        None => "until an operator unmutes you".into(),
    };
    match &mute.reason {
        Some(why) => format!("You're muted {time}: {why}."),
        None => format!("You're muted {time}."),
    }
}

/// The notice in red.
fn red(text: &str) -> Tag {
    let mut t = literal(text);
    if let Tag::Compound(map) = &mut t {
        map.insert(
            JavaString::from("color"),
            Tag::String(JavaString::from("red")),
        );
    }
    t
}

impl Hub {
    /// The mutes list (dedicated servers); `None` turns them off.
    pub fn set_mutes(&mut self, mutes: Option<MuteList>) {
        self.mutes = mutes.map(|m| std::sync::Arc::new(std::sync::Mutex::new(m)));
    }

    /// Whether guest `i` is muted now.
    pub fn is_guest_muted(&self, i: usize) -> bool {
        let uuid = self.guests[i].uuid;
        self.mutes
            .as_ref()
            .is_some_and(|m| locked(m).get(uuid, now_millis()).is_some())
    }

    /// Whether guest `i` is muted, telling them so: what they sent to chat goes nowhere.
    pub fn refuse_muted(&self, i: usize) -> bool {
        let (uuid, now) = (self.guests[i].uuid, now_millis());
        let text = self
            .mutes
            .as_ref()
            .and_then(|m| locked(m).get(uuid, now).map(|mute| muted_notice(mute, now)));
        let Some(text) = text else {
            return false;
        };
        self.guests[i].send(&C::SystemChat(play::SystemChat {
            content: red(&text),
            overlay: false,
        }));
        true
    }

    /// Mutes the player and tells them if they are here. False where the server keeps no mutes.
    pub fn mute(
        &mut self,
        uuid: u128,
        name: &str,
        until: Option<i64>,
        by: &str,
        reason: Option<String>,
    ) -> bool {
        let Some(shared) = self.mutes.clone() else {
            return false;
        };
        let now = now_millis();
        let text = {
            let mut mutes = locked(&shared);
            mutes.mute(uuid, name, until, by, reason);
            mutes.get(uuid, now).map(|m| muted_notice(m, now))
        };
        if let Some(text) = text {
            for g in self.guests.iter().filter(|g| g.uuid == uuid) {
                g.send(&C::SystemChat(play::SystemChat {
                    content: red(&text),
                    overlay: false,
                }));
            }
        }
        true
    }

    /// The mutes in force at `now`, by name.
    pub fn active_mutes(&self, now: i64) -> Vec<Mute> {
        self.mutes.as_ref().map_or_else(Vec::new, |m| {
            locked(m).active(now).into_iter().cloned().collect()
        })
    }

    /// Lifts `name`'s mute: the name as it was muted, if they were.
    pub fn unmute(&mut self, name: &str) -> Option<String> {
        self.mutes.as_ref().and_then(|m| locked(m).unmute(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_muted_player_reads_how_long_and_why() {
        let now = 1_000_000;
        let mute = |until, reason: Option<&str>| Mute {
            uuid: String::new(),
            name: "Ann".into(),
            until,
            by: Some("Op".into()),
            reason: reason.map(Into::into),
        };
        assert_eq!(
            muted_notice(&mute(Some(now + 61_000), None), now),
            "You're muted for 2 more minutes."
        );
        assert_eq!(
            muted_notice(&mute(None, Some("spam")), now),
            "You're muted until an operator unmutes you: spam."
        );
        assert_eq!(
            muted_notice(&mute(Some(now + 7_200_000), None), now),
            "You're muted for 2 more hours."
        );
    }
}
