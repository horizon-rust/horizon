//! Quick play, and the builds the release list shows beside the releases.
use super::*;

/// Installed releases that need their own row once the catalog request settles.
/// Native and imported builds already have dedicated sections.
fn unlisted_version(releases: &Load<Vec<Release>>, tag: &str) -> bool {
    if native_mods::is_native(tag) || build_import::is_imported(tag) {
        return false;
    }
    match releases {
        Load::Loading => false,
        Load::Ready(list) => !list.iter().any(|r| r.tag == tag),
        Load::Failed(_) => true,
    }
}

impl Launcher {
    /// Plays the selected instance straight into a world (`--world`) or a server (`--server`):
    /// flags every Horizon release takes.
    pub(crate) fn quick_play(&mut self, flag: &'static str, value: String) {
        self.quick_play = Some((flag, value));
        self.play();
        if self.starting_client.is_none() {
            self.quick_play = None;
        }
    }

    /// The installed builds that are not releases, available to switch to even offline.
    pub(super) fn local_build_sections(
        &self,
        on_disk: &dyn Fn(&String) -> Option<u64>,
        pick: &dyn Fn(&str, &mut Context<Self>) -> Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Vec<Div> {
        let mut section = |title: &str, is: &dyn Fn(&str) -> bool, note: Option<&str>| {
            self.glass_local_builds(title, is, note, on_disk, pick, cx)
        };
        [
            section(tr("Native mod builds"), &native_mods::is_native, None),
            section(
                tr("Imported builds"),
                &build_import::is_imported,
                Some(tr(
                    "Unsigned: you picked these programs yourself, and Horizon can't \
                    check where they came from. Updates never replace them.",
                )),
            ),
            section(
                tr("On this computer"),
                &|tag| unlisted_version(&self.releases, tag),
                Some(tr(
                    "Not in Horizon's version list right now. You can still play or remove them.",
                )),
            ),
        ]
        .into_iter()
        .flatten()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, name: &str, nightly: bool) -> Release {
        Release {
            tag: tag.into(),
            name: name.into(),
            body: String::new(),
            date: "2026-12-15".into(),
            time: String::new(),
            asset: None,
            withdrawn: false,
            prerelease: false,
            nightly: nightly.then(|| "nightly".into()),
            minecraft: Some("26.4".into()),
        }
    }

    #[test]
    fn installed_releases_stay_selectable_when_missing_from_the_catalog() {
        let installed = [
            "v0.2.0",
            "v0.1.0",
            "native-test",
            "imported-2026-12-15-abcdef0",
        ];
        let unlisted = |releases| {
            installed
                .into_iter()
                .filter(|tag| unlisted_version(&releases, tag))
                .collect::<Vec<_>>()
        };
        assert!(unlisted(Load::Loading).is_empty());
        assert_eq!(
            unlisted(Load::Failed("offline".into())),
            ["v0.2.0", "v0.1.0"]
        );
        assert_eq!(unlisted(Load::Ready(vec![])), ["v0.2.0", "v0.1.0"]);
        assert_eq!(
            unlisted(Load::Ready(vec![release("v0.2.0", "v0.2.0", false)])),
            ["v0.1.0"]
        );
    }
}
