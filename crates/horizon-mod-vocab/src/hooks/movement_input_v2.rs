//! The `movement_input_v2` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// Local player movement input, after reading it and before applying it, with
    /// sprint left to the game. All seven keys are independent; opposing
    /// direction keys cancel. If any direction key changes, its keyboard
    /// direction replaces axis edits and controller input. Otherwise axis edits
    /// stand and update packet flags. `sprint` is the sprint key (NeoForge's
    /// `Input.sprint`): vanilla's latch, double tap and eligibility read it, so
    /// a listener that leaves it alone changes nothing about sprinting. Set
    /// `hold_sprint_off` to stop an existing sprint and allow none this tick.
    /// Asked before `movement_input`, whose listeners still take over sprint. A
    /// mod subscribing to both hooks hears only this one.
    #[notes = r#"## Editing movement without taking over sprint

Use `movement_input_v2(host, event)` to read the movement keys or change movement while sprint keeps working as vanilla does, double tap included. `event.sprint` is the sprint key: set it true to press it, false to release it. An earlier sprint can stay latched after a release. Set `event.hold_sprint_off` to stop sprinting and allow none this tick.

A mod that implements both `movement_input` and `movement_input_v2` hears only `movement_input_v2`. Listeners of the original `movement_input`, in other mods, run afterwards, see these edits and keep their sprint control: with one enabled, a final false `sprint` holds sprint off."#]
    #[hook(
        side = "client",
        contract = "listen",
        replaces = "movement_input",
        neoforge = "MovementInputUpdateEvent",
        cancellable = false
    )]
    fn movement_input_v2(
        forward: &mut f32,
        strafe: &mut f32,
        jump: &mut bool,
        sneak: &mut bool,
        forward_key: &mut bool,
        backward_key: &mut bool,
        left_key: &mut bool,
        right_key: &mut bool,
        sprint: &mut bool,
        hold_sprint_off: &mut bool,
    );
}
