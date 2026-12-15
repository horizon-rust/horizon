//! Where the rain falls and who stands in it, as mods may change it: the entry points of the
//! `is_raining_at`, `entity_in_rain` and `can_see_sky` hooks for code that has no `Game`
//! (mobs, arrows), each fired with the loop context of the side that ticks.
use horizon_world::native_load_context::LoopContext;

/// `Level.isRainingAt(pos)` is about to be answered. `raining` starts empty (vanilla's
/// answer stands); a mod sets it to answer instead. Fires on replayed ticks too.
#[inline(never)]
pub fn native_is_raining_at(
    context: &LoopContext,
    dimension: &str,
    pos: [i32; 3],
    raining: &mut Option<bool>,
) {
    crate::native_client_hooks::is_raining_at(context, dimension, pos, raining);
}

/// `Entity.isInRain` for `entity` (of `kind`) at `pos` is about to be answered; `vanilla` is the
/// vanilla answer. `in_rain` starts empty (vanilla stands); a mod sets it to answer instead.
#[inline(never)]
pub fn native_entity_in_rain(
    context: &LoopContext,
    dimension: &str,
    entity: u32,
    kind: &str,
    pos: [f64; 3],
    vanilla: bool,
    in_rain: &mut Option<bool>,
) {
    crate::native_client_hooks::entity_in_rain(
        context, dimension, entity, kind, pos, vanilla, in_rain,
    );
}

/// `canSeeSky(pos)` answered true; `sees` starts true and a mod sets it false to shelter `pos`.
#[inline(never)]
pub fn native_can_see_sky(
    context: &LoopContext,
    dimension: &str,
    pos: [i32; 3],
    sees: &mut bool,
) {
    crate::native_client_hooks::can_see_sky(context, dimension, pos, sees);
}

/// The answer a mod gives for rain at `pos`, if any.
pub fn mod_rain_at(context: &LoopContext, dimension: &str, pos: [i32; 3]) -> Option<bool> {
    let mut raining = None;
    native_is_raining_at(context, dimension, pos, &mut raining);
    raining
}

/// Whether `pos` still sees the sky once mods have had their say (call it only when vanilla's
/// answer is true).
pub fn mod_sees_sky(context: &LoopContext, dimension: &str, pos: [i32; 3]) -> bool {
    let mut sees = true;
    native_can_see_sky(context, dimension, pos, &mut sees);
    sees
}

/// `Entity.isInRain` as mods answer it: `vanilla` unless a mod decides.
pub fn entity_in_rain(
    context: &LoopContext,
    dimension: &str,
    entity: u32,
    kind: &str,
    pos: [f64; 3],
    vanilla: bool,
) -> bool {
    let mut in_rain = None;
    native_entity_in_rain(context, dimension, entity, kind, pos, vanilla, &mut in_rain);
    in_rain.unwrap_or(vanilla)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no mod answering (hooks absent or silent), vanilla answers stand.
    #[test]
    fn without_an_answer_vanilla_stands() {
        let context = crate::test_resources::server_loop_context();
        assert_eq!(mod_rain_at(context, "minecraft:overworld", [1, 64, 2]), None);
        assert!(mod_sees_sky(context, "minecraft:overworld", [1, 64, 2]));
        assert!(entity_in_rain(context, "minecraft:overworld", 7, "minecraft:cow", [0.0; 3], true));
        assert!(!entity_in_rain(context, "minecraft:overworld", 7, "minecraft:cow", [0.0; 3], false));
    }
}
