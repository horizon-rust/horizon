//! Why a build of native mods stopped. The mod it is about is kept beside the text, set by the
//! launcher where it knows which mod it was working on: a mod can write anything into the text, so
//! nothing reads it back out of there.
use std::collections::BTreeSet;

/// The most characters of something a mod wrote that a message shows.
const LONGEST: usize = 120;

/// `text`, which a mod wrote, for one line of a message: without line breaks or other control
/// characters, and not longer than [`LONGEST`].
pub(super) fn shown(text: &str) -> String {
    cut(text, LONGEST)
}

/// [`shown`], for the path of a mod's file: the launcher's own folders come first in it.
pub(super) fn shown_path(path: &std::path::Path) -> String {
    cut(&path.display().to_string(), 8 * LONGEST)
}

/// [`shown`], for a parser's whole message about a mod's file.
pub(super) fn shown_error(error: &dyn std::fmt::Display) -> String {
    cut(&error.to_string(), 8 * LONGEST)
}

fn cut(text: &str, most: usize) -> String {
    // Marks that turn the direction of a line around, or end it, count as control characters here.
    let hides = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
    };
    let mut out = String::new();
    for (at, c) in text.chars().enumerate() {
        if at == most {
            out.push('\u{2026}');
            break;
        }
        match hides(c) {
            true => out.extend(c.escape_default()),
            false => out.push(c),
        }
    }
    out
}

/// What stopped a build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Stopped {
    /// What the build log says.
    text: String,
    about: Option<About>,
    /// The mods this build gave other versions of their crates than the ones they locked.
    pub moved: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct About {
    mod_id: String,
    /// Whether the launcher refused the mod, rather than something failing while it worked on it.
    refused: bool,
    /// What the player reads.
    why: Option<String>,
}

impl Stopped {
    /// The launcher refuses `mod_id`: `text` is for the build log.
    pub fn refused(mod_id: &str, text: impl Into<String>) -> Self {
        Self::about(mod_id, true, None, text.into())
    }

    /// The launcher refuses `mod_id` for a reason only its author, or a newer game, can change:
    /// `why`, which the player reads too.
    pub fn because(mod_id: &str, why: String) -> Self {
        let text = format!("{mod_id}: {why}");
        Self::about(mod_id, true, Some(why), text)
    }

    fn about(mod_id: &str, refused: bool, why: Option<String>, text: String) -> Self {
        Self {
            text,
            about: Some(About {
                mod_id: mod_id.to_owned(),
                refused,
                why,
            }),
            moved: BTreeSet::new(),
        }
    }

    /// This happened while the launcher worked on `mod_id` alone: it can't be about another.
    pub fn while_on(mut self, mod_id: &str) -> Self {
        self.about.get_or_insert_with(|| About {
            mod_id: mod_id.to_owned(),
            refused: false,
            why: None,
        });
        self
    }

    /// The mod it is about, when that is known.
    pub fn mod_id(&self) -> Option<&str> {
        self.about.as_ref().map(|about| about.mod_id.as_str())
    }

    /// Whether the launcher refused that mod.
    pub fn is_refusal(&self) -> bool {
        self.about.as_ref().is_some_and(|about| about.refused)
    }

    /// What the player reads about `mod_id`, when this gives a reason.
    pub fn why(&self, mod_id: &str) -> Option<&str> {
        let about = self.about.as_ref().filter(|about| about.mod_id == mod_id);
        about?.why.as_deref()
    }
}

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

/// Its text.
impl std::ops::Deref for Stopped {
    type Target = str;
    fn deref(&self) -> &str {
        &self.text
    }
}

impl From<String> for Stopped {
    fn from(text: String) -> Self {
        Self {
            text,
            about: None,
            moved: BTreeSet::new(),
        }
    }
}

impl From<&str> for Stopped {
    fn from(text: &str) -> Self {
        text.to_owned().into()
    }
}

impl From<Stopped> for String {
    fn from(stopped: Stopped) -> Self {
        stopped.text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_mod_wrote_stays_on_one_line_and_short() {
        assert_eq!(shown("serde-json_2"), "serde-json_2");
        assert_eq!(
            shown("a\nerror: b\r\t\u{1b}[31m\u{202e}"),
            "a\\nerror: b\\r\\t\\u{1b}[31m\\u{202e}"
        );
        let long = shown(&"x".repeat(5000));
        assert_eq!(long.chars().count(), LONGEST + 1);
        assert!(long.ends_with('\u{2026}'));
    }
}
