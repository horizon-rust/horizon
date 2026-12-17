//! The `render_living_model` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

// Keep this additive hook after the existing unnumbered declarations so retained wire records stay stable.
// catalog-order: append

pub trait Hooks {
    /// After a living humanoid model is posed (`HumanoidModel.setupAnim`, including
    /// `PlayerModel.setupAnim`) and before its model or layers draw. `entity` is the
    /// living render state used for the pose; `parts` contains the head, hat, body,
    /// arms and legs the model has. Change a part's [`PosedPart::pose`] or
    /// [`PosedPart::visible`] to change the model and the layers that share its
    /// pose. Asked once per rendered living humanoid entity and frame, after the
    /// existing living and player pre hooks. No event is sent for non-humanoid
    /// models. Native and wasm listeners receive the same fixed-size value.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "HumanoidModel.setupAnim"
    )]
    fn render_living_model();
}
