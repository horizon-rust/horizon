use super::*;

impl Game<'_> {
    /// After a living humanoid model is posed and before its model or layers are drawn.
    pub(in crate::game) fn native_render_living_model(
        &self,
        entity: &MobRender<'_>,
        parts: &mut PosedParts,
    ) {
        self.fire_render_living_model(entity, parts);
    }
}
