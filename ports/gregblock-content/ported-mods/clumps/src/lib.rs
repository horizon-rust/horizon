//! Server-side XP orb grouping for Horizon.
//!
//! The 1.12.2 Clumps implementation replaces vanilla XP orbs with a custom entity. Horizon's
//! current mod API has no custom orb renderer, so this port uses its native merge hooks and keeps
//! the accumulated XP in one ordinary orb. Equal-value orbs keep Horizon's built-in count path;
//! different values are combined into one value when the save format can represent the total.
use mod_api::{self, ExperienceOrbCanMergeEvent, ExperienceOrbMergeEvent, Flow, Hooks, ServerHost};

#[derive(Default)]
struct Clumps;

#[mod_api::horizon_mod]
impl Hooks for Clumps {
    /// Let nearby orbs with different point values reach the merge callback. Equal-value merges
    /// already use Horizon's compact native count representation.
    fn experience_orb_can_merge(
        &self,
        _: &mut dyn ServerHost,
        event: &mut ExperienceOrbCanMergeEvent<'_>,
    ) {
        if event.into_value != event.from_value {
            event.can_merge = true;
        }
    }

    /// Store the exact combined point value in one orb. Values are a signed short in world saves;
    /// when the total cannot fit, cancel this merge and leave both orbs intact.
    fn experience_orb_merge(
        &self,
        host: &mut dyn ServerHost,
        event: &mut ExperienceOrbMergeEvent<'_>,
    ) -> Flow {
        let total = i64::from(event.into_value) * i64::from(event.into_count)
            + i64::from(event.from_value) * i64::from(event.from_count);
        if !(i16::MIN as i64..=i16::MAX as i64).contains(&total) {
            return Flow::Cancel;
        }

        if host.set_experience_orb(
            event.dimension,
            event.into,
            Some(total as i32),
            Some(1),
            None,
        ) {
            Flow::Continue
        } else {
            Flow::Cancel
        }
    }
}
