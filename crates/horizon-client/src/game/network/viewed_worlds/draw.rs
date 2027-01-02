//! Prepare a world view of another level without entering it. The renderer asks the mods
//! once, then the game supplies the exact views accepted in that frame. A closed and reopened
//! dimension has the same key but a new world id and an empty set of meshes.
use super::worlds::ViewedWorld;
use crate::game::{Game, level_can_have_weather, render_tick::sample_camera_sky};
use horizon_client::{
    camera, environment,
    fog::{self, FogInputs, FogType},
    gfx::ViewedFrame,
};
use horizon_client_render::render_views::WorldView;
use horizon_world::dimension_type::Skybox;

impl Game<'_> {
    pub(in crate::game) fn stage_viewed_levels(&mut self, alpha: f32, title: bool, far: f32) {
        let (Some(remote), Some(renderer)) = (&self.remote, &self.renderer) else {
            return;
        };
        let viewed = &remote.viewed;
        if viewed.worlds.is_empty()
            || (viewed.wanted.is_empty() && renderer.viewed_views().next().is_none())
        {
            return;
        }
        let frames: Vec<_> = renderer
            .viewed_views()
            .filter(|_| !title)
            .filter_map(|(index, key, view)| {
                let (_, level) = viewed.worlds.values().find(|(_, w)| w.key == key)?;
                Some((
                    index,
                    key,
                    level.id,
                    self.viewed_frame(level, &view, alpha, far),
                ))
            })
            .collect();

        let viewed = &mut self.remote.as_mut().expect("client").viewed;
        // Don't keep models or their animation state when the last view goes away.
        for (_, level) in viewed.worlds.values_mut() {
            if viewed.wanted.contains(&level.key) && !frames.iter().any(|f| f.2 == level.id) {
                level.entities.clear_models();
            }
        }
        viewed.wanted.clear();
        if frames.is_empty() {
            return;
        }
        let renderer = self.renderer.as_mut().expect("drawing");
        if let Some(meshing) = &mut viewed.meshing {
            renderer.sync_viewed_sections(meshing, |id| frames.iter().any(|f| f.2 == id));
        }
        for (index, key, id, frame) in frames {
            viewed.wanted.insert(key);
            renderer.stage_viewed_frame(index, frame, viewed.meshing.as_ref(), id);
        }
    }

    fn viewed_frame(
        &self,
        level: &ViewedWorld,
        view: &WorldView,
        partial: f32,
        far: f32,
    ) -> ViewedFrame {
        let world = &level.world;
        let facts = level.facts();
        let environment = level
            .environment
            .as_ref()
            .map(|e| e.view())
            .or_else(|| self.pack.environment_of(&level.level))
            .unwrap_or_else(|| self.res.environment_of(&facts.id));
        let biomes = world_biomes!(self);
        // Keep the near-plane and quart-cell probes representable even when a mod puts
        // a camera outside every possible block coordinate.
        let limit = glam::DVec3::splat(1_000_000_000.0);
        let at = view.camera.clamp(-limit, limit);
        let [x, y, z] = at.floor().as_ivec3().to_array();
        let biome = world
            .chunks
            .get(&(x >> 4, z >> 4))
            .map_or(0, |c| c.biome(x, y, z));
        let light = world.light(x, y, z);
        let rotation = camera::view_matrix_rolled(view.yaw, view.pitch, view.roll).transpose();
        let eye = camera::Camera {
            forwards: (-rotation.z_axis).truncate().to_array(),
            up: rotation.y_axis.truncate().to_array(),
            left: (-rotation.x_axis).truncate().to_array(),
            ..Default::default()
        };
        let near = eye.near_plane(view.fov_degrees, view.size[0] as f32, view.size[1] as f32);
        let fog_type = fog::fog_type(
            world,
            self.res.facts(),
            at.to_array(),
            &near,
            &|state, _| state,
        );
        let skybox = facts.skybox == Skybox::Overworld;
        let end = facts.skybox == Skybox::End;
        let (rain, thunder) =
            if level_can_have_weather(world.shape.sky_light, world.shape.has_ceiling, end) {
                world.weather.levels(partial)
            } else {
                (0.0, 0.0)
            };
        if self.pack.environments.is_some() {
            let info = biomes.get(biome);
            environment.set_frame(environment::Frame {
                rain,
                thunder,
                game_time: world.game_time,
                day_time: world.day_time,
                render_distance: self.streaming.radius,
                sky_type: if skybox {
                    1
                } else if end {
                    2
                } else {
                    0
                },
                dimension: level.level.clone(),
                player: at.to_array(),
                in_water: fog_type == FogType::Water,
                camera: at.to_array(),
                sky_light: i32::from(light >> 4),
                block_light: i32::from(light & 15),
                biome: info.name.clone(),
                temperature: info.temperature,
                downfall: info.downfall,
                ..Default::default()
            });
        }
        let clock = |name: &str| {
            if facts.default_clock.as_deref() == Some(name) {
                world.day_time
            } else {
                self.named_clock_time(name)
            }
        };
        let (mut sky, water_fog_color) = sample_camera_sky(
            world,
            biomes,
            environment,
            at,
            biome,
            environment::Sample {
                day_time: world.day_time,
                clock: Some(&clock),
                rain,
                thunder,
                ..Default::default()
            },
        );
        sky.lightmap_world = match level.level.as_str() {
            "minecraft:overworld" => 0,
            "minecraft:the_nether" => -1,
            "minecraft:the_end" => 1,
            _ => 2,
        };
        if facts.hide_sunrise {
            sky.sunrise_color = [0.0; 4];
        }

        // Camera effects belong to the viewer. Water, weather and the horizon come from
        // the viewed world. A boss in the player's level does not suppress this sky.
        let mut state = self.fog.clone();
        fog::settle_rain_fog(
            &mut state,
            rain,
            light >> 4,
            biomes.get(biome).precipitation,
        );
        let input = FogInputs {
            fog_type,
            sky: &sky,
            water_fog_color,
            biome,
            render_distance_chunks: self.streaming.radius,
            distant_terrain: false,
            cloud_range_chunks: self.settings.cloud_range,
            camera_y: at.y,
            min_y: world.shape.min_y,
            flat: level.flat,
            forward: eye.forwards,
            rain,
            thunder,
            skybox,
            blindness: self
                .potions
                .effects
                .get("blindness")
                .map(|e| (e.duration, e.duration == -1)),
            darkness: self.darkness_fog(),
            darken_world: 0.0,
            boss_world_fog: false,
            spectator: self.spectator(),
            camera_is_local_player: false,
            fire_resistance: self.potions.effects.get("fire_resistance").is_some()
                || self.pvp_clear_fluids().0,
            full_water_vision: self.pvp_clear_fluids().1,
            night_vision: self.fog_night_vision(),
            environment: self.pack.polytone_colors.env,
            fluid_fog: self.pack.polytone_colors.fluid_fog,
        };
        let mut fog = fog::setup_fog(self.res.fog(), &state, &input);
        if !self.settings.horizon.fog {
            fog::clear_distance_fog(&mut fog, &input);
        }
        let visible = self.settings.horizon.sky
            && !fog::sky_pass_skipped(
                fog_type,
                input.blindness.is_some() || input.darkness.is_some(),
                false,
            );
        let horizon = if level.flat {
            world.shape.min_y as f64
        } else {
            f64::from(self.pack.polytone_colors.env.horizon_height)
        };
        let items = horizon_assets::item_model::LevelState {
            needles: Some(level.needles.clone()),
            dimension: level.level.clone(),
            game_time: world.game_time,
            sun_angle: sky.sun_angle,
            moon_phase: facts.moon_phase(world.day_time) as i32,
            respawn: self.item_respawn(),
            runs_normally: true,
            alias: world.chunks.alias().clone(),
        };
        let mut entities = self.viewed_entity_geometry(level, view, partial, far, &items);
        if let Some(sections) = self
            .remote
            .as_ref()
            .and_then(|r| r.viewed.meshing.as_ref()?.sections(level.id))
        {
            self.viewed_block_geometry(level, sections, view, partial, far, &mut entities);
        }
        ViewedFrame {
            sky,
            fog,
            skybox: skybox && visible,
            end_sky: end && visible,
            dark_disc: skybox && at.y < horizon && fog_type != FogType::Water,
            nether_lighting: level.nether_shading,
            game_time: world.game_time,
            partial,
            entities,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::{
        native_entity_refs::tests::{run_fresh_cases, with_client_game},
        viewed_worlds::tests::{bind, close, layered, login, open, payload, run, spawn},
    };
    use horizon_client::chunk::Light;
    use horizon_protocol::{
        entity_data::{Value, serializer},
        packets::play::{self, Clientbound as C},
        viewed_levels,
    };
    use std::sync::Arc;

    /// A pig and a cow have the same wire id in two levels. The view gets the cow's
    /// pose and light. Its metadata and removal never affect the pig.
    #[test]
    #[ignore = "daily"]
    fn viewed_models_take_their_own_light_and_metadata() {
        let name =
            "game::viewed_worlds::draw::tests::viewed_models_take_their_own_light_and_metadata";
        if run_fresh_cases(name, "HORIZON_VIEWED_MODELS_CHILD", &["models"]) {
            return;
        }
        with_client_game(|game| {
            login(game);
            game.handle_packet(open(0, "test:void")).unwrap();
            let types = game
                .remote
                .as_ref()
                .unwrap()
                .builtin
                .get("minecraft:entity_type")
                .unwrap();
            let add = |name, x| {
                C::AddEntity(play::AddEntity {
                    id: 31,
                    uuid: 72,
                    kind: types.id(name).unwrap(),
                    position: [x, 70.0, 8.5],
                    velocity: [0.0; 3],
                    pitch: 0,
                    yaw: 0,
                    head_yaw: 0,
                    data: 0,
                })
            };
            let pig = add("minecraft:pig", 40.0);
            let cow = add("minecraft:cow", 8.5);
            game.handle_packet(pig).unwrap();
            game.handle_packet(run(0, &[layered(0, 0, 0), cow]))
                .unwrap();
            let level = game.remote.as_mut().unwrap().viewed.get_mut(0).unwrap();
            let column = Arc::make_mut(level.world.chunks.get_mut(&(0, 0)).unwrap());
            let i = column.section_index(71).unwrap();
            Arc::make_mut(&mut column.sections[i]).light = Light::Uniform(0x37);

            let draw = |game: &Game<'_>, x| {
                let view = WorldView::new(
                    1,
                    glam::DVec3::new(x, 71.0, 4.5),
                    0.0,
                    0.0,
                    70.0,
                    [320, 192],
                );
                let level = game.remote.as_ref().unwrap().viewed.get(0).unwrap();
                game.viewed_frame(level, &view, 0.5, 256.0).entities
            };
            let first = draw(game, 8.5);
            assert!(!first.is_empty());
            assert!(first.iter().all(|v| v.light & 0xFFFF == 0x7030));
            let other = draw(game, 9.5);
            assert_eq!(other.len(), first.len());
            assert!(
                first
                    .iter()
                    .zip(other)
                    .all(|(a, b)| (a.pos[0] - b.pos[0] - 1.0).abs() < 1e-4)
            );
            // Hide and reveal a walking entity between ticks. Redrawing that instant
            // must retain the interpolated position and the same leg pose.
            let step = C::MoveEntityPos(play::MoveEntityPos(play::MoveEntity {
                id: 31,
                delta: Some(play::VecDelta::Linear([1024, 0, 0])),
                rotation: None,
                on_ground: true,
            }));
            game.handle_packet(run(0, &[step])).unwrap();
            let viewed = &mut game.remote.as_mut().unwrap().viewed;
            let key = viewed.get(0).unwrap().key;
            viewed.wanted.insert(key);
            game.remote.as_ref().unwrap().viewed.tick_entities(game);
            let walking = draw(game, 8.5);
            assert!(!walking.is_empty());
            let visibility = |flags| {
                C::SetEntityData(play::SetEntityData {
                    id: 31,
                    values: vec![(0, serializer::BYTE, Value::Byte(flags))],
                })
            };
            game.handle_packet(run(0, &[visibility(0x20)])).unwrap();
            assert!(draw(game, 8.5).is_empty());
            game.handle_packet(run(0, &[visibility(0)])).unwrap();
            let revealed = draw(game, 8.5);
            assert_eq!(walking.len(), revealed.len());
            assert!(walking.iter().zip(revealed).all(|(a, b)| a.pos == b.pos));
            game.handle_packet(run(
                0,
                &[C::RemoveEntities(play::RemoveEntities { ids: vec![31] })],
            ))
            .unwrap();
            assert!(draw(game, 8.5).is_empty());
            game.handle_packet(close(0)).unwrap();
            let pig = game.mobs.iter().find(|mob| mob.id == 31).unwrap();
            assert_eq!(&*pig.kind.id, "minecraft:pig");
            assert_eq!(pig.position.x, 40.0);
            assert!(!pig.is_invisible());
        });
    }

    #[test]
    #[ignore = "daily"]
    fn viewed_chest_draws_without_terrain_and_disappears_when_removed() {
        let name = "game::viewed_worlds::draw::tests::viewed_chest_draws_without_terrain_and_disappears_when_removed";
        if run_fresh_cases(name, "HORIZON_VIEWED_CHEST_CHILD", &["chest"]) {
            return;
        }
        with_client_game(|game| {
            login(game);
            game.handle_packet(open(0, "test:void")).unwrap();
            let pos = [8, 70, 8];
            let chest = game
                .pack
                .assets
                .registry
                .default_state("minecraft:chest")
                .unwrap();
            let update = |state| C::BlockUpdate(play::BlockUpdate { pos, state });
            game.handle_packet(run(0, &[layered(0, 0, 0), update(chest.0 as i32)]))
                .unwrap();
            let mut mesh = horizon_client::mesher::SectionMesh::default();
            mesh.block_entities.push((pos, chest.0));
            let view = WorldView::new(
                1,
                glam::DVec3::new(8.5, 70.5, 4.5),
                0.0,
                0.0,
                70.0,
                [320, 192],
            );
            let draw = |game: &Game<'_>| {
                let level = game.remote.as_ref().unwrap().viewed.get(0).unwrap();
                let section = (0, (pos[1] - level.world.shape.min_y) >> 4, 0);
                let mut out = Vec::new();
                game.viewed_block_geometry(
                    level,
                    std::iter::once((section, &mesh)),
                    &view,
                    0.5,
                    256.0,
                    &mut out,
                );
                out
            };
            let vertices = draw(game);
            assert!(!vertices.is_empty());
            assert!(vertices.iter().all(|v| v.pos[2] > 3.0 && v.pos[2] < 5.0));
            // The old mesh can linger while the worker rebuilds the section.
            game.handle_packet(run(0, &[update(0)])).unwrap();
            assert!(draw(game).is_empty());
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_nether_view_samples_its_dimension_above_the_roof() {
        let name =
            "game::viewed_worlds::draw::tests::a_nether_view_samples_its_dimension_above_the_roof";
        if run_fresh_cases(name, "HORIZON_VIEWED_SKY_CHILD", &["sky"]) {
            return;
        }
        with_client_game(|game| {
            login(game);
            let mut nether = spawn("minecraft:the_nether");
            nether.dimension_type = 1;
            game.handle_packet(payload(&viewed_levels::open(bind(1), 2048, &nether)))
                .unwrap();
            let view = WorldView::new(
                1,
                glam::DVec3::new(8.5, 202.0, 1.5),
                0.0,
                0.0,
                70.0,
                [320, 192],
            );
            let level = game.remote.as_ref().unwrap().viewed.get(1).unwrap();
            let frame = game.viewed_frame(level, &view, 0.5, 256.0);
            assert!(!frame.skybox && !frame.end_sky);
            assert!(frame.nether_lighting);
            assert_eq!(frame.sky.lightmap_world, -1);
            assert!(frame.entities.is_empty());
            assert!(game.world.shape.sky_light);
        });
    }
}
