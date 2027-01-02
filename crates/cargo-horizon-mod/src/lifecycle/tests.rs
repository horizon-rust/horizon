use super::*;
use mod_surface::uses::{Built, Entry};
use serde_json::json;

const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn group() -> serde_json::Value {
    json!({"name": "Neighbor notifications", "level": "preview", "owner": "Blocks", "design": 42,
        "deprecated_since": "2028-02-29", "replacement": "Use neighbor_changed_v2",
        "items": ["hook:neighbor_changed", "type:NeighborEvent"], "calls": ["Hooks::neighbor_changed"]})
}
fn doc(groups: &[serde_json::Value]) -> String {
    json!({"schema":1,"groups":groups}).to_string()
}
fn used(id: &str, origin: Origin) -> Used {
    Used {
        entry: Entry {
            id: id.into(),
            hash: "0".repeat(32),
            impls: vec![],
            built: Some(Built::None),
            fields_hash: None,
            fields: vec![],
            built_at: None,
            paths: vec![],
            reached_from: vec![],
            version: None,
        },
        origin,
        note: None,
    }
}

#[test]
fn warning_uses_a_direct_source_location_once_per_group() {
    let catalog = Catalog::read(&doc(&[group()])).unwrap();
    let uses = Uses {
        items: vec![
            used(
                "type:NeighborEvent",
                Origin::Via("hook:neighbor_changed".into()),
            ),
            used(
                "hook:neighbor_changed",
                Origin::Source {
                    file: "src/mod.rs".into(),
                    line: 17,
                },
            ),
        ],
    };
    for wasm in [false, true] {
        let report = catalog.report(&uses, wasm, B);
        assert_eq!(report.lines().count(), 1);
        for part in [
            B,
            "hook:neighbor_changed",
            "src/mod.rs:17",
            "2028-02-29",
            "Use neighbor_changed_v2",
        ] {
            assert!(report.contains(part), "{report}");
        }
    }
    let migrated = Uses {
        items: vec![used("hook:neighbor_changed_v2", Origin::Manifest)],
    };
    assert!(catalog.report(&migrated, true, B).is_empty());
}

#[test]
fn only_exact_source_calls_can_match_a_wasm_only_annotation() {
    let mut g = group();
    g["items"] = json!([]);
    let catalog = Catalog::read(&doc(&[g])).unwrap();
    let uses = Uses {
        items: vec![used(
            "hook:neighbor_changed",
            Origin::Source {
                file: "src/lib.rs".into(),
                line: 2,
            },
        )],
    };
    assert!(catalog.report(&uses, false, A).is_empty());
    assert!(
        catalog
            .report(&uses, true, A)
            .contains("hook:neighbor_changed")
    );
    let unrelated = Uses {
        items: vec![used("hook:neighbor_changed.data", Origin::Manifest)],
    };
    assert!(catalog.report(&unrelated, true, A).is_empty());
    for origin in [Origin::Via("trait:Hooks".into()), Origin::Manifest] {
        let indirect = Uses {
            items: vec![used("hook:neighbor_changed", origin)],
        };
        assert!(catalog.report(&indirect, true, A).is_empty());
    }
}

#[test]
fn guidance_alone_is_not_deprecation_and_ambiguous_or_malformed_metadata_is_unknown() {
    assert!(Catalog::read(include_str!("../../../../tools/ci/api-lifecycle.json")).is_some());
    let mut plain = group();
    plain.as_object_mut().unwrap().remove("deprecated_since");
    plain.as_object_mut().unwrap().remove("replacement");
    plain["guidance"] = json!("Support the old callers.");
    let uses = Uses {
        items: vec![used("hook:neighbor_changed", Origin::Manifest)],
    };
    assert!(
        Catalog::read(&doc(&[plain]))
            .unwrap()
            .report(&uses, true, A)
            .is_empty()
    );
    assert!(Catalog::read(&doc(&[group(), group()])).is_none());
    for (field, value) in [
        ("deprecated_since", "2027-02-29"),
        ("replacement", ""),
        ("level", "experimental"),
        ("name", "\u{1b}[31m"),
    ] {
        let mut invalid = group();
        invalid[field] = json!(value);
        assert!(Catalog::read(&doc(&[invalid])).is_none());
    }
    assert!(Catalog::read(&" ".repeat(MAX as usize + 1)).is_none());
    assert!(Catalog::read(r#"{"schema":1,"schema":1,"groups":[]}"#).is_none());
}

#[test]
fn cache_is_bounded_and_bound_to_the_requested_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let raw = doc(&[group()]);
    catalog(dir, A, true, |url| {
        assert_eq!(
            url,
            format!(
                "{}{A}/tools/ci/api-lifecycle.json",
                horizon_addresses::GITHUB_RAW_REPO_PREFIX
            )
        );
        Some(raw)
    })
    .unwrap();
    assert!(catalog(dir, A, false, |_| panic!("offline fetch")).is_some());
    fs::copy(
        dir.join(format!("{A}.catalog")),
        dir.join(format!("{B}.catalog")),
    )
    .unwrap();
    assert!(catalog(dir, B, false, |_| panic!("offline fetch")).is_none());
    assert!(catalog(dir, "main", true, |_| panic!("unverified build")).is_none());
    assert!(catalog(dir, B, true, |_| None).is_none());
}

#[cfg(unix)]
#[test]
fn cache_does_not_follow_linked_entries_or_directories() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let cache = home.join("cache");
    let outside = root.path().join("outside");
    fs::create_dir_all(&cache).unwrap();
    fs::create_dir(&outside).unwrap();
    let raw = doc(&[group()]);
    let original = format!("{A}\n{raw}");
    let file = outside.join("other");
    fs::write(&file, &original).unwrap();
    symlink(&file, cache.join(format!("{A}.catalog"))).unwrap();
    assert!(catalog(&cache, A, false, |_| panic!("offline")).is_none());
    assert!(catalog(&cache, A, true, |_| Some(doc(&[]))).is_some());
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    assert!(
        fs::symlink_metadata(cache.join(format!("{A}.catalog")))
            .unwrap()
            .is_symlink()
    );
    symlink(&outside, home.join("linked")).unwrap();
    let via_dir = home.join("linked");
    for cache in [via_dir.clone(), via_dir.join("nested")] {
        assert!(catalog(&cache, B, true, |_| Some(raw.clone())).is_some());
        assert!(catalog(&cache, B, false, |_| panic!("offline")).is_none());
    }
    assert_eq!(outside.read_dir().unwrap().count(), 1);
}
