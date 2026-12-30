//! A separate test process because RedirectionGuard applies to the whole process.
//! Run as a standard user on Windows 11 / Server 2025 to exercise error 448.
#![cfg(windows)]

use horizon_client_lib::{mod_content, packs};
use horizon_mod_package::enabled::EnabledMods;
use std::{fs, path::Path};
use windows_sys::Win32::System::Threading::{
    ProcessRedirectionTrustPolicy, SetProcessMitigationPolicy,
};

#[test]
fn guarded_resource_overlays() {
    let scratch = tempfile::tempdir().unwrap();
    let base = scratch.path().join("base");
    let cache = scratch.path().join("cache");
    let file = "assets/test/example";
    fs::create_dir_all(base.join("assets/test")).unwrap();
    fs::write(base.join("horizon-resources.json"), b"{}").unwrap();
    fs::write(base.join(file), b"original").unwrap();
    let inventory = EnabledMods::new([("code_only".into(), mod_api::Side::Both)]);
    let build = || {
        let mods =
            mod_content::resource_root(&base, Path::new(""), &[], &cache, &inventory).unwrap();
        let pack = cache.join("pack");
        packs::build_overlay(&base, &[], &pack).unwrap();
        [mods, pack]
    };
    let roots = build();
    for root in &roots {
        assert_eq!(fs::read(root.join(file)).unwrap(), b"original");
    }

    let enforce = 1u32;
    // SAFETY: the policy takes a DWORD of flags, valid for the duration of this call.
    let ok = unsafe {
        SetProcessMitigationPolicy(
            ProcessRedirectionTrustPolicy,
            (&raw const enforce).cast(),
            size_of_val(&enforce),
        )
    };
    if ok == 0 {
        // Earlier Windows versions don't know this policy.
        assert_eq!(std::io::Error::last_os_error().raw_os_error(), Some(87));
        return;
    }
    // An administrator's junctions remain trusted. On CI, require a standard-user run.
    if fs::read(roots[0].join(file)).is_err() {
        for root in &roots {
            assert_eq!(
                fs::read(root.join(file)).unwrap_err().raw_os_error(),
                Some(448)
            );
        }
        eprintln!("RedirectionGuard refused both cached junctions (os error 448)");
        // A blocked source supplied by the player is theirs to fix.
        let source = roots[0].join("assets");
        let err = packs::build_overlay(&source, &[], &cache.join("other")).unwrap_err();
        assert!(err.to_string().contains(&*source.to_string_lossy()));
        assert!(fs::symlink_metadata(&source).unwrap().is_symlink());
    }

    // Rebuild an unreadable cache, then reuse the fallback.
    for _ in 0..2 {
        for root in build() {
            assert_eq!(fs::read(root.join(file)).unwrap(), b"original");
        }
    }
    for root in roots {
        fs::remove_dir_all(root).unwrap();
    }
    assert_eq!(fs::read(base.join(file)).unwrap(), b"original");
}
