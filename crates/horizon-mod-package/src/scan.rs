//! The typed manifest input and game-code requirements shared by both uses scanners.
use crate::Manifest;
use mod_source::mod_uses::{self, DeclaredGameCode, ManifestUses, ModInput, ReadError};
use mod_surface::uses::{Entry, Origin, Used, Uses, game_fn_id, game_internal_id, game_loop_id};
use std::collections::BTreeMap;
use std::path::Path;

fn normalize_root(path: &str) -> Option<String> {
    if path.starts_with('/') || path.starts_with('\\') || path.contains(':') {
        return None;
    }
    let path = path.replace('\\', "/");
    let mut parts = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            part => parts.push(part),
        }
    }
    let path = parts.join("/");
    (!path.is_empty() && path.ends_with(".rs")).then_some(path)
}

fn production_roots(root: &Path, manifest: &Manifest) -> (Vec<String>, bool) {
    let mut roots = Vec::new();
    if let Some(native) = &manifest.native {
        roots.extend(
            native
                .mixin
                .iter()
                .filter_map(|row| normalize_root(&row.helper)),
        );
        roots.extend(
            native
                .r#loop
                .iter()
                .filter_map(|row| normalize_root(&row.helper)),
        );
        roots.extend(
            native
                .module
                .iter()
                .filter_map(|row| normalize_root(&row.source)),
        );
    }

    let unclear = false;
    let cargo = root.join("Cargo.toml");
    if cargo.is_file() {
        let text = match std::fs::read_to_string(&cargo) {
            Ok(text) => text,
            Err(_) => return (roots, true),
        };
        let table: toml::Value = match toml::from_str(&text) {
            Ok(table) => table,
            Err(_) => return (roots, true),
        };
        if let Some(lib) = table.get("lib") {
            let Some(lib) = lib.as_table() else {
                return (roots, true);
            };
            if let Some(path) = lib.get("path") {
                let Some(path) = path.as_str().and_then(normalize_root) else {
                    return (roots, true);
                };
                if path != "src/lib.rs" {
                    roots.push(path);
                }
            }
        }
    }

    roots.sort();
    roots.dedup();
    (roots, unclear)
}

/// Read the mod's sources and manifest, refusing exact-build-only declarations.
pub fn read_mod_input(root: &Path) -> Result<ModInput, ReadError> {
    mod_uses::read_with_manifest(root, |path| {
        let manifest = Manifest::read_file(path).map_err(ReadError::Manifest)?;
        let (production_roots, production_roots_unclear) = production_roots(root, &manifest);
        if let Some(why) = manifest.exact_build_reason() {
            return Err(ReadError::Exact(why));
        }
        let mut game_code = DeclaredGameCode::default();
        if let Some(native) = &manifest.native {
            game_code
                .functions
                .extend(native.mixin.iter().map(|row| row.target.clone()));
            game_code
                .loops
                .extend(native.r#loop.iter().map(|row| row.name.clone()));
        }
        game_code.internals.extend(
            manifest
                .internals
                .iter()
                .map(|row| (row.kind.clone(), row.path.clone())),
        );
        Ok(ManifestUses {
            manifest_names: manifest
                .capabilities
                .iter()
                .map(ToString::to_string)
                .collect(),
            game_code,
            production_roots,
            production_roots_unclear,
        })
    })
}

/// Include the declared game code using the selected build’s fingerprints.
pub fn attach_game_code(
    uses: &mut Uses,
    game_code: &DeclaredGameCode,
    game_fingerprints: &BTreeMap<String, String>,
) -> Result<(), String> {
    if game_code.is_empty() {
        return Ok(());
    }
    let required_ids = game_code
        .functions
        .iter()
        .map(|target| game_fn_id(target))
        .chain(game_code.loops.iter().map(|name| game_loop_id(name)))
        .chain(
            game_code
                .internals
                .iter()
                .map(|(kind, path)| game_internal_id(kind.as_deref().unwrap_or("any"), path)),
        );
    for id in required_ids {
        let Some(hash) = game_fingerprints.get(&id) else {
            return Err(format!("missing game-code fingerprint for {id}"));
        };
        uses.items.push(Used {
            entry: Entry {
                id,
                hash: hash.clone(),
                impls: Vec::new(),
                built: None,
                fields_hash: None,
                fields: Vec::new(),
                built_at: None,
                paths: Vec::new(),
                reached_from: Vec::new(),
                version: None,
            },
            origin: Origin::Manifest,
            note: None,
        });
    }
    uses.items.sort_by(|a, b| a.entry.id.cmp(&b.entry.id));
    uses.items.dedup_by(|a, b| a.entry.id == b.entry.id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    const HEADER: &str = "id = 'sample'\nname = 'Sample'\nversion = '1.0.0'\napi = '0.2'\ncapabilities = ['registries']\n";

    #[test]
    fn keeps_a_manifest_named_helper_reached_only_by_cfg_test() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "horizon-mod.toml",
            &format!(
                "{HEADER}[native]\ngame = '26.4'\nhorizon = '{}'\nmixins = '{}'\n\n[[native.mixin]]\nid = 'helper'\ntarget = 'game::Game::tick'\nkind = 'HEAD'\nhelper = 'src/helper.rs'\n",
                "a".repeat(40),
                "b".repeat(40)
            ),
        );
        write(dir.path(), "src/lib.rs", "#[cfg(test)] mod helper;\n");
        write(
            dir.path(),
            "src/helper.rs",
            "fn helper(value: mod_api::ScreenSlot) {}\n",
        );

        let input = read_mod_input(dir.path()).unwrap();
        let paths: Vec<_> = input
            .sources
            .iter()
            .map(|(path, _)| path.as_str())
            .collect();
        assert_eq!(paths, ["src/helper.rs", "src/lib.rs"]);
    }

    #[test]
    fn keeps_a_non_default_cargo_lib_path_reached_only_by_cfg_test() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "horizon-mod.toml", HEADER);
        write(
            dir.path(),
            "Cargo.toml",
            "[package]\nname = 'sample'\nversion = '1'\n\n[lib]\npath = 'src/entry.rs'\n",
        );
        write(dir.path(), "src/lib.rs", "#[cfg(test)] mod entry;\n");
        write(
            dir.path(),
            "src/entry.rs",
            "fn entry(value: mod_api::ScreenSlot) {}\n",
        );

        let input = read_mod_input(dir.path()).unwrap();
        let paths: Vec<_> = input
            .sources
            .iter()
            .map(|(path, _)| path.as_str())
            .collect();
        assert_eq!(paths, ["src/entry.rs", "src/lib.rs"]);
    }
}
