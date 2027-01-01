//! Rebuild only the function copies against the libraries of a live, opted-in game.
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn restart() -> String {
    tr("Native mod inputs changed outside the mixins. Rebuild and restart to apply.").into()
}

#[derive(Serialize, Deserialize)]
struct Inputs {
    digest: String,
    helpers: BTreeSet<String>,
    shared: BTreeSet<String>,
}

// A #[path] or include! can leave ./ and ../ in dep-info.
fn dependency_path(word: &str) -> PathBuf {
    let mut path = PathBuf::new();
    let word = word.trim_end_matches(':').replace('\0', " ");
    for component in Path::new(&word).components() {
        match component {
            std::path::Component::ParentDir => {
                path.pop();
            }
            _ => path.push(component),
        }
    }
    path
}

/// A helper can also be a module or include! of the mod itself. Trust rustc's
/// actual dependency list, even for a file named src/mixins/something.rs.
fn inputs(project: &api::Project<'_>, library: &Path) -> Option<Inputs> {
    let bundle = project.bundle;
    if !bundle.native().r#loop.is_empty() {
        return None;
    }
    let direct = library.with_file_name(format!("{}.d", project.crate_name()));
    // rustc and Cargo both use Make escaping for spaces. Keep an escaped
    // space inside its path when splitting. Package names are ASCII and must
    // also be distinct on case-insensitive file systems.
    let deps = fs::read_to_string(direct)
        .or_else(|_| fs::read_to_string(library.with_extension("d")))
        .ok()?
        .replace("\\ ", "\0")
        .replace('\\', "/")
        .to_ascii_lowercase();
    let paths: Vec<_> = deps.split_ascii_whitespace().map(dependency_path).collect();
    let compiled = |name: &str| {
        let name = name.to_ascii_lowercase();
        paths.iter().any(|path| path.ends_with(&name))
    };
    if !compiled(project.lib_path()) {
        return None;
    }
    let files = package::checked_files(bundle).ok()?;
    let mut shared: BTreeSet<_> = bundle
        .native()
        .mixin
        .iter()
        .filter(|row| {
            compiled(&row.helper)
                || bundle
                    .native()
                    .module
                    .iter()
                    .any(|m| m.source == row.helper)
        })
        .map(|row| row.helper.clone())
        .collect();
    if compiled(NATIVE_MANIFEST) {
        shared.insert(NATIVE_MANIFEST.to_owned());
    }
    let mut inputs = Inputs {
        digest: String::new(),
        helpers: bundle
            .native()
            .mixin
            .iter()
            .map(|m| m.helper.clone())
            .collect(),
        shared,
    };
    inputs.digest = inputs.digest(bundle, files).ok()?;
    Some(inputs)
}

impl Inputs {
    fn digest(
        &self,
        bundle: &Bundle,
        mut files: BTreeMap<String, Vec<u8>>,
    ) -> Result<String, String> {
        if !bundle.native().r#loop.is_empty() {
            return Err(restart());
        }
        // include_str!("../horizon-mod.toml") makes even the mixin
        // declarations part of the mod library's compiled inputs.
        if !self.shared.contains(NATIVE_MANIFEST) {
            let manifest = files.get_mut(NATIVE_MANIFEST).ok_or_else(restart)?;
            let mut table: toml::Table = std::str::from_utf8(manifest)
                .map_err(|_| restart())?
                .parse()
                .map_err(|_| restart())?;
            table
                .get_mut("native")
                .and_then(toml::Value::as_table_mut)
                .ok_or_else(restart)?
                .remove("mixin");
            *manifest = table.to_string().into_bytes();
        }
        // A removed row may leave its old file behind. Conversely a new row
        // cannot reclassify an existing ordinary file: it was hashed at startup.
        for name in &self.helpers {
            if name.starts_with("src/") && name.ends_with(".rs") && !self.shared.contains(name) {
                files.remove(name);
            }
        }
        Ok(package::source_digest(&files))
    }
}

/// Old builds or builds without compiler provenance can still start normally.
pub(super) fn record(about: &mut Value, mods: &[Bundle], libraries: &[PathBuf]) {
    let inputs: Option<BTreeMap<_, _>> = mods
        .iter()
        .map(|bundle| {
            let project = api::Project::read(bundle).ok()?;
            let name = prebuilt::dylib_name(&project.crate_name());
            let library = libraries
                .iter()
                .find(|file| file.file_name().is_some_and(|n| n == name.as_str()))?;
            Some((&bundle.manifest.id, inputs(&project, library)?))
        })
        .collect();
    about["mixin_reload"] = json!(inputs.is_some());
    about["reload_inputs"] = json!(inputs);
}

#[derive(Deserialize)]
struct Running {
    folder: PathBuf,
    startup: String,
    #[serde(default)]
    helpers: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Deserialize)]
struct Build {
    horizon: String,
    base: String,
    target: String,
    reload_inputs: BTreeMap<String, Inputs>,
    reload_sdk: String,
    libraries: Vec<library_record::Library>,
}

fn checked_record(running: &Running) -> Result<Build, String> {
    let bytes = fs::read(running.folder.join("native-mods.json")).map_err(|e| e.to_string())?;
    if format!("{:x}", Sha256::digest(&bytes)) != running.startup {
        return Err(restart());
    }
    let build: Build = serde_json::from_slice(&bytes).map_err(|_| restart())?;
    if !is_revision(&build.horizon) {
        return Err(restart());
    }
    Ok(build)
}

pub fn reload_mixins(
    folder: &Path,
    verbose: bool,
    progress: impl Fn(Step),
    send: impl Fn(&str) -> Result<Value, String>,
) -> Result<u64, String> {
    require_consent().map_err(String::from)?;
    if !world_guard::cli_trusted() {
        return Err(tr("Reloading native code requires --trust-native-code.").into());
    }
    // The initial build verified and cached the signed lists. Read them once
    // without a network refresh on each edit. There is no version selection.
    let _lists = Operation::starting(crate::dist::snapshot);
    CANCEL.store(false, Ordering::Relaxed);
    logged(String::clone, &progress, |lease| {
        let lease = lease.map_err(str::to_owned)?;
        let mut running: Running = serde_json::from_value(send("info")?).map_err(|_| restart())?;
        let mut build = checked_record(&running)?;
        let target = match build.target.as_str() {
            "client" => Target::Client,
            "server" => Target::Server,
            _ => return Err(restart()),
        };
        let incoming = tempfile::tempdir_in(root()).map_err(|e| e.to_string())?;
        let mut digests = std::collections::HashMap::new();
        let bundles = scan_with(folder, |dir| {
            package::snapshot(dir, Some(incoming.path()), &mut digests)
        })?;
        if bundles.len() != build.reload_inputs.len() {
            return Err(restart());
        }
        let revision = &build.horizon;
        let local = crate::developer_install::is_developer(&build.base)
            .then(|| std::env::var_os(prebuilt::DEVELOPER_SDK))
            .flatten();
        let package = if let Some(local) = local {
            prebuilt::developer(revision, target, Path::new(&local))?
        } else {
            let base = sdk_cache::reader();
            let sdk = sdk_cache::index(&base, revision).map_err(|e| e.to_string())?;
            sdk_cache::slices(
                lease,
                &sdk,
                &base,
                prebuilt::Route::Engine,
                target,
                &|_| {},
                &check_cancelled,
            )
            .map_err(|e| e.to_string())?
        };
        if package.identity_hash()? != build.reload_sdk {
            return Err(restart());
        }
        let projects = bundles
            .iter()
            .map(api::Project::read)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| format!("{} {e}", restart()))?;
        let adjusted = renames::sources(&projects, &package.api, &root().join("renamed-mods"))?;
        for bundle in &adjusted.bundles {
            let id = &bundle.manifest.id;
            let inputs = build.reload_inputs.get_mut(id).ok_or_else(restart)?;
            let files = package::checked_files(bundle)?;
            // A later edit can remove a row while keeping its helper file. Carry
            // those names between invocations without changing the startup record.
            let added = running.helpers.entry(id.clone()).or_default();
            added.retain(|path| files.contains_key(path));
            for mixin in &bundle.native().mixin {
                if !inputs.helpers.contains(&mixin.helper) {
                    added.insert(mixin.helper.clone());
                }
            }
            inputs.helpers.extend(added.iter().cloned());
            if inputs.digest(bundle, files)? != inputs.digest {
                return Err(restart());
            }
        }
        running.helpers.retain(|_, names| !names.is_empty());
        let projects = adjusted
            .bundles
            .iter()
            .map(api::Project::read)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        let sources: Vec<_> = bundles
            .iter()
            .map(|b| {
                let id = &b.manifest.id;
                (id.clone(), Some(digests[id].clone()))
            })
            .collect();
        let authorization =
            check_mod_consents(folder, target, true, &sources).map_err(String::from)?;
        let rust = rust_toolchain::install_until(|f| progress(Step::Rust(f)), &check_cancelled)?;
        let patch = prebuilt::reload(
            &rust,
            &package,
            &running.folder,
            &projects,
            &build.libraries,
            verbose,
            &progress,
        )?;
        let file = patch.as_ref().map(|row| running.folder.join(&row.file));
        let result = if approval::granted(&backend::Settings::load(), &authorization.grant) {
            send(
                &json!({
                    "startup": running.startup, "patch": patch, "helpers": running.helpers,
                })
                .to_string(),
            )
        } else {
            Err(Failed::NoConsent.into())
        };
        // Unix keeps the mapped inode alive. Windows can hold the file until exit.
        if let Some(path) = file {
            let _ = fs::remove_file(path);
        }
        result?["patched"].as_u64().ok_or_else(restart)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helper_also_compiled_as_a_module_requires_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("src")).unwrap();
        fs::create_dir(root.join("src/space here")).unwrap();
        fs::write(
            root.join("src/lib.rs"),
            r#"#[path = "space here/../shared.rs"] mod shared;"#,
        )
        .unwrap();
        fs::write(root.join("src/shared.rs"), "pub fn shared() {}").unwrap();
        fs::write(root.join("src/only.rs"), "fn only() {}").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            include_str!("../../../tools/ci/fn-replace-check/alpha/Cargo.toml"),
        )
        .unwrap();
        let base = format!(
            "id='alpha'\nname='Alpha'\nversion='1'\napi='0.2'\ncapabilities=['registries']\n[native]\ngame='26.4.1'\nhorizon='{}'\nmixins='{MIXINS_REV}'\n",
            "a".repeat(40)
        );
        let row = |name: &str| {
            format!(
                "[[native.mixin]]\nid='{name}'\ntarget='horizon_client::game::autosave_interval'\nkind='HEAD'\nhelper='src/{name}.rs'\n"
            )
        };
        fs::write(
            root.join(NATIVE_MANIFEST),
            format!("{base}{}{}", row("only"), row("shared")),
        )
        .unwrap();
        let bundle = || package::read(root).unwrap().unwrap();
        let mut command = Command::new("rustc");
        let result = command
            .current_dir(root)
            .args([
                "--crate-name",
                "fnr_alpha",
                "--crate-type=lib",
                "--emit=dep-info",
                "src/lib.rs",
            ])
            .status()
            .unwrap();
        assert!(result.success());
        let guard = inputs(
            &api::Project::read(&bundle()).unwrap(),
            &root.join(prebuilt::dylib_name("fnr_alpha")),
        )
        .unwrap();
        let digest = || {
            let current = bundle();
            guard
                .digest(&current, package::checked_files(&current).unwrap())
                .unwrap()
        };
        fs::write(root.join("src/only.rs"), "fn only() { return; }").unwrap();
        assert_eq!(digest(), guard.digest);
        fs::write(
            root.join(NATIVE_MANIFEST),
            format!("{base}{}", row("shared")),
        )
        .unwrap();
        assert_eq!(digest(), guard.digest);
        fs::write(root.join("src/shared.rs"), "pub fn shared() { return; }").unwrap();
        assert_ne!(digest(), guard.digest);
    }
}
