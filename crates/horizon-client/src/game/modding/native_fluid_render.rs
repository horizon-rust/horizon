//! Still-fluid boxes under a block entity's pose (`BlockEntityDrawContext::fluid_box`), drawn
//! with their own sorted translucent material (`FLUID_OVERLAY`).
use super::{Game, native_block_entity_draw::BlockEntityDraw};
use glam::Vec3;
use horizon_client::{
    fluid_render::{FLAT_SPRITE, NativeFluidRenderOptions, fluid_box, fluid_light},
    gfx::FLUID_OVERLAY,
    mesher::Vertex,
};
use horizon_mod_package::content::FluidLook;
use mod_api::{FluidBoxError, FluidBoxOptions, FluidKey, FluidStack};
use std::borrow::Cow;

/// Resolved block sprite layer, default ARGB tint and luminosity for one fluid slot in the active
/// resource generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FluidBoxVisual {
    layer: u32,
    tint: u32,
    luminosity: u8,
}

impl Game<'_> {
    /// Draws `stack` as a still fluid filling `bounds` under `draw`'s pose, sampling the fluid's
    /// still sprite (or the flat colour layer when its look names none) from the block sprite
    /// arrays. See `BlockEntityDrawContext::fluid_box`.
    pub(super) fn native_draw_fluid_box(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &FluidStack,
        bounds: [f32; 6],
        options: FluidBoxOptions,
    ) -> Result<(), FluidBoxError> {
        let key = stack.key().ok_or(FluidBoxError::UnsupportedFluid)?;
        let slot = mod_api::__private::fluid_slot(key);
        let visual = self.standalone_geometry.fluid_box_visual(slot, || {
            let layers = &self.pack.render.sprite_layers;
            let missing = &self.pack.render.missing_sprites;
            resolve_fluid_visual(
                key,
                |sprite| {
                    // A missing-texture layer is not a loaded sprite: the look's PNG (or a
                    // capacity drop) leaves the name in both maps, with the checkerboard.
                    let found = layers.get(sprite).map(|layer| (sprite, *layer)).or_else(|| {
                        let stripped = sprite.strip_prefix("minecraft:")?;
                        layers.get(stripped).map(|layer| (stripped, *layer))
                    });
                    found
                        .filter(|(name, _)| !missing.contains(*name))
                        .map(|(_, layer)| layer)
                },
                horizon_client::mod_content::fluid_look,
                |fluid| {
                    self.fluid_type_properties(fluid)
                        .map_or(0, |props| props.light_level)
                },
            )
        })?;
        draw_fluid_box_visual(draw, visual, stack.amount, bounds, options)
    }
}

/// Resolves a fluid key's block sprite layer, `0xAARRGGBB` tint and luminosity. Water and lava
/// keep their own sprite, tint and block light; any other fluid uses its declared look (with
/// [`FLAT_SPRITE`] when the look names no sprite and [`super::native_panel_recipes::fluid_tint`]
/// when it names no tint) and its fluid type's `light_level`.
fn resolve_fluid_visual(
    key: FluidKey,
    sprite_layer: impl FnOnce(&str) -> Option<u32>,
    look: impl Fn(&str) -> Option<FluidLook>,
    light_level: impl FnOnce(FluidKey) -> u8,
) -> Result<FluidBoxVisual, FluidBoxError> {
    let id = mod_api::__private::fluid_id(key).ok_or(FluidBoxError::UnsupportedFluid)?;
    visual_for_id(id, sprite_layer, look, move || light_level(key))
}

/// [`resolve_fluid_visual`] by fluid id, so a flowing form's resolution can be pinned without
/// a registered flowing key.
fn visual_for_id(
    id: &str,
    sprite_layer: impl FnOnce(&str) -> Option<u32>,
    look: impl Fn(&str) -> Option<FluidLook>,
    light_level: impl FnOnce() -> u8,
) -> Result<FluidBoxVisual, FluidBoxError> {
    let (sprite, tint, luminosity) = match id {
        "minecraft:empty" => return Err(FluidBoxError::UnsupportedFluid),
        "minecraft:water" | "minecraft:flowing_water" => {
            (Cow::Borrowed("minecraft:block/water_still"), 0xFF3F_76E4, 0)
        }
        "minecraft:lava" | "minecraft:flowing_lava" => {
            (Cow::Borrowed("minecraft:block/lava_still"), 0xFFFF_FFFF, 15)
        }
        _ => {
            // A flowing form draws its source's look, as in the world and in items; a fluid
            // declared under the flowing name itself keeps its own look.
            let look = look(id)
                .or_else(|| source_id(id).and_then(|source| look(&source)))
                .ok_or(FluidBoxError::MissingSprite)?;
            let sprite = match look.sprite {
                Some(sprite) => Cow::Owned(sprite),
                None => Cow::Borrowed(FLAT_SPRITE),
            };
            let tint = super::native_panel_recipes::fluid_tint(&look.id, look.tint);
            let luminosity = light_level();
            (sprite, tint, luminosity)
        }
    };
    let layer = sprite_layer(&sprite).ok_or(FluidBoxError::MissingSprite)?;
    Ok(FluidBoxVisual {
        layer,
        tint,
        luminosity,
    })
}

/// The source fluid id of a flowing form's (`<namespace>:flowing_<path>`), when `id` is one.
fn source_id(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':')?;
    path.strip_prefix("flowing_")
        .map(|source| format!("{namespace}:{source}"))
}

fn draw_fluid_box_visual(
    draw: &mut BlockEntityDraw,
    visual: FluidBoxVisual,
    amount: u32,
    bounds: [f32; 6],
    options: FluidBoxOptions,
) -> Result<(), FluidBoxError> {
    if amount == 0 {
        return Ok(());
    }
    let pose = draw.pose();
    let light = fluid_light(draw.light(), visual.luminosity);
    let argb = options.argb.unwrap_or(visual.tint);
    // The vertex colour is ABGR.
    let color = (argb & 0xFF00_FF00) | ((argb >> 16) & 0xFF) | ((argb & 0xFF) << 16);
    let options = NativeFluidRenderOptions {
        argb: options.argb,
        render_bottom: options.render_bottom,
        uv_shrink_ratio: options.uv_shrink_ratio,
    };
    let vertices = draw.vertices_mut();
    let drawn = fluid_box(bounds, options, |v| {
        vertices.push(Vertex {
            pos: pose.transform_point3(Vec3::from_array(v.pos)).to_array(),
            uv: v.uv,
            layer: FLUID_OVERLAY,
            color,
            light,
            // The source TRANSLUCENT shader does not use normals for lighting.
            normal: [0; 4],
            glint_uv: [visual.layer as f32, 0.0],
        });
    });
    drawn.then_some(()).ok_or(FluidBoxError::InvalidBox)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use horizon_client::block_entity_render::diffuse_lights;

    fn stack(fluid: &str, amount: u32) -> FluidStack {
        mod_platform::__private::part_tests::game_thread();
        FluidStack::new(mod_api::__private::fluid_key(fluid).unwrap(), amount)
    }

    /// A frame a block east of the camera, lit by sky 12 and block 3.
    fn frame() -> BlockEntityDraw {
        BlockEntityDraw::posed(
            0.0,
            0,
            0x30C0,
            [0; 3],
            Mat4::from_translation(Vec3::X),
            diffuse_lights(false),
            Vec::new(),
        )
    }

    fn draw_with(
        sprite_layer: impl FnOnce(&str) -> Option<u32>,
        look: impl Fn(&str) -> Option<FluidLook>,
        light_level: impl FnOnce(FluidKey) -> u8,
        stack: &FluidStack,
        bounds: [f32; 6],
        options: FluidBoxOptions,
    ) -> (Result<(), FluidBoxError>, Vec<Vertex>) {
        let mut draw = frame();
        let result = (|| {
            let key = stack.key().ok_or(FluidBoxError::UnsupportedFluid)?;
            let visual = resolve_fluid_visual(key, sprite_layer, look, light_level)?;
            draw_fluid_box_visual(&mut draw, visual, stack.amount, bounds, options)
        })();
        (result, draw.into_vertices())
    }

    fn drawn(
        stack: &FluidStack,
        bounds: [f32; 6],
        options: FluidBoxOptions,
    ) -> (Result<(), FluidBoxError>, Vec<Vertex>) {
        draw_with(|_| Some(7), |_| None, |_| 0, stack, bounds, options)
    }

    fn look(id: &str, sprite: Option<&str>, tint: Option<u32>) -> FluidLook {
        FluidLook {
            id: id.into(),
            sprite: sprite.map(Into::into),
            tint,
            world: None,
        }
    }

    #[test]
    fn water_tiles_under_the_pose_in_its_own_material_with_the_stack_tint() {
        let (result, vertices) = drawn(
            &stack("minecraft:water", 1000),
            [0.0, 0.0, 0.0, 2.0, 1.0, 1.0],
            FluidBoxOptions::new(false, 0.0),
        );
        assert_eq!(result, Ok(()));
        // Two tiles on top, front, back; one on each end; the bottom left out.
        assert_eq!(vertices.len(), (2 + 2 + 2 + 1 + 1) * 4);
        assert!(vertices.iter().all(|v| v.layer == FLUID_OVERLAY
            && v.glint_uv == [7.0, 0.0]
            && v.color == 0xFFE4_763F
            && v.light == 0x30C0));
        // The pose moved the box a block east: x spans 1..=3.
        let xs = vertices.iter().map(|v| v.pos[0]);
        assert_eq!(xs.clone().fold(f32::MAX, f32::min), 1.0);
        assert_eq!(xs.fold(f32::MIN, f32::max), 3.0);
    }

    #[test]
    fn lava_raises_block_light_and_an_explicit_tint_replaces_the_stack_tint() {
        let (result, vertices) = drawn(
            &stack("minecraft:lava", 1),
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            FluidBoxOptions::new(true, 0.0).with_argb(0x8011_2233),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        // Sky 12 kept, block light 3 raised to lava's 15.
        assert!(
            vertices
                .iter()
                .all(|v| v.light == 0xF0C0 && v.color == 0x8033_2211)
        );
    }

    #[test]
    fn arbitrary_fluid_with_look_draws_its_sprite_tint_and_light_ignoring_components() {
        use horizon_core::nbt::{Compound, Tag};
        let mut components = Compound::new();
        components.insert(
            "minecraft:custom_data".into(),
            Tag::Compound(Compound::new()),
        );
        let with_components = FluidStack {
            components: Some(Box::new(components.into())),
            ..stack("test:potion", 1000)
        };
        let (result, vertices) = draw_with(
            |sprite| (sprite == "test:block/potion_still").then_some(19),
            |id| {
                (id == "test:potion").then(|| {
                    look(
                        "test:potion",
                        Some("test:block/potion_still"),
                        Some(0xCC11_2233),
                    )
                })
            },
            |_| 10,
            &with_components,
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            FluidBoxOptions::new(true, 0.0),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        // Sky 12 kept, block light 3 raised to fluid type's 10; ARGB 0xCC112233 -> ABGR 0xCC332211.
        assert!(vertices.iter().all(|v| v.layer == FLUID_OVERLAY
            && v.glint_uv == [19.0, 0.0]
            && v.color == 0xCC33_2211
            && v.light == 0xA0C0));
    }

    #[test]
    fn flat_look_uses_flat_sprite_and_default_grey_tint_when_tint_omitted() {
        let (result, vertices) = draw_with(
            |sprite| (sprite == FLAT_SPRITE).then_some(42),
            |id| (id == "test:potion").then(|| look("test:potion", None, None)),
            |_| 0,
            &stack("test:potion", 500),
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            FluidBoxOptions::new(true, 0.0),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        assert!(
            vertices
                .iter()
                .all(|v| v.glint_uv == [42.0, 0.0] && v.color == 0xFF9A_9A9A && v.light == 0x30C0)
        );
    }

    #[test]
    fn flowing_fluids_draw_their_sources_look_and_vanilla_still() {
        // A mod fluid's flowing form has no look of its own: it draws its source's. No
        // flowing mod key is registered in the test fixture, so resolve by id.
        let visual = visual_for_id(
            "test:flowing_oil",
            |sprite| (sprite == "test:block/oil_still").then_some(5),
            |id| {
                (id == "test:oil").then(|| {
                    look(
                        "test:oil",
                        Some("test:block/oil_still"),
                        Some(0xFF11_2233),
                    )
                })
            },
            || 4,
        )
        .unwrap();
        let mut draw = frame();
        let result = draw_fluid_box_visual(
            &mut draw,
            visual,
            1000,
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            FluidBoxOptions::new(true, 0.0),
        );
        let vertices = draw.into_vertices();
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        // Sky 12 kept, block light 3 raised to 4; ARGB 0xFF112233 -> ABGR 0xFF332211.
        assert!(vertices.iter().all(|v| v.glint_uv == [5.0, 0.0]
            && v.color == 0xFF33_2211
            && v.light == 0x40C0));

        // Vanilla's flowing forms draw their still sprite like their sources.
        for (fluid, light) in [
            ("minecraft:flowing_water", 0x30C0),
            ("minecraft:flowing_lava", 0xF0C0),
        ] {
            let (result, vertices) = drawn(
                &stack(fluid, 1000),
                [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                FluidBoxOptions::new(true, 0.0),
            );
            assert_eq!(result, Ok(()), "{fluid}");
            assert_eq!(vertices.len(), 6 * 4, "{fluid}");
            assert!(
                vertices.iter().all(|v| v.glint_uv == [7.0, 0.0] && v.light == light),
                "{fluid}"
            );
        }
    }

    #[test]
    fn refusals_and_empty_stacks_append_nothing() {
        let unit = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let options = FluidBoxOptions::new(true, 0.0);
        let unresolved = {
            mod_platform::__private::part_tests::game_thread();
            let handle = mod_api::__private::intern_unresolved_fluid("missing:fluid").unwrap();
            FluidStack {
                fluid: mod_api::FluidIdentity::Unresolved(handle),
                amount: 1000,
                components: None,
            }
        };
        let cases = [
            (
                stack("minecraft:empty", 1000),
                unit,
                options,
                Err(FluidBoxError::UnsupportedFluid),
            ),
            (
                unresolved,
                unit,
                options,
                Err(FluidBoxError::UnsupportedFluid),
            ),
            (
                stack("test:potion", 1000),
                unit,
                options,
                Err(FluidBoxError::MissingSprite),
            ),
            (
                stack("minecraft:water", 1000),
                [1.0, 0.0, 0.0, 0.0, 1.0, 1.0],
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                [0.0, 0.0, 0.0, f32::NAN, 1.0, 1.0],
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                [0.0, 0.0, 0.0, 1_000.0, 1_000.0, 1_000.0],
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                unit,
                FluidBoxOptions::new(true, 1.5),
                Err(FluidBoxError::InvalidBox),
            ),
            // An empty stack is drawn as nothing without its bounds being read.
            (stack("minecraft:water", 0), [f32::NAN; 6], options, Ok(())),
        ];
        for (stack, bounds, options, expected) in cases {
            let (result, vertices) = drawn(&stack, bounds, options);
            assert_eq!(result, expected, "{bounds:?} {options:?}");
            assert!(vertices.is_empty(), "{bounds:?} {options:?}");
        }
        let (result, vertices) = draw_with(
            |_| None,
            |id| {
                (id == "test:potion").then(|| look("test:potion", Some("test:block/missing"), None))
            },
            |_| 0,
            &stack("test:potion", 1000),
            unit,
            options,
        );
        assert_eq!(result, Err(FluidBoxError::MissingSprite));
        assert!(vertices.is_empty());

        let (result, vertices) = draw_with(
            |_| None,
            |_| None,
            |_| 0,
            &stack("minecraft:lava", 1000),
            unit,
            options,
        );
        assert_eq!(result, Err(FluidBoxError::MissingSprite));
        assert!(vertices.is_empty());
    }
}
