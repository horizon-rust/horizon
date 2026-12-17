//! `LivingEntityRenderer.submit` for an invisible body its viewer still sees.
use super::{
    Atlas, Mob, MobData, Part, Species, WornArmor, base_transform, body_color,
    render_visible_with_modifier, render_with_hidden_and_modifier,
};
use crate::mesher::Vertex;

/// `Entity.isInvisibleTo` is false for a spectator, and for a teammate of a
/// team that sees friendly invisibles, so the body it cannot show as visible
/// draws `forceTransparent`: `RenderTypes.entityTranslucentCull` at `baseColor`
/// 654311423, `ARGB.multiply`ed with `getModelTint` (`body_color`), and its
/// layers draw as on any invisible body: the ones that check `state.isInvisible`
/// stay hidden ([`super::layers`]).
#[allow(clippy::too_many_arguments)]
pub fn render_seen_invisible(
    m: &Mob,
    alpha: f32,
    camera: glam::DVec3,
    atlas: Atlas,
    light: u32,
    data: &MobData,
    worn: &WornArmor,
    extra: &[(&Part, [f32; 4], u32, u32, bool)],
    hidden: mod_api::HiddenParts,
    parts: Option<&mut Option<mod_api::PosedParts>>,
    out: &mut Vec<Vertex>,
) {
    render_seen_invisible_and_modifier(
        m, alpha, camera, atlas, light, data, worn, extra, hidden, parts, out, None,
    );
}

/// [`render_seen_invisible`] with a callback that may change a humanoid model's
/// posed parts before its body and layers are drawn.
#[allow(clippy::too_many_arguments)]
pub fn render_seen_invisible_and_modifier(
    m: &Mob,
    alpha: f32,
    camera: glam::DVec3,
    atlas: Atlas,
    light: u32,
    data: &MobData,
    worn: &WornArmor,
    extra: &[(&Part, [f32; 4], u32, u32, bool)],
    hidden: mod_api::HiddenParts,
    parts: Option<&mut Option<mod_api::PosedParts>>,
    out: &mut Vec<Vertex>,
    modifier: Option<&mut dyn FnMut(&mut mod_api::PosedParts)>,
) {
    // `IllusionerRenderer.isBodyVisible` is true always: an invisible illusioner
    // draws its mirrors in the normal render type, not a translucent body.
    if m.species() == Species::Illusioner {
        render_with_hidden_and_modifier(
            m, alpha, camera, atlas, light, data, worn, extra, hidden, parts, out, modifier,
        );
        return;
    }
    let tint = (body_color(m, alpha) & 0x00FF_FFFF) | 0x2600_0000;
    render_visible_with_modifier(
        m,
        alpha,
        base_transform(m, alpha, camera),
        atlas,
        light,
        data,
        worn,
        extra,
        Some(tint),
        hidden,
        parts,
        out,
        None,
        modifier,
    );
}
