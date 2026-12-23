//! The keys a native mod registers on Options > Controls.

use crate::ClientModifiers;
/// The screens in which two mappings can conflict.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum KeyConflictContext {
    /// Conflicts on every screen.
    #[default]
    Universal,
    /// Conflicts while playing.
    InGame,
    /// Conflicts in a GUI. Match a screen key or mouse event against a `Gui` mapping with
    /// [`KeyConflictContext::is_active_and_matches`] or
    /// [`KeyConflictContext::is_active_and_matches_mouse`] inside the screen event, after a
    /// focused field had its turn; `is_down` and `consume_click` do not fire behind a screen.
    Gui,
}
impl KeyConflictContext {
    /// Whether these screen contexts overlap.
    pub fn conflicts(self, other: Self) -> bool {
        self == Self::Universal || other == Self::Universal || self == other
    }
    fn active_key<'a>(
        self,
        screen_open: bool,
        bound: Option<&'a (String, ClientModifiers)>,
        modifiers: u32,
    ) -> Option<&'a str> {
        let shown = match self {
            Self::Universal => true,
            Self::InGame => !screen_open,
            Self::Gui => screen_open,
        };
        let (key, bound_modifiers) = bound?;
        if !shown || key.is_empty() || key == "key.keyboard.unknown" {
            return None;
        }
        if bound_modifiers.bits & modifiers != bound_modifiers.bits {
            return None;
        }
        Some(key)
    }
    /// NeoForge `KeyMapping.isActiveAndMatches`: this context is active for `screen_open`,
    /// `bound` is a real key equal to `key`, and its bound modifiers are held in `modifiers`.
    /// Call it in `screen_key_pressed_post` with `host.mod_key(mod_id, id).as_ref()`,
    /// `event.key`, `event.modifiers` and screen open: a focused text field already had its
    /// turn there, unlike a tick-polled click queue.
    pub fn is_active_and_matches(
        self,
        screen_open: bool,
        bound: Option<&(String, ClientModifiers)>,
        key: &str,
        modifiers: u32,
    ) -> bool {
        self.active_key(screen_open, bound, modifiers) == Some(key)
    }
    /// NeoForge `KeyMapping.matchesMouse`: the same check as [`Self::is_active_and_matches`]
    /// against the key name for GLFW `button` (0 left, 1 right, 2 middle, 3 `key.mouse.4`,
    /// 4 `key.mouse.5`, higher `key.mouse.{button+1}`); negative never matches. Call it in
    /// `screen_mouse_button_pressed_post`.
    pub fn is_active_and_matches_mouse(
        self,
        screen_open: bool,
        bound: Option<&(String, ClientModifiers)>,
        button: i32,
        modifiers: u32,
    ) -> bool {
        let Some(key) = self.active_key(screen_open, bound, modifiers) else {
            return false;
        };
        match button {
            0 => key == "key.mouse.left",
            1 => key == "key.mouse.right",
            2 => key == "key.mouse.middle",
            3 => key == "key.mouse.4",
            4 => key == "key.mouse.5",
            n if n >= 5 => {
                key.strip_prefix("key.mouse.")
                    .and_then(|suffix| suffix.parse::<i32>().ok())
                    == Some(n + 1)
            }
            _ => false,
        }
    }
}
#[cfg(test)]
mod context_tests {
    use super::KeyConflictContext::*;
    use crate::ClientModifiers;

    fn bound(key: &str, bits: u32) -> (String, ClientModifiers) {
        (key.to_owned(), ClientModifiers::new(bits))
    }

    #[test]
    fn key_context_case_order() {
        assert_eq!([Universal as u8, InGame as u8, Gui as u8], [0, 1, 2]);
        assert!(Universal.conflicts(Gui));
        assert!(!InGame.conflicts(Gui));
    }

    #[test]
    fn gui_mapping_matches_only_with_screen_open() {
        let b = bound("key.keyboard.r", 0);
        assert!(Gui.is_active_and_matches(true, Some(&b), "key.keyboard.r", 0));
        assert!(!Gui.is_active_and_matches(false, Some(&b), "key.keyboard.r", 0));
    }

    #[test]
    fn in_game_mapping_matches_only_without_screen() {
        let b = bound("key.keyboard.r", 0);
        assert!(InGame.is_active_and_matches(false, Some(&b), "key.keyboard.r", 0));
        assert!(!InGame.is_active_and_matches(true, Some(&b), "key.keyboard.r", 0));
    }

    #[test]
    fn universal_mapping_matches_both() {
        let b = bound("key.keyboard.r", 0);
        assert!(Universal.is_active_and_matches(true, Some(&b), "key.keyboard.r", 0));
        assert!(Universal.is_active_and_matches(false, Some(&b), "key.keyboard.r", 0));
    }

    #[test]
    fn key_mismatch_does_not_match() {
        let b = bound("key.keyboard.r", 0);
        assert!(!Universal.is_active_and_matches(true, Some(&b), "key.keyboard.t", 0));
        assert!(!Gui.is_active_and_matches(true, Some(&b), "key.keyboard.t", 0));
    }

    #[test]
    fn bound_modifiers_must_be_held_and_extra_event_modifiers_are_allowed() {
        let b = bound("key.keyboard.r", 1 | 2);
        assert!(!Universal.is_active_and_matches(true, Some(&b), "key.keyboard.r", 1));
        assert!(!Universal.is_active_and_matches(true, Some(&b), "key.keyboard.r", 0));
        assert!(Universal.is_active_and_matches(true, Some(&b), "key.keyboard.r", 1 | 2));
        assert!(Universal.is_active_and_matches(true, Some(&b), "key.keyboard.r", 1 | 2 | 4));
    }

    #[test]
    fn unbound_mapping_never_matches() {
        assert!(!Universal.is_active_and_matches(true, None, "key.keyboard.r", 0));
        assert!(!Universal.is_active_and_matches_mouse(true, None, 0, 0));
        let unknown = bound("key.keyboard.unknown", 0);
        assert!(!Universal.is_active_and_matches(true, Some(&unknown), "key.keyboard.unknown", 0));
        let empty = bound("", 0);
        assert!(!Universal.is_active_and_matches(true, Some(&empty), "", 0));
    }

    #[test]
    fn mouse_mapping_matches_glfw_button_indices() {
        let left = bound("key.mouse.left", 0);
        assert!(Gui.is_active_and_matches_mouse(true, Some(&left), 0, 0));
        assert!(!Gui.is_active_and_matches_mouse(true, Some(&left), 1, 0));
        assert!(!Gui.is_active_and_matches_mouse(false, Some(&left), 0, 0));

        let back = bound("key.mouse.4", 0);
        assert!(Gui.is_active_and_matches_mouse(true, Some(&back), 3, 0));
        assert!(!Gui.is_active_and_matches_mouse(true, Some(&back), 4, 0));

        let index_five = bound("key.mouse.6", 0);
        assert!(Gui.is_active_and_matches_mouse(true, Some(&index_five), 5, 0));

        assert!(!Gui.is_active_and_matches_mouse(true, Some(&left), -1, 0));
    }
}

/// A key a mod registers through `Registrar::register_key_mapping`: it is listed under the mod's name on
/// Options > Controls, and the player's binding and reset are kept by mod id in `horizon-mods.txt`.
/// Its default is `key` with `modifiers` held; shift, control and alt are bound, super is not.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct KeyRegistration {
    /// The key's id, unique within its mod (`zoom`).
    pub id: String,
    /// The translation key for the label Controls shows.
    pub label: String,
    /// The default key (`key.keyboard.z`).
    pub key: String,
    /// The default modifiers, in GLFW's input-event encoding (shift 1, control 2, alt 4).
    pub modifiers: ClientModifiers,
    /// The category translation key within its mod's heading; empty for none.
    pub category: String,
    /// When this mapping can conflict with another binding.
    pub context: KeyConflictContext,
}

impl KeyRegistration {
    /// Sets the conflict context.
    pub fn context(mut self, context: KeyConflictContext) -> Self {
        self.context = context;
        self
    }
    /// Key `id` of the registering mod, bound to `key` with no modifiers and labelled `id`.
    pub fn new(id: &str, key: &str) -> Self {
        Self {
            id: id.to_owned(),
            label: id.to_owned(),
            key: key.to_owned(),
            modifiers: ClientModifiers::default(),
            category: String::new(),
            context: KeyConflictContext::Universal,
        }
    }

    /// Sets the label translation key Controls shows.
    pub fn label(mut self, label: &str) -> Self {
        self.label = label.to_owned();
        self
    }

    /// Sets the modifiers the default binding holds.
    pub fn modifiers(mut self, modifiers: ClientModifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// Sets the category translation key the binding is listed under.
    pub fn category(mut self, category: &str) -> Self {
        self.category = category.to_owned();
        self
    }
}

/// One key binding entry (Vanilla, Horizon, or Mod) returned by [`ClientHost::all_keybinds`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct RegisteredKeyBind {
    /// Owner mod id (`""` for Vanilla/Horizon mappings, e.g. `"autofish"` or `"ipn"`).
    pub owner: String,
    /// Owner display title (`"Minecraft"`, `"Horizon"`, or the mod's display title).
    pub owner_title: String,
    /// Binding id (`"key.forward"` for vanilla/horizon; `"toggle"` for a mod mapping).
    pub id: String,
    /// Human-readable action label (already translated via client language table).
    pub label: String,
    /// Category label (already translated via client language table, or empty if uncategorized).
    pub category: String,
    /// Current key or mouse button name (`"key.keyboard.w"`, `"key.mouse.left"`, `"key.keyboard.unknown"`).
    pub key: String,
    /// Current modifier bitmask (`1` Shift, `2` Ctrl, `4` Alt; always `0` for vanilla bindings).
    pub modifiers: u32,
    /// Default key name (`"key.keyboard.w"`, ...).
    pub default_key: String,
    /// Default modifier bitmask.
    pub default_modifiers: u32,
    /// Conflict scene declared for this binding (`Universal`, `InGame`, `Gui`).
    pub context: KeyConflictContext,
}
