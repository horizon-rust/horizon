//! Draw only the block models of this level. A mesh with block entities but no
//! terrain (for example a lone chest) has no GPU terrain buffer to walk.
use super::{entity_draw::MAX_VERTICES, worlds::ViewedWorld};
use crate::game::{Game, camera_rotation, rolled_camera};
use glam::{DVec3, Vec3};
use horizon_client::{
    banner,
    block_entity_render::{AnimKind, BlockAnim, Scene},
    camera::CameraType,
    containers::BlockEntity,
    mesher::{SectionMesh, Vertex},
    streaming::in_view_distance,
};
use horizon_client_render::render_views::WorldView;

impl Game<'_> {
    pub(super) fn viewed_block_geometry<'a>(
        &self,
        level: &ViewedWorld,
        sections: impl Iterator<Item = ((i32, i32, i32), &'a SectionMesh)>,
        view: &WorldView,
        partial: f32,
        far: f32,
        out: &mut Vec<Vertex>,
    ) {
        let world = &level.world;
        let frustum = view.frustum(far);
        let camera = view.camera;
        let column = (camera.x.floor() as i32 >> 4, camera.z.floor() as i32 >> 4);
        let mut visible = Vec::new();
        for (key @ (x, y, z), mesh) in sections {
            if mesh.block_entities.is_empty()
                || !in_view_distance(column, self.streaming.radius, x, z)
            {
                continue;
            }
            let origin = DVec3::new(
                f64::from(x) * 16.0,
                f64::from(world.shape.min_y + 16 * y),
                f64::from(z) * 16.0,
            ) - camera;
            let min = origin.as_vec3();
            if frustum.intersects(min - Vec3::ONE, min + Vec3::splat(17.0)) {
                visible.push(((origin + 8.0).length_squared(), key, mesh));
            }
        }
        if visible.is_empty() {
            return;
        }
        visible.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let at = |[x, y, z]: [i32; 3]| world.block_entities.get(&(x, y, z));
        let scene = Scene {
            camera,
            spyglass_outline: false,
            orientation: rolled_camera(
                camera_rotation(CameraType::FirstPerson, view.yaw, view.pitch),
                view.roll,
            ),
            anim: &|pos, kind| {
                let mut anim = BlockAnim {
                    gateway: (i64::MAX, 0),
                    ..Default::default()
                };
                match kind {
                    AnimKind::Shulker => {
                        if let Some(lid) = world.shulkers.get(&pos) {
                            anim.shulker = (lid.progress, lid.progress_old);
                        }
                    }
                    AnimKind::Gateway => {
                        if let Some(BlockEntity::EndGateway(gateway)) = at(pos) {
                            anim.gateway.0 = gateway.age;
                        }
                    }
                    _ => {}
                }
                anim
            },
            texts: None,
            partial,
            game_time: world.game_time,
            max_y: world.shape.max_y() - 1,
            world,
            sprites: &self.gui.atlas.sprites,
            emissive: &self.gui.atlas.emissive,
            translucent_sprites: &self.gui.atlas.translucent,
            atlas_revision: self.gui.atlas.revision,
            nether: level.nether_shading,
            lid: &|_| 0.0,
            sign: &|pos| match at(pos) {
                Some(BlockEntity::Sign(sign)) => Some(sign),
                _ => None,
            },
            sign_revision: None,
            banner: &|pos, visit| {
                if let Some(BlockEntity::Banner(b)) = at(pos) {
                    let banners = self.active_banners();
                    for layer in b.layers.iter().take(16) {
                        visit(
                            &banners.layer_texture_cow(layer),
                            banner::dye_rgb(&layer.color),
                        );
                    }
                }
            },
            skull: &|pos| {
                let BlockEntity::Skull(skull) = at(pos)? else {
                    return None;
                };
                let skin = skull.skin.as_ref()?;
                let sprite = skin
                    .download
                    .as_ref()
                    .map(|(_, name)| name.as_str())
                    .filter(|name| self.gui.atlas.sprites.contains_key(*name))
                    .unwrap_or(skin.fallback);
                Some(sprite.to_owned())
            },
            glyph: &|c| self.gui.atlas.glyph_cell(c),
            glyphs: (
                self.gui.atlas.font.epoch(),
                horizon_client::lang::generation(),
            ),
            font: Some(&self.gui.atlas.font),
            dynamic_visible: Some(&|_, _, lo, hi| {
                frustum.intersects((lo - camera).as_vec3(), (hi - camera).as_vec3())
            }),
            // Detached views cannot submit draws through the live world’s hook.
            submission: None,
            simple_from: 0,
        };
        let blocks = visible
            .into_iter()
            .flat_map(|(_, _, mesh)| mesh.block_entities.iter());
        self.res
            .block_entity_render()
            .render_viewed(&scene, blocks, out, MAX_VERTICES);
    }
}
