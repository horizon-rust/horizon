//! The Versions page's Minecraft versions (#23669): Horizon's builds grouped by the Minecraft version each
//! plays, as the signed releases list names it ([`horizon_release_sign::dist::Tag::minecraft`]). Every
//! Minecraft version group keeps all of its builds, newest first; earlier versions are marked outdated
//! and unsupported. Builds no one names a version for stay listed after them, as they were.

use crate::backend::Release;
use std::path::Path;

/// The longest Minecraft version shown. The list is signed, but what it names is still text on a page.
const LONGEST: usize = 32;

/// `version` when it reads as a Minecraft version (`26.4`, `1.21.4`, `26.4-rc1`, `26w14a`): ASCII letters,
/// digits and `.-+_`, at most [`LONGEST`] characters. Anything else counts as not named.
pub fn name(version: &str) -> Option<&str> {
    let v = version.trim();
    let fits = |c: char| c.is_ascii_alphanumeric() || ".-+_".contains(c);
    (!v.is_empty() && v.len() <= LONGEST && v.chars().all(fits)).then_some(v)
}

/// One Minecraft version's builds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub minecraft: String,
    /// Indexes into the release list, newest first.
    pub builds: Vec<usize>,
}

/// A release list by Minecraft version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Groups {
    /// The current Nightly's Minecraft version: every build of it.
    pub current: Group,
    /// Each earlier Minecraft version, newest first, with every build of it.
    pub earlier: Vec<Group>,
    /// Builds whose Minecraft version isn't known, newest first.
    pub unknown: Vec<usize>,
}

/// `releases` (newest first, as [`crate::backend::releases`] gives them) by Minecraft version. The current
/// version is the current Nightly's (the newest one with a build here, the one updates install), else the
/// newest build's that names one. Returns `None` when no build names a version, or when the current
/// Nightly itself lacks valid Minecraft metadata (falling back to the flat list so the actual current
/// Nightly stays visible and an older tagged build is never promoted to Current).
pub fn groups(releases: &[Release]) -> Option<Groups> {
    let mut found: Vec<Group> = Vec::new();
    let mut unknown = Vec::new();
    for (i, release) in releases.iter().enumerate() {
        let Some(version) = release.minecraft.as_deref().and_then(name) else {
            unknown.push(i);
            continue;
        };
        match found.iter_mut().find(|g| g.minecraft == version) {
            Some(group) => group.builds.push(i),
            None => found.push(Group {
                minecraft: version.to_owned(),
                builds: vec![i],
            }),
        }
    }
    if found.is_empty() {
        return None;
    }
    let at = match releases
        .iter()
        .find(|r| r.nightly.is_some() && !r.prerelease)
    {
        Some(nightly) => {
            let version = nightly.minecraft.as_deref().and_then(name)?;
            found.iter().position(|g| g.minecraft == version)?
        }
        None => 0,
    };
    let current = found.remove(at);
    Some(Groups {
        current,
        earlier: found,
        unknown,
    })
}

/// The validated Minecraft version `tag` plays according to `releases`, if known.
pub fn minecraft_of<'a>(releases: &'a [Release], tag: &str) -> Option<&'a str> {
    releases
        .iter()
        .find(|r| r.tag == tag)
        .and_then(|r| r.minecraft.as_deref())
        .and_then(name)
}

/// The Minecraft version an installed build plays, from its own `research-lock.json`; None when it has
/// none or names no version.
pub fn installed_minecraft(dir: &Path) -> Option<String> {
    let lock: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("research-lock.json")).ok()?)
            .ok()?;
    name(lock["minecraft"]["version"].as_str()?).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(tag: &str, minecraft: Option<&str>, current: bool) -> Release {
        Release {
            tag: tag.into(),
            name: String::new(),
            body: String::new(),
            date: String::new(),
            time: String::new(),
            asset: Some(("https://dl.example/x".into(), 1)),
            withdrawn: false,
            prerelease: !current,
            nightly: Some("nightly".into()),
            minecraft: minecraft.map(str::to_owned),
        }
    }

    #[test]
    fn a_list_that_names_no_version_keeps_the_page_as_it_was() {
        let list = [build("nightly-2026-12-13-7ec3f5b", None, true)];
        assert_eq!(groups(&list), None);
        assert_eq!(groups(&[]), None);
    }

    #[test]
    fn missing_or_invalid_minecraft_on_current_nightly_falls_back_to_flat_list() {
        let missing = [
            build("nightly-2027-01-03-ccccccc", None, true),
            build("nightly-2026-12-13-aaaaaaa", Some("26.3"), false),
        ];
        assert_eq!(groups(&missing), None);

        let invalid = [
            build("nightly-2027-01-03-ccccccc", Some("<bad>"), true),
            build("nightly-2026-12-13-aaaaaaa", Some("26.3"), false),
        ];
        assert_eq!(groups(&invalid), None);
    }

    #[test]
    fn the_current_version_lists_every_build_and_earlier_ones_follow_newest_first() {
        let list = [
            build("nightly-2027-01-03-ccccccc", Some("26.4"), true),
            build("nightly-2027-01-02-bbbbbbb", Some("26.4"), false),
            build("nightly-2026-12-30-aaaaaaa", Some("26.3"), false),
            build("nightly-2026-12-06-11cd443", None, false),
            build("nightly-2026-09-01-0000000", Some("26.2"), false),
        ];
        assert_eq!(
            groups(&list),
            Some(Groups {
                current: Group {
                    minecraft: "26.4".into(),
                    builds: vec![0, 1],
                },
                earlier: vec![
                    Group {
                        minecraft: "26.3".into(),
                        builds: vec![2],
                    },
                    Group {
                        minecraft: "26.2".into(),
                        builds: vec![4],
                    },
                ],
                unknown: vec![3],
            })
        );
    }

    #[test]
    fn the_current_version_is_the_current_nightlys_even_when_an_older_version_lists_first() {
        // A later build of an earlier version (a backport) may sort above the current Nightly.
        let list = [
            build("nightly-2027-02-02-ddddddd", Some("26.3"), false),
            build("nightly-2027-02-01-ccccccc", Some("26.4"), true),
        ];
        let groups = groups(&list).expect("both name a version");
        assert_eq!(groups.current.minecraft, "26.4");
        assert_eq!(groups.earlier[0].minecraft, "26.3");
    }

    #[test]
    fn only_names_that_read_as_a_version_count() {
        for good in ["26.4", "1.21.4", "26.4-rc1", "26w14a", " 26.3 "] {
            assert!(name(good).is_some(), "{good}");
        }
        for bad in ["", "26.4 <b>", "26.4\nnext", "üñí", &"9".repeat(40)] {
            assert_eq!(name(bad), None, "{bad:?}");
        }
        let list = [build("nightly-2026-12-13-7ec3f5b", Some("<script>"), true)];
        assert_eq!(groups(&list), None);
    }
}
