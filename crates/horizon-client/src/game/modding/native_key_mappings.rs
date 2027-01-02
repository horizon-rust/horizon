//! The keys mods register (`Registrar::register_key_mapping`) as plain `KeyMapping`s: held while
//! their binding is down and counting its presses for `consume_click`. Keys reach them on one
//! route with `input_key`, from the window and the control socket alike; mouse buttons from the
//! window and the control socket's `mouse`.
use super::Game;
use super::key_codes::{gameplay_has_keyboard, glfw_modifiers};
use horizon_client::keymapping::{KeyAction, MappingContext, ModBinding};
use mod_api::KeyConflictContext;
use winit::{event::MouseButton, keyboard::KeyCode};

/// Computes the mod key mapping transition for a pad or touch key event while
/// deduplicating overlaps with `physical_keys` and the other virtual source.
fn virtual_mod_key_action(
    virtual_keys: &mut horizon_client::held::HeldKeys,
    physical_keys: &std::collections::HashSet<KeyCode>,
    key: KeyCode,
    pressed: bool,
    repeat: bool,
    source: horizon_client::held::Source,
) -> Option<KeyAction> {
    if !matches!(
        source,
        horizon_client::held::Source::Pad | horizon_client::held::Source::Touch
    ) {
        return None;
    }
    if pressed {
        let was_held = virtual_keys.raw(&key) || physical_keys.contains(&key);
        let new_for_source = virtual_keys.press(key, source);
        if repeat && !new_for_source {
            Some(KeyAction::Repeat)
        } else if !was_held && new_for_source {
            Some(KeyAction::Press)
        } else {
            None
        }
    } else if virtual_keys.held_by(&key, source)
        && virtual_keys.release(&key, source)
        && !physical_keys.contains(&key)
    {
        Some(KeyAction::Release)
    } else {
        None
    }
}

impl Game<'_> {
    /// Binds the mods' mappings to the player's keys (`horizon-mods.txt`) or their declared
    /// defaults: when the settings apply, at start and after Controls changes one.
    pub(super) fn bind_mod_mappings(&mut self) {
        let declarations = mod_api::__private::key_mappings();
        let mappings =
            super::mods::collect_key_mappings(self.options.execution_role, &declarations);
        let settings = &self.settings;
        self.native_input
            .mappings
            .bind(mappings.iter().map(|(owner, mapping)| {
                let (input, modifiers) = settings.mods.binding(
                    owner,
                    &mapping.id,
                    (&mapping.key, mapping.modifiers.bits),
                );
                ModBinding {
                    owner,
                    id: &mapping.id,
                    input,
                    modifiers,
                    context: match mapping.context {
                        KeyConflictContext::InGame => MappingContext::InGame,
                        KeyConflictContext::Gui => MappingContext::Gui,
                        _ => MappingContext::Universal,
                    },
                }
            }));
    }
    /// One key event, the window's after it handled it or the control socket's: the mods'
    /// mappings bound to it hear it (`KeyMapping.set`, `KeyMapping.click`), then `input_key`
    /// fires. `key` is vanilla's name for it; the rest is what `native_input_key` takes.
    pub(super) fn key_input(
        &mut self,
        key: Option<&'static str>,
        layout_key: Option<&str>,
        raw_code: u32,
        action: mod_api::KeyAction,
        modifiers: u32,
    ) {
        if let Some(name) = key {
            let action = match action {
                mod_api::KeyAction::Release => KeyAction::Release,
                mod_api::KeyAction::Repeat => KeyAction::Repeat,
                _ => KeyAction::Press,
            };
            let suppressed_by_virtual = matches!(action, KeyAction::Press | KeyAction::Release)
                && horizon_client::keybinds::key_code(name)
                    .is_some_and(|code| self.native_input.virtual_keys.raw(&code));
            if !suppressed_by_virtual {
                self.mod_mappings_input(name, action, false);
            }
        }
        let key = key.unwrap_or("key.keyboard.unknown");
        self.native_input_key(key, layout_key, raw_code, action, modifiers);
    }
    /// The control socket's `key KEY down|up|tap|repeat`, through `key_input` as a window key
    /// goes: a tap is a press, then a release. A script types on a QWERTY layout.
    pub(super) fn socket_key_input(&mut self, key: KeyCode, action: &str) {
        let name = horizon_client::keybinds::key_name(key);
        let layout_key = match key {
            KeyCode::Backquote
            | KeyCode::Minus
            | KeyCode::Equal
            | KeyCode::BracketLeft
            | KeyCode::BracketRight
            | KeyCode::Backslash
            | KeyCode::IntlBackslash
            | KeyCode::Semicolon
            | KeyCode::Quote
            | KeyCode::Comma
            | KeyCode::Period
            | KeyCode::Slash => None,
            _ => name,
        };
        let raw_code =
            horizon_client::keybinds::raw_key_code(winit::keyboard::PhysicalKey::Code(key));
        let actions: &[mod_api::KeyAction] = match action {
            "down" => &[mod_api::KeyAction::Press],
            "repeat" => &[mod_api::KeyAction::Repeat],
            "up" => &[mod_api::KeyAction::Release],
            _ => &[mod_api::KeyAction::Press, mod_api::KeyAction::Release],
        };
        for action in actions {
            let modifiers = glfw_modifiers(self.modifiers);
            self.key_input(name, layout_key, raw_code, *action, modifiers);
        }
    }
    /// The same as a key's for a mouse button (`MouseHandler.onButton`).
    pub(super) fn mod_mappings_button(&mut self, button: MouseButton, pressed: bool) {
        let action = if pressed {
            KeyAction::Press
        } else {
            KeyAction::Release
        };
        let screen_open = self.mod_mappings_screen_open();
        let held = glfw_modifiers(self.modifiers);
        self.native_input
            .mappings
            .button(button, action, screen_open, held);
    }
    fn mod_mappings_input(&mut self, input: &str, action: KeyAction, mouse: bool) {
        let screen_open = self.mod_mappings_screen_open();
        let held = glfw_modifiers(self.modifiers);
        self.native_input
            .mappings
            .input(input, action, mouse, screen_open, held);
    }
    /// Forwards a pad or touch mapped key press/release to mod key mappings bound
    /// to that physical key, deduplicating overlaps across keyboard, pad, and touch.
    pub(in crate::game) fn sync_virtual_mod_key(
        &mut self,
        key: KeyCode,
        pressed: bool,
        repeat: bool,
        source: horizon_client::held::Source,
    ) {
        let Some(name) = horizon_client::keybinds::key_name(key) else {
            return;
        };
        if let Some(action) = virtual_mod_key_action(
            &mut self.native_input.virtual_keys,
            &self.physical_keys,
            key,
            pressed,
            repeat,
            source,
        ) {
            self.mod_mappings_input(name, action, false);
        }
    }
    /// Restores a virtual pad/touch hold after a screen closes without queuing a mod click.
    pub(in crate::game) fn restore_virtual_mod_key(
        &mut self,
        key: KeyCode,
        source: horizon_client::held::Source,
    ) {
        let Some(name) = horizon_client::keybinds::key_name(key) else {
            return;
        };
        // Screen entry released the mappings even if physical Shift is still down.
        self.native_input.virtual_keys.press(key, source);
        let screen_open = self.mod_mappings_screen_open();
        let held = glfw_modifiers(self.modifiers);
        self.native_input
            .mappings
            .hold_without_click(name, screen_open, held);
    }
    /// Releases all mod key mappings and clears any tracked pad/touch holds.
    pub(in crate::game) fn release_all_mod_mappings(&mut self) {
        self.native_input.mappings.release_all();
        self.native_input.virtual_keys = Default::default();
    }
    /// A screen or overlay is open: the mappings hear no presses and are released.
    pub(in crate::game) fn mod_mappings_screen_open(&self) -> bool {
        !gameplay_has_keyboard(
            self.screen,
            self.title.is_some(),
            self.screen_over_playing(),
        )
    }
    /// `KeyMapping.isDown`: held, while its conflict context and modifiers are active. Nothing is
    /// down behind a screen, which released them all.
    pub(in crate::game) fn is_down(&self, mod_id: &str, id: &str) -> bool {
        !self.mod_mappings_screen_open()
            && self
                .native_input
                .mappings
                .is_down(mod_id, id, glfw_modifiers(self.modifiers), false)
    }
    /// Whether a screen's key event (`key` as it names it) is mod `mod_id`'s mapping `id`.
    pub(in crate::game) fn key_mapping_matches(
        &self,
        mod_id: &str,
        id: &str,
        key: &str,
        modifiers: u32,
    ) -> bool {
        let screen_open = self.mod_mappings_screen_open();
        self.native_input
            .mappings
            .matches(mod_id, id, key, modifiers, screen_open)
    }
    /// The same for a mouse event's `button`, GLFW's index.
    pub(in crate::game) fn key_mapping_matches_mouse(
        &self,
        mod_id: &str,
        id: &str,
        button: i32,
        modifiers: u32,
    ) -> bool {
        let button = match button {
            0 => MouseButton::Left,
            1 => MouseButton::Right,
            2 => MouseButton::Middle,
            3 => MouseButton::Back,
            4 => MouseButton::Forward,
            // `mouse_name` counts from 1.
            n => match u16::try_from(n) {
                Ok(n) if n < u16::MAX => MouseButton::Other(n),
                _ => return false,
            },
        };
        let name = horizon_client::keybinds::mouse_name(button);
        self.key_mapping_matches(mod_id, id, &name, modifiers)
    }
    /// `KeyMapping.consumeClick`. Behind a screen there is none: the screen released them all.
    pub(in crate::game) fn consume_click(&mut self, mod_id: &str, id: &str) -> bool {
        if self.mod_mappings_screen_open() {
            self.release_all_mod_mappings();
            return false;
        }
        self.native_input.mappings.consume_click(mod_id, id)
    }
}

#[cfg(test)]
mod tests {
    use crate::game::Screen;

    fn with_sneak_mapping(test: impl FnOnce(&mut super::Game<'_>)) {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.screen = Screen::Playing;
            game.player = Some(
                horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    horizon_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );
            game.was_playing = true;
            game.native_input
                .mappings
                .bind([horizon_client::keymapping::ModBinding {
                    owner: "test",
                    id: "shift",
                    input: "key.keyboard.left.shift".into(),
                    modifiers: 0,
                    context: horizon_client::keymapping::MappingContext::InGame,
                }]);
            test(game);
        });
    }

    #[test]
    #[ignore = "daily"]
    fn toggle_crouch_mirrors_taps_until_the_next_press() {
        with_sneak_mapping(|game| {
            use horizon_client::held::Source;
            game.settings.toggle_crouch = true;
            for source in [Source::Pad, Source::Touch] {
                for active in [true, false] {
                    game.pad_action_from("key.sneak", true, source).unwrap();
                    game.pad_action_from("key.sneak", false, source).unwrap();
                    assert_eq!(game.is_down("test", "shift"), active);
                    assert_eq!(game.consume_click("test", "shift"), active);
                }
            }
        });
    }

    fn with_latched_sneak(test: impl FnOnce(&mut super::Game<'_>)) {
        with_sneak_mapping(|game| {
            game.settings.toggle_crouch = false;
            game.settings.controller.toggle_sneak = true;
            game.pad_action("key.sneak", true).unwrap();
            game.pad_action("key.sneak", false).unwrap();
            assert!(game.is_down("test", "shift"));
            assert!(game.consume_click("test", "shift"));
            test(game);
        });
    }

    #[test]
    #[ignore = "daily"]
    fn reload_shift_releases_the_pad_sneak_mapping() {
        with_latched_sneak(|game| {
            assert!(game.reload_overlay_key(super::KeyCode::ShiftLeft, true, false, false));
            assert!(!game.is_down("test", "shift"));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn mod_sneak_releases_the_pad_sneak_mapping() {
        with_latched_sneak(|game| {
            game.set_mapping_down("key.sneak", true).unwrap();
            assert!(!game.is_down("test", "shift"));
            game.socket_key_input(super::KeyCode::ShiftLeft, "tap");
            assert!(game.consume_click("test", "shift"));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn blocking_overlay_releases_the_pad_sneak_mapping() {
        with_latched_sneak(|game| {
            game.clear_held_inputs_for_overlay();
            assert!(!game.is_down("test", "shift"));
            game.socket_key_input(super::KeyCode::ShiftLeft, "tap");
            assert!(game.consume_click("test", "shift"));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn closing_a_screen_restores_pad_sneak_without_clicking_over_held_shift() {
        with_latched_sneak(|game| {
            game.open_overlay_screen(&crate::game::cosmetics::emote_wheel::WHEEL);
            game.track_toggle_screens();
            game.physical_keys.insert(super::KeyCode::ShiftLeft);
            game.close_overlay();
            game.track_toggle_screens();
            assert!(game.is_down("test", "shift"));
            assert!(!game.consume_click("test", "shift"));
            game.physical_keys.remove(&super::KeyCode::ShiftLeft);
            game.socket_key_input(super::KeyCode::ShiftLeft, "up");
            assert!(game.is_down("test", "shift"));
            game.pad_action("key.sneak", true).unwrap();
            assert!(!game.is_down("test", "shift"));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn opening_and_closing_a_direct_screen_discards_pending_clicks() {
        crate::game::native_entity_refs::tests::with_game(|game| {
            game.title = None;
            game.native_input
                .mappings
                .bind([horizon_client::keymapping::ModBinding {
                    owner: "test",
                    id: "pending",
                    input: "key.keyboard.k".into(),
                    modifiers: 0,
                    context: horizon_client::keymapping::MappingContext::InGame,
                }]);
            game.native_input.mappings.input(
                "key.keyboard.k",
                horizon_client::keymapping::KeyAction::Press,
                false,
                false,
                0,
            );
            // Check the pending click without consuming the one the screen must discard.
            let mut before = game.native_input.mappings.clone();
            assert!(before.consume_click("test", "pending"));

            game.open_overlay_screen(&crate::game::cosmetics::emote_wheel::WHEEL);
            assert_eq!(game.screen, Screen::Overlay("emote_wheel"));
            game.close_overlay();
            assert_eq!(game.screen, Screen::Playing);
            // Behind any screen, consume_click itself clears the mappings and returns false.
            assert!(!game.mod_mappings_screen_open());
            assert!(!game.consume_click("test", "pending"));
        });
    }

    #[test]
    fn touch_and_pad_holds_drive_mod_mappings_without_dropping_shared_keys() {
        use super::virtual_mod_key_action;
        use horizon_client::held::{HeldKeys, Source};
        use horizon_client::keymapping::{KeyAction, MappingContext, ModBinding, ModKeys};
        use std::collections::HashSet;
        use winit::keyboard::KeyCode;

        let mut mappings = ModKeys::default();
        mappings.bind([ModBinding {
            owner: "veinbreaker",
            id: "activate",
            input: "key.keyboard.left.shift".into(),
            modifiers: 0,
            context: MappingContext::InGame,
        }]);
        let mut virtual_keys = HeldKeys::default();
        let mut physical_keys = HashSet::new();
        let send = |mappings: &mut ModKeys,
                    virtual_keys: &mut HeldKeys,
                    source,
                    pressed,
                    repeat,
                    physical: &HashSet<KeyCode>| {
            let action = virtual_mod_key_action(
                virtual_keys,
                physical,
                KeyCode::ShiftLeft,
                pressed,
                repeat,
                source,
            );
            if let Some(action) = action {
                mappings.input("key.keyboard.left.shift", action, false, false, 0);
            }
            action
        };

        // Touch Sneak activates the mod mapping and records one click.
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Touch,
                true,
                false,
                &physical_keys
            ),
            Some(KeyAction::Press)
        );
        assert!(mappings.is_down("veinbreaker", "activate", 0, false));
        assert!(mappings.consume_click("veinbreaker", "activate"));
        // Duplicate press from the same source does not re-click.
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Touch,
                true,
                false,
                &physical_keys
            ),
            None
        );
        assert!(!mappings.consume_click("veinbreaker", "activate"));

        // Pad holding the same key keeps it active when touch lets go, without firing a duplicate press.
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Pad,
                true,
                false,
                &physical_keys
            ),
            None
        );
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Touch,
                false,
                false,
                &physical_keys
            ),
            None
        );
        assert!(mappings.is_down("veinbreaker", "activate", 0, false));

        // Repeat from the holding source delivers Repeat (e.g. held drop).
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Pad,
                true,
                true,
                &physical_keys
            ),
            Some(KeyAction::Repeat)
        );
        assert!(mappings.consume_click("veinbreaker", "activate"));

        // Keyboard holding Left Shift also keeps it down when pad releases.
        physical_keys.insert(KeyCode::ShiftLeft);
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Pad,
                false,
                false,
                &physical_keys
            ),
            None
        );
        assert!(mappings.is_down("veinbreaker", "activate", 0, false));

        // Once no device holds it, pad release clears the mapping.
        physical_keys.remove(&KeyCode::ShiftLeft);
        send(
            &mut mappings,
            &mut virtual_keys,
            Source::Pad,
            true,
            false,
            &physical_keys,
        );
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Pad,
                false,
                false,
                &physical_keys
            ),
            Some(KeyAction::Release)
        );
        assert!(!mappings.is_down("veinbreaker", "activate", 0, false));

        // Keyboard source is ignored here (it already goes through key_input).
        assert_eq!(
            virtual_mod_key_action(
                &mut virtual_keys,
                &physical_keys,
                KeyCode::ShiftLeft,
                true,
                false,
                Source::Keyboard
            ),
            None
        );

        // Clearing tracked holds after a screen reset lets a new press fire cleanly.
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Touch,
                true,
                false,
                &physical_keys
            ),
            Some(KeyAction::Press)
        );
        mappings.release_all();
        virtual_keys = HeldKeys::default();
        assert!(!mappings.is_down("veinbreaker", "activate", 0, false));
        // Restoring a latched toggle hold keeps the mapping down without queuing a new click.
        virtual_keys.press(KeyCode::ShiftLeft, Source::Pad);
        mappings.hold_without_click("key.keyboard.left.shift", false, 0);
        assert!(mappings.is_down("veinbreaker", "activate", 0, false));
        assert!(!mappings.consume_click("veinbreaker", "activate"));
        // Releasing that Pad hold drops the mapping once no other source holds it.
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Pad,
                false,
                false,
                &physical_keys
            ),
            Some(KeyAction::Release)
        );
        assert!(!mappings.is_down("veinbreaker", "activate", 0, false));
        assert_eq!(
            send(
                &mut mappings,
                &mut virtual_keys,
                Source::Touch,
                true,
                false,
                &physical_keys
            ),
            Some(KeyAction::Press)
        );
        assert!(mappings.is_down("veinbreaker", "activate", 0, false));
    }
}
