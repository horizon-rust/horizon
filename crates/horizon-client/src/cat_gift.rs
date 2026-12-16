//! A tamed cat's morning gift roll, as mods may change it: the entry point of the
//! `cat_gift_chance` hook for the mob code (no `Game` there), fired with the loop context of
//! the side that ticks the cat.
use horizon_world::native_load_context::LoopContext;

/// `Cat.CatRelaxOnOwnerGoal.stop` is about to roll for the morning gift against `vanilla`.
/// `chance` starts empty (vanilla stands); a mod sets it to roll against another chance.
#[inline(never)]
pub fn native_cat_gift_chance(
    context: &LoopContext,
    dimension: &str,
    entity: u32,
    pos: [f64; 3],
    vanilla: f32,
    chance: &mut Option<f32>,
) {
    crate::native_client_hooks::cat_gift_chance(context, dimension, entity, pos, vanilla, chance);
}

/// The chance the gift roll uses once mods have had their say: `vanilla` unless one answers
/// (clamped to 0..=1).
pub fn cat_gift_chance(
    context: &LoopContext,
    dimension: &str,
    entity: u32,
    pos: [f64; 3],
    vanilla: f32,
) -> f32 {
    let mut chance = None;
    native_cat_gift_chance(context, dimension, entity, pos, vanilla, &mut chance);
    chance.map_or(vanilla, |c: f32| {
        if c.is_nan() {
            vanilla
        } else {
            c.clamp(0.0, 1.0)
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mod's answer replaces the vanilla chance for its cat; a cat it does not answer for keeps
    /// vanilla's.
    #[test]
    fn a_mods_answer_replaces_the_chance_for_its_cat_only() {
        crate::native_client_hooks::test_hooks::install();
        let context = crate::test_resources::server_loop_context();
        assert_eq!(
            cat_gift_chance(context, "minecraft:overworld", 7, [0.0; 3], 0.7),
            0.7
        );
        assert_eq!(
            cat_gift_chance(context, "minecraft:overworld", 4242, [0.0; 3], 0.7),
            1.0
        );
    }
}
