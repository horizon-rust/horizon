//! The `held_item_transform` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// An extra pose for the item a humanoid holds, in third person (`ItemInHandLayer.renderArmWithItem`
    /// after the hand translation, before `ItemRenderer.render`; what a Java mod's `adjustArm(poseStack)`
    /// mixin does). Asked for each non-empty held stack of the window's own player, remote players
    /// and humanoid mobs when they are drawn, only while a mod listens. `right_arm` is the physical
    /// arm that holds `stack`. `humanoid` is the same borrowed view `get_arm_pose` gets (both held
    /// stacks, the selected arm poses after `get_arm_pose` and `arm_pose_transform` answered).
    /// `transform` starts as the identity: a row-major 3x4 matrix (12 floats, the translation in
    /// entries 3, 7 and 11, in blocks) that the game multiplies onto the hand's pose, so the item's
    /// own `thirdperson_*` display follows it. Write the whole matrix; a listener that does not
    /// care leaves it. A non-finite matrix is ignored. Listeners run in registration order, each
    /// seeing the previous one's `transform`. Client-side. Diverges from upstream: new hook.
    #[hook(
        side = "client",
        contract = "listen",
        neoforge = "none (vanilla ItemInHandLayer.renderArmWithItem; Java mods mix into it)"
    )]
    fn held_item_transform();
}
