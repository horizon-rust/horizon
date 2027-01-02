//! The launcher look's part of `settings.json`: the accent kept per theme, dropped alone when it
//! isn't one, and an old light appearance moved to the Taiga theme.
use super::{Appearance, Settings};
use serde_json::{Map, Value};

/// Drops the look's fields that aren't what they say, each alone, before the rest is read.
pub(super) fn tidy(fields: &mut Map<String, Value>) {
    // An accent per theme that isn't one is dropped alone; a map that isn't one, whole.
    // `Accent::parse` on the borrowed string: the check used to clone the value and
    // deserialize it, allocating twice per entry to learn what the parse already knows.
    match fields.get_mut("theme_accents") {
        Some(Value::Object(accents)) => accents.retain(|_, a| {
            a.as_str()
                .is_some_and(|s| crate::themes::Accent::parse(s).is_some())
        }),
        Some(_) => {
            fields.remove("theme_accents");
        }
        None => {}
    }
}

/// A theme is one look now: the light appearance became the Taiga theme, and dark or the system's
/// opens on the saved theme. Saved back as dark, so this runs once.
pub(super) fn settle(settings: &mut Settings) {
    if settings.appearance == Appearance::Light {
        settings.theme = Some(crate::themes::TAIGA.id.to_string());
        settings.accent =
            crate::themes::starting_accent(settings.theme.as_deref(), &settings.theme_accents);
    }
    settings.appearance = Appearance::Dark;
    // Nord was removed: its players get Horizon's own theme, in the accent they kept for it.
    if settings.theme.as_deref() == Some("nord") {
        settings.theme = None;
        settings.accent = crate::themes::starting_accent(None, &settings.theme_accents);
    }
}

#[cfg(test)]
mod tests {
    use super::Settings;

    /// A wrong accent under one theme loses only itself.
    #[test]
    fn theme_accents_survive_bad_entries() {
        let s = Settings::parse(
            r##"{"theme_accents": {"sunrise": "#c2366f", "taiga": 12, "horizon": "teal"}, "game_args": "--x"}"##,
        );
        assert_eq!(s.game_args, "--x");
        assert_eq!(s.theme_accents.len(), 2);
        assert_eq!(s.theme_accents["horizon"], crate::themes::Accent::TEAL);
        let s = Settings::parse(r#"{"theme_accents": [1]}"#);
        assert!(s.theme_accents.is_empty());
        let saved = serde_json::to_string(&Settings::default()).unwrap();
        assert!(!saved.contains("theme_accents"));
    }
}
