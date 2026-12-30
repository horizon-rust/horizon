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
    let properties = profile
        .get("properties")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|property| {
            Some(mod_api::ProfileProperty::new(
                text(property, "name")?,
                text(property, "value")?,
                text(property, "signature"),
            ))
        })
        .collect();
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
        self.dynamic_textures
            .live_sprite(&self.gui.atlas, &name, [64, 64])?;
        Some(name)
    }
}

#[cfg(test)]
mod tests {
    use horizon_client::item_render::SpecialHost;
    use mod_api::{ClientHost, GameProfile, Hooks, Identifier, ModEntry};
    use mod_platform::{content::crash, testing::with_mods};
    use std::sync::{Arc, Mutex};

    type Chosen = Arc<Mutex<Option<Identifier>>>;

    struct Heads(Chosen);
    #[mod_api::__subscriptions]
    impl Hooks for Heads {
        fn player_head_skin(
            &self,
            _: &dyn ClientHost,
            event: &mut mod_api::PlayerHeadSkinEvent<'_>,
        ) {
            if event.profile.name == "Notch" && event.profile.properties.is_empty() {
                *event.texture = self.0.lock().unwrap().clone();
            }
        }
    }

    /// A head item of the profile the mod picks is drawn with its 64x64 texture; another
    /// profile, another size and no answer keep the head's own.
    #[test]
    #[ignore = "daily"]
    fn a_mods_texture_replaces_the_skin_of_the_heads_it_picks() {
        let chosen = Chosen::default();
        let mods: mod_api::Mods =
            vec![ModEntry::new("heads", Box::new(Heads(chosen.clone())))].into();
        with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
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
                let notch = serde_json::json!({"name": "Notch"});
                let other = serde_json::json!({"name": "jeb_"});
                let own = game.item_host().player_skin(&notch);
                let others_own = game.item_host().player_skin(&other);

                *chosen.lock().unwrap() = Some(whole.clone());
                assert_eq!(
                    game.item_host().player_skin(&notch),
                    Some(whole.to_string())
                );
                assert_eq!(game.item_host().player_skin(&other), others_own);

                *chosen.lock().unwrap() = Some(small);
                assert_eq!(game.item_host().player_skin(&notch), own);
            });
        });
    }
}
