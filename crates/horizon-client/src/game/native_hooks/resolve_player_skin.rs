use super::*;

/// Saved local player skin state while a frame-local `resolve_player_skin` override is active.
pub(in crate::game) struct SavedLocalPlayerSkin {
    skin: Option<String>,
    slim: bool,
    skin_3d: Option<Arc<horizon_client::mobs::Part>>,
}

impl Game<'_> {
    /// Ask client mods for a frame-local skin texture and model override for the local player.
    pub(in crate::game) fn native_resolve_player_skin(
        &self,
        selection: &mut Option<mod_api::PlayerSkinOverride>,
    ) {
        self.fire_resolve_player_skin(selection);
    }

    /// Resolve and apply a frame-local skin override on `self.player_model`, returning the
    /// original state to restore once frame geometry has been extracted.
    pub(in crate::game) fn apply_local_player_skin_override(
        &mut self,
    ) -> Option<SavedLocalPlayerSkin> {
        if !mod_api::__private::listened(mod_api::HookId::ResolvePlayerSkin)
            || !self.native_window()
            || self.player_model.is_none()
        {
            return None;
        }
        let mut selection = None;
        self.native_resolve_player_skin(&mut selection);
        let chosen = selection?;
        let name = chosen.texture.to_string();
        self.dynamic_textures
            .live_sprite(&self.gui.atlas, &name, [64, 64])?;
        let mob = self.player_model.as_mut()?;
        let saved = SavedLocalPlayerSkin {
            skin: mob.skin.replace(name),
            slim: mob.slim,
            skin_3d: mob.skin_3d.take(),
        };
        mob.slim = chosen.model == mod_api::PlayerModel::Slim;
        Some(saved)
    }

    /// Restore the local player's original skin state after frame extraction.
    pub(in crate::game) fn restore_local_player_skin(
        &mut self,
        saved: Option<SavedLocalPlayerSkin>,
    ) {
        let (Some(saved), Some(mob)) = (saved, self.player_model.as_mut()) else {
            return;
        };
        mob.skin = saved.skin;
        mob.slim = saved.slim;
        mob.skin_3d = saved.skin_3d;
    }
}

#[cfg(test)]
mod resolve_player_skin_tests {
    use super::*;
    use horizon_client::hud::{HudBatch, Rect};
    use horizon_client::motion::PlayerMotion;
    use horizon_core::geometry::Vec3;
    use mod_api::{
        ClientHost, Hooks, Identifier, ModEntry, PlayerModel, PlayerSkinOverride,
        ResolvePlayerSkinEvent,
        content::crash::{ModCall, ModGuard},
    };
    use mod_platform::testing::with_mods;
    use std::sync::{Arc, Mutex};

    const GREEN: [u8; 4] = [0, 255, 0, 255];

    struct SkinPicker {
        selection: Arc<Mutex<Option<PlayerSkinOverride>>>,
    }

    #[mod_api::__subscriptions]
    impl Hooks for SkinPicker {
        fn resolve_player_skin(
            &self,
            _host: &dyn ClientHost,
            event: &mut ResolvePlayerSkinEvent<'_>,
        ) {
            *event.selection = self.selection.lock().unwrap().clone();
        }
    }

    fn in_mod(id: &'static str) -> ModGuard {
        mod_platform::content::crash::enter_native_mod(ModCall {
            id,
            hook: "client_tick_post",
            part: None,
        })
    }

    fn uv_in_rect(uv: [f32; 2], rect: Rect) -> bool {
        let eps = 1e-5;
        uv[0] >= rect.u0 - eps
            && uv[0] <= rect.u1 + eps
            && uv[1] >= rect.v0 - eps
            && uv[1] <= rect.v1 + eps
    }

    #[test]
    #[ignore = "daily"]
    fn live_skin_selection_updates_model_arm_and_preview_and_ignores_invalid() {
        let selection = Arc::new(Mutex::new(None));
        let mods: mod_api::Mods = vec![ModEntry::new(
            "skin-picker",
            Box::new(SkinPicker {
                selection: selection.clone(),
            }),
        )]
        .into();

        with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
                game.title = None;
                game.camera_type = CameraType::FirstPerson;
                game.tick_player_model();
                assert!(game.player_model.is_some());

                let original_skin = game.player_model.as_ref().unwrap().skin.clone();
                let original_slim = game.player_model.as_ref().unwrap().slim;
                let vanilla_arm = game
                    .local_player_arm_skin()
                    .map(|(s, slim)| (s.to_owned(), slim));
                let (vanilla_hand, _) = game.hand_geometry(1.0);
                assert!(!vanilla_hand.is_empty());

                let slim_id = Identifier::parse("skin-picker:skins/slim").unwrap();
                let wide_id = Identifier::parse("skin-picker:skins/wide").unwrap();
                let wrong_size_id = Identifier::parse("skin-picker:skins/small").unwrap();
                let missing_id = Identifier::parse("skin-picker:skins/missing").unwrap();

                {
                    let _call = in_mod("skin-picker");
                    game.create_dynamic_texture(&slim_id, 64, 64, &GREEN.repeat(64 * 64))
                        .unwrap();
                    game.create_dynamic_texture(&wide_id, 64, 64, &GREEN.repeat(64 * 64))
                        .unwrap();
                    game.create_dynamic_texture(&wrong_size_id, 16, 16, &GREEN.repeat(16 * 16))
                        .unwrap();
                }

                let slim_rect = game
                    .gui
                    .atlas
                    .sprites
                    .get(&slim_id.to_string())
                    .copied()
                    .expect("slim dynamic texture in atlas");
                let wide_rect = game
                    .gui
                    .atlas
                    .sprites
                    .get(&wide_id.to_string())
                    .copied()
                    .expect("wide dynamic texture in atlas");

                // 1. Valid slim override updates body, first-person arm, local_player_arm_skin,
                //    and inventory preview, then restores cleanly.
                *selection.lock().unwrap() = Some(PlayerSkinOverride {
                    texture: slim_id.clone(),
                    model: PlayerModel::Slim,
                });
                let saved = game.apply_local_player_skin_override();
                assert!(saved.is_some());
                assert_eq!(
                    game.local_player_arm_skin(),
                    Some((slim_id.to_string().as_str(), true))
                );

                game.camera_type = CameraType::FirstPerson;
                let (slim_hand, _) = game.hand_geometry(1.0);
                assert!(!slim_hand.is_empty());
                assert!(slim_hand.iter().all(|v| uv_in_rect(v.uv, slim_rect)));

                game.camera_type = CameraType::ThirdPersonBack;
                let mut body_verts = Vec::new();
                game.player_model_geometry(glam::DVec3::ZERO, 1.0, None, &mut body_verts);
                assert!(!body_verts.is_empty());
                assert!(body_verts.iter().any(|v| uv_in_rect(v.uv, slim_rect)));
                game.camera_type = CameraType::FirstPerson;

                let mut preview = HudBatch::scratch([320, 240]);
                game.draw_player_preview(&mut preview, 26.0, 8.0, 75.0, 78.0, 30.0, 0.0625);
                assert!(!preview.vertices.is_empty());
                assert!(preview.vertices.iter().any(|v| uv_in_rect(v.uv, slim_rect)));

                game.restore_local_player_skin(saved);
                assert_eq!(game.player_model.as_ref().unwrap().skin, original_skin);
                assert_eq!(game.player_model.as_ref().unwrap().slim, original_slim);
                assert_eq!(
                    game.local_player_arm_skin()
                        .map(|(s, slim)| (s.to_owned(), slim)),
                    vanilla_arm
                );

                // 2. Valid wide override updates model width and texture distinctly from slim.
                *selection.lock().unwrap() = Some(PlayerSkinOverride {
                    texture: wide_id.clone(),
                    model: PlayerModel::Wide,
                });
                let saved = game.apply_local_player_skin_override();
                assert!(saved.is_some());
                assert_eq!(
                    game.local_player_arm_skin(),
                    Some((wide_id.to_string().as_str(), false))
                );
                let (wide_hand, _) = game.hand_geometry(1.0);
                assert!(!wide_hand.is_empty());
                assert!(wide_hand.iter().all(|v| uv_in_rect(v.uv, wide_rect)));
                assert_ne!(
                    slim_hand.iter().map(|v| v.pos).collect::<Vec<_>>(),
                    wide_hand.iter().map(|v| v.pos).collect::<Vec<_>>(),
                    "slim and wide arms should emit different geometry"
                );
                game.restore_local_player_skin(saved);

                // 3. Cleared, missing, wrongly sized, and freed selections leave the original
                //    skin and model intact.
                for bad in [
                    None,
                    Some(PlayerSkinOverride {
                        texture: missing_id,
                        model: PlayerModel::Slim,
                    }),
                    Some(PlayerSkinOverride {
                        texture: wrong_size_id,
                        model: PlayerModel::Slim,
                    }),
                ] {
                    *selection.lock().unwrap() = bad;
                    assert!(game.apply_local_player_skin_override().is_none());
                    assert_eq!(game.player_model.as_ref().unwrap().skin, original_skin);
                    assert_eq!(game.player_model.as_ref().unwrap().slim, original_slim);
                }

                {
                    let _call = in_mod("skin-picker");
                    game.free_dynamic_texture(&slim_id).unwrap();
                }
                *selection.lock().unwrap() = Some(PlayerSkinOverride {
                    texture: slim_id,
                    model: PlayerModel::Slim,
                });
                assert!(game.apply_local_player_skin_override().is_none());
                assert_eq!(game.player_model.as_ref().unwrap().skin, original_skin);
                assert_eq!(game.player_model.as_ref().unwrap().slim, original_slim);
            });
        });
    }
}
