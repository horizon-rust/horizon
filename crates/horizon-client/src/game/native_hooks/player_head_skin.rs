use super::*;
use serde_json::Value;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// The dynamic texture a head of `profile` is drawn with, `texture` coming in `None`.
    pub(in crate::game) fn native_player_head_skin(
        &self,
        profile: &mod_api::GameProfile,
        texture: &mut Option<mod_api::Identifier>,
    ) {
        self.fire_player_head_skin(profile, texture);
    }
}

/// A head's `profile` value as mods are given it.
fn game_profile(profile: &Value) -> mod_api::GameProfile {
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    let name = profile
        .as_str()
        .map(str::to_owned)
        .or_else(|| text(profile, "name"))
        .unwrap_or_default();
    // `ExtraCodecs.PROPERTY_MAP`: a list of properties, or a map from a name to its values.
    let properties = match profile.get("properties") {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(|property| {
                Some(mod_api::ProfileProperty::new(
                    text(property, "name")?,
                    text(property, "value")?,
                    text(property, "signature"),
                ))
            })
            .collect(),
        Some(Value::Object(map)) => map
            .iter()
            .flat_map(|(name, values)| {
                values
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|value| {
                        mod_api::ProfileProperty::new(name.clone(), value.to_owned(), None)
                    })
            })
            .collect(),
        _ => Vec::new(),
    };
    mod_api::GameProfile::new(
        horizon_client::skins::parse_profile(profile).id,
        name,
        properties,
    )
}

impl Game<'_> {
    /// The sprite the mods have a head of `profile` drawn with; `None` keeps the head's own.
    pub(in crate::game) fn head_skin_override(&self, profile: &Value) -> Option<String> {
        if !mod_api::__private::listened(mod_api::HookId::PlayerHeadSkin) || !self.native_window() {
            return None;
        }
        let mut texture = None;
        self.native_player_head_skin(&game_profile(profile), &mut texture);
        let name = texture?.to_string();
        let (_, size) = self.dynamic_textures.lookup(&name)?;
        let (handle, cutout) = self.dynamic_textures.player_skin(&name)?;
        (size == [64, 64])
            .then(|| horizon_client::hud::dynamic_textures::dynamic_skin_name(handle, cutout))
    }
}

#[cfg(test)]
mod tests {
    use crate::game::native_entity_refs::tests::with_client_game;
    use glam::{DVec3, Mat4};
    use horizon_assets::item_model::DisplayContext;
    use horizon_client::{
        block_entity_render::{BlockAnim, Scene},
        chunk::Chunk,
        containers::{BlockEntity, Skull},
        gfx::{dynamic_texture_handle, is_dynamic_overlay},
        hud::{Blend, HudBatch, dynamic_textures::dynamic_skin_name},
        item_render::SpecialHost,
        items::ItemStack,
        mesher::Vertex,
    };
    use mod_api::{ClientHost, Hooks, Identifier, ModEntry};
    use mod_platform::{content::crash, testing::with_mods};
    use std::sync::{Arc, Mutex};

    type Chosen = Arc<Mutex<Option<Identifier>>>;
    const HEAD: [i32; 3] = [1, 64, 1];

    struct Heads(Chosen);
    #[mod_api::__subscriptions]
    impl Hooks for Heads {
        fn player_head_skin(
            &self,
            _: &dyn ClientHost,
            event: &mut mod_api::PlayerHeadSkinEvent<'_>,
        ) {
            if event.profile.name == "Notch" {
                *event.texture = self.0.lock().unwrap().clone();
            }
        }
    }

    /// The vertices of the placed head at [`HEAD`], as the frame's block entities draw it.
    fn placed(game: &crate::game::Game<'_>, state: u32) -> Vec<Vertex> {
        let scene = Scene {
            camera: DVec3::new(0.5, 64.0, -2.0),
            spyglass_outline: false,
            orientation: glam::Quat::IDENTITY,
            anim: &|_, _| BlockAnim::default(),
            texts: None,
            partial: 0.5,
            game_time: 0,
            max_y: 320,
            world: &game.world,
            sprites: &game.gui.atlas.sprites,
            emissive: &game.gui.atlas.emissive,
            translucent_sprites: &game.gui.atlas.translucent,
            atlas_revision: game.gui.atlas.revision,
            nether: false,
            lid: &|_| 0.0,
            sign: &|_| None,
            sign_revision: None,
            banner: &|_, _| {},
            skull: &|pos| game.skull_skin_at(pos),
            glyph: &|c| game.gui.atlas.glyph_cell(c),
            glyphs: (0, 0),
            font: Some(&game.gui.atlas.font),
            dynamic_visible: None,
            submission: None,
            simple_from: 0,
        };
        let mut out = Vec::new();
        game.res
            .block_entity_render()
            .render(&scene, [(HEAD, state)].iter(), &mut out);
        out
    }

    /// What a head of `profile` draws: in a slot (the blends its quads are given), in the
    /// world as an item, and as a placed block.
    fn drawn(
        game: &crate::game::Game<'_>,
        stack: &ItemStack,
        state: u32,
    ) -> (Vec<Blend>, Vec<Vertex>, Vec<Vertex>) {
        let mut batch = HudBatch::new([854, 480], game.settings.gui_scale_inputs());
        game.draw_item_model(&mut batch, stack, 10.0, 10.0);
        let item = game.resolve_item(stack, DisplayContext::Ground, None, 0);
        let mut world = Vec::new();
        game.submit_item_world(&item, Mat4::IDENTITY, 0x00F0_00F0, &mut world);
        let blends = batch.blends.iter().map(|(_, blend)| *blend).collect();
        (blends, world, placed(game, state))
    }

    /// The mod's texture is bound for a head in a slot, a head item in the world and a placed
    /// head; without its answer, with another size and for another profile, none is.
    #[test]
    #[ignore = "daily"]
    fn a_mods_texture_is_what_its_heads_are_drawn_with() {
        let chosen = Chosen::default();
        let mods: mod_api::Mods =
            vec![ModEntry::new("heads", Box::new(Heads(chosen.clone())))].into();
        with_mods(mods, || {
            with_client_game(|game| {
                game.world
                    .chunks
                    .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
                let whole = Identifier::parse("heads:skins/whole").unwrap();
                let small = Identifier::parse("heads:skins/small").unwrap();
                {
                    let _call = crash::enter_native_mod(crash::ModCall {
                        id: "heads",
                        hook: "client_tick_post",
                        part: None,
                    });
                    game.create_dynamic_texture(&whole, 64, 64, &[255; 64 * 64 * 4])
                        .unwrap();
                    game.create_dynamic_texture(&small, 16, 16, &[255; 16 * 16 * 4])
                        .unwrap();
                }
                let (handle, _) = game.dynamic_textures.lookup(&whole.to_string()).unwrap();
                let profile = |name: &str| {
                    horizon_core::nbt::parse_snbt(&format!("{{name:\"{name}\"}}"))
                        .unwrap()
                        .0
                };
                let head = |name: &str| {
                    let mut stack = ItemStack::new("minecraft:player_head", 1);
                    stack
                        .data_mut()
                        .set_other("minecraft:profile", Some(profile(name)));
                    stack
                };
                let state = game
                    .pack
                    .assets
                    .registry
                    .default_state("minecraft:player_head")
                    .unwrap();
                game.world.set(HEAD[0], HEAD[1], HEAD[2], state).unwrap();
                let place = |game: &mut crate::game::Game<'_>, name: &str| {
                    game.world.block_entities.insert(
                        (HEAD[0], HEAD[1], HEAD[2]),
                        BlockEntity::Skull(Skull::new(Some(profile(name)), None, None)),
                    );
                };
                let bound = |vertices: &[Vertex]| {
                    assert!(!vertices.is_empty(), "the head is drawn");
                    let dynamic = vertices.iter().filter(|v| is_dynamic_overlay(v.layer));
                    assert!(dynamic.clone().all(|v| dynamic_texture_handle(v) == handle));
                    dynamic.count() == vertices.len()
                };
                let slot = |blends: &[Blend]| blends.contains(&Blend::DynamicTexture(handle));

                place(game, "Notch");
                let (blends, world, block) = drawn(game, &head("Notch"), state.0);
                assert!(!slot(&blends) && !bound(&world) && !bound(&block));

                *chosen.lock().unwrap() = Some(whole.clone());
                let (blends, world, block) = drawn(game, &head("Notch"), state.0);
                assert!(slot(&blends), "{blends:?}");
                assert!(bound(&world));
                assert!(bound(&block));
                assert_eq!(
                    game.item_host()
                        .player_skin(&serde_json::json!({"name": "Notch"})),
                    Some(dynamic_skin_name(handle, true))
                );

                place(game, "jeb_");
                let (blends, world, block) = drawn(game, &head("jeb_"), state.0);
                assert!(!slot(&blends) && !bound(&world) && !bound(&block));

                *chosen.lock().unwrap() = Some(small);
                place(game, "Notch");
                let (blends, world, block) = drawn(game, &head("Notch"), state.0);
                assert!(!slot(&blends) && !bound(&world) && !bound(&block));
            });
        });
    }

    /// A profile's properties reach the mod from the list form and from the map form.
    #[test]
    fn a_profiles_properties_are_read_from_either_form() {
        for profile in [
            serde_json::json!({"properties": [{"name": "textures", "value": "abc"}]}),
            serde_json::json!({"properties": {"textures": ["abc"]}}),
        ] {
            let read = super::game_profile(&profile);
            assert_eq!(read.properties.len(), 1, "{profile}");
            assert_eq!(read.properties[0].name, "textures");
            assert_eq!(read.properties[0].value, "abc");
        }
    }
}
