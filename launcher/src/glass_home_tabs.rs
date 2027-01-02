//! The instance's tabs in the glass look: what each is called in the sidebar (`frame.rs`) and
//! what it shows on Home (`glass_resume.rs`). Release notes live on Versions.
use super::*;
use crate::glass_ui as ui;
use home_tabs::HomeTab;
use horizon_launcher::packs::Kind as PackKind;

impl Launcher {
    /// The open tab's content; Home itself has its own.
    pub(super) fn home_tab_body(
        &mut self,
        open: HomeTab,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        match open {
            HomeTab::Overview => None,
            HomeTab::Mods => Some(self.glass_instance_mods(cx).into_any_element()),
            HomeTab::Worlds => self.glass_worlds(cx).map(IntoElement::into_any_element),
            HomeTab::Multiplayer => self
                .glass_multiplayer(cx)
                .map(IntoElement::into_any_element),
            HomeTab::Packs => self
                .glass_packs(PackKind::Resource, cx)
                .map(IntoElement::into_any_element),
            HomeTab::Shaders => self
                .glass_packs(PackKind::Shader, cx)
                .map(IntoElement::into_any_element),
            HomeTab::Screenshots => Some(
                self.glass_screenshots(cx)
                    .map(IntoElement::into_any_element)
                    .unwrap_or_else(|| empty_tab(tr("No screenshots yet. Press F2 in the game."))),
            ),
            HomeTab::Console => self.glass_console(cx).map(IntoElement::into_any_element),
        }
    }
}

/// A tab's name and icon.
pub(super) fn tab_label(tab: HomeTab) -> (&'static str, &'static str) {
    match tab {
        HomeTab::Overview => (tr("Home"), "clock"),
        HomeTab::Mods => (tr("Mods"), "puzzle"),
        HomeTab::Packs => (tr("Resource packs"), "package-01"),
        HomeTab::Shaders => (tr("Shaders"), "flash"),
        HomeTab::Worlds => (tr("Worlds"), "earth"),
        HomeTab::Multiplayer => (tr("Servers"), "user-multiple-02"),
        HomeTab::Screenshots => (tr("Screenshots"), "image-01"),
        HomeTab::Console => (tr("Log"), "computer-terminal-01"),
    }
}

/// A release's changes: each section's name and its lines.
pub(super) type Sections = Vec<(String, Vec<String>)>;

/// An empty tab's one line.
fn empty_tab(line: &str) -> AnyElement {
    ui::empty().child(line.to_string()).into_any_element()
}

/// What a release tells a player. A release body that has a `### For players` section is
/// written for them: only that section's bullets show. Any other body is the maintainers' list
/// of changes: it shows as a one-line summary with the list behind "Technical details".
pub(super) enum PatchNotes {
    ForPlayers(Vec<String>),
    Technical(Sections),
}

pub(super) fn patch_notes(body: &str) -> Option<PatchNotes> {
    let mut sections = patch_sections(body);
    if let Some(i) = sections
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case("For players"))
    {
        return Some(PatchNotes::ForPlayers(sections.swap_remove(i).1));
    }
    (!sections.is_empty()).then_some(PatchNotes::Technical(sections))
}

/// A release's changes by section ("### New", "### Fixed"), each line without its pull request
/// numbers; the contributors' thanks and what follows the notes are left out.
pub(super) fn patch_sections(body: &str) -> Sections {
    let mut out: Sections = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix("### ") {
            out.push((name.trim().to_string(), Vec::new()));
        } else if line == "---" || line.starts_with("Your launcher updates itself") {
            break;
        } else if let (Some(item), Some((section, items))) =
            (line.strip_prefix("- "), out.last_mut())
        {
            if section.as_str() != "Contributors" {
                items.push(strip_refs(item));
            }
        }
    }
    out.retain(|(name, items)| name != "Contributors" && !items.is_empty());
    out
}

/// "Fix the picker (#6389, fixes #6342)" → "Fix the picker".
fn strip_refs(item: &str) -> String {
    let mut s = item.trim();
    while let Some(open) = s.rfind(" (") {
        let tail = &s[open..];
        if tail.ends_with(')') && tail.contains('#') {
            s = s[..open].trim_end();
        } else {
            break;
        }
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_notes_win_over_the_technical_list() {
        let body = "Intro.\n\n### For players\n- Mods load faster (#1)\n- Fixed a crash on the title screen\n\n### Fixed\n- Rollup 3: #4, #5 stages (#6)\n\nThanks to @a.";
        match patch_notes(body) {
            Some(PatchNotes::ForPlayers(items)) => assert_eq!(
                items,
                vec!["Mods load faster", "Fixed a crash on the title screen"]
            ),
            _ => panic!("expected the player section"),
        }
    }

    #[test]
    fn a_body_without_player_notes_keeps_its_list_as_technical() {
        let body = "A long intro paragraph.\n\n### Fixed\n- Sync upstream to 7b42678bcd (#2922)\n- Make CI failures readable (#2993)\n\nThanks to @arismoko.\n\n---\nLegal.";
        match patch_notes(body) {
            Some(PatchNotes::Technical(sections)) => {
                assert_eq!(sections.len(), 1);
                assert_eq!(sections[0].1.len(), 2);
            }
            _ => panic!("expected a technical list"),
        }
        assert!(patch_notes("Only an intro.").is_none());
    }

    #[test]
    fn a_release_body_becomes_its_sections_without_refs_or_thanks() {
        let body = "### New\n- Native mods: export a headless engine (#6462)\n\n### Fixed\n- Play with friends: any port (#6363, fixes #6342)\n- Keep (this) aside\n\n### Contributors\nThanks to @a.\n\nYour launcher updates itself. New here?\n\n---\nNot an official Minecraft product.";
        assert_eq!(
            patch_sections(body),
            vec![
                (
                    "New".to_string(),
                    vec!["Native mods: export a headless engine".to_string()]
                ),
                (
                    "Fixed".to_string(),
                    vec![
                        "Play with friends: any port".to_string(),
                        "Keep (this) aside".to_string()
                    ]
                ),
            ]
        );
    }
}
