//! Identity hashing and row retention helpers for the installed pack list.
use crate::cull::Cull;
use gpui::{Div, IntoElement, ScrollHandle};
use horizon_launcher::browser::installed;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

/// Keep the row awaiting confirmation built while it scrolls out of view.
pub(super) fn column<E: IntoElement>(
    cull: &Cull,
    scroll: &ScrollHandle,
    entries: &[&installed::Entry],
    confirm_remove: Option<&str>,
    row: impl FnMut(usize) -> E,
) -> Div {
    cull.items(items_key(entries));
    cull.column(
        scroll,
        entries.len(),
        8.,
        |i| confirm_remove == Some(entries[i].project.as_str()),
        row,
    )
}

fn items_key(entries: &[&installed::Entry]) -> u64 {
    let mut hasher = DefaultHasher::new();
    for e in entries {
        e.source.hash(&mut hasher);
        e.project.hash(&mut hasher);
        e.file.hash(&mut hasher);
        e.version.hash(&mut hasher);
        e.checksum.hash(&mut hasher);
    }
    hasher.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_items_key_distinguishes_local_archives_sharing_a_mod_id() {
        let local = |file: &str| installed::Entry {
            file: file.into(),
            project: "example_mod".into(),
            source: horizon_launcher::browser::SourceId::Horizon,
            kind: horizon_launcher::browser::Kind::Mod,
            version: "1.0.0".into(),
            slug: "example_mod".into(),
            title: "Example".into(),
            number: "1.0.0".into(),
            checksum: String::new(),
            page: String::new(),
            dependency: false,
            verdict: None,
            skipped: Vec::new(),
            namespaces: Vec::new(),
            required_deps: Vec::new(),
            pinned_deps: Default::default(),
        };
        let first = local("horizon-native-mods/example-a.hmod");
        let second = local("horizon-native-mods/example-b.hmod");
        assert_ne!(
            items_key(&[&first]),
            items_key(&[&second]),
            "swapping a local archive with the same mod id must change the cull items key"
        );
    }
}
