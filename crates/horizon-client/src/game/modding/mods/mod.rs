// game-module-visibility: pub(crate)
//! Mods in the game (`docs/modding/src/how-to/content-mods.md`): content mods' blocks, items, data and
//! assets (`content_root`), and the Mods page's rows. Code mods are native (`native_hooks.rs`)
//! or wasm (`horizon-mod-wasm`, loaded at startup); any other executable file is refused.
use super::{Game, execution_role::ExecutionRole, registration_capability_coverage as coverage};
mod menu_books;
mod standalone;
use horizon_client::{
    lang,
    mod_list::{self, Installed},
};
use horizon_mod_package::manifest::{MissingJar, jar_requirements_for, missing_jars};
use horizon_world::{
    item_defaults::ItemData,
    native_load_context::{LoadContext, LoadInputs},
};
use mod_api::__private::game::*;
use mod_api::RegistrationContext;
use standalone::collect_standalone_models;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

/// Read filesystem-bound package declarations concurrently, retaining dependency order and
/// keeping an individual package's refusal attached to that package.
fn read_contents(
    requests: &[(&Path, &horizon_mod_package::Manifest, Vec<String>)],
) -> Vec<Result<horizon_mod_package::Content, String>> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let next = AtomicUsize::new(0);
    let threads = horizon_threads::worker_count().clamp(1, requests.len().max(1));
    let mut done: Vec<_> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some((path, manifest, declared)) = requests.get(index) else {
                            return done;
                        };
                        let content = if manifest.builtin && path.as_os_str().is_empty() {
                            Ok(horizon_mod_package::Content::declared(&manifest.id))
                        } else {
                            horizon_mod_package::Content::read_declaring(path, manifest, declared)
                        };
                        if declared.is_empty()
                            && let Ok(content) = &content
                        {
                            remember_verdict(path, content);
                        }
                        done.push((index, content));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e))
            })
            .collect()
    });
    done.sort_by_key(|(index, _)| *index);
    done.into_iter().map(|(_, result)| result).collect()
}

#[derive(Default)]
pub(super) struct CodeSwitches {
    disabled: std::collections::BTreeSet<String>,
    applied: std::sync::atomic::AtomicBool,
}

#[derive(Clone, Default)]
pub(super) struct ModsState {
    pub(super) active_condition_root: Option<Arc<horizon_client::mod_content::RootHold>>,
    pub(super) load_condition_candidate: Option<horizon_world::conditions::LoadConditions>,
    /// Flags under which the currently installed content root was prepared.
    pub(super) root_feature_flags: Option<Arc<[String]>>,
    pub(super) load_conditions:
        Arc<std::sync::OnceLock<Result<crate::game::load_conditions::ConditionTable, String>>>,
    pub(super) profession_declarations:
        Arc<std::sync::OnceLock<Vec<(String, mod_api::ProfessionDefinition)>>>,
    pub(super) villager_type_declarations:
        Arc<std::sync::OnceLock<Vec<(String, mod_api::VillagerTypeDefinition)>>>,
    pub(super) villager_types: Arc<
        std::sync::OnceLock<Result<Arc<horizon_client::mobs::villager_types::Registry>, String>>,
    >,
    /// Saved switches gate the first data inventory while registration keeps
    /// its existing startup ordering. Runtime dispatch owns later switches.
    pub(super) code_switches: Option<Arc<CodeSwitches>>,
    /// The original prepared input is fixed for this engine load, shared by
    /// the window and its server. A later data reload must not overlay an
    /// already generated root recursively.
    pub(super) content_base: Arc<std::sync::OnceLock<PathBuf>>,
    /// Shared checks from this launch, including for the integrated server's installed-mod list.
    pub(super) startup_packages: Option<Arc<horizon_mod_package::selection::StartupPackages>>,
    /// `--dev-mod PATH`: content mods always on.
    pub(super) dev: Vec<PathBuf>,
    pub(super) native: std::sync::Arc<horizon_mod_package::runtime::Runtime>,
    pub(super) installation_side: horizon_mod_package::manifest::Side,
    /// Which original jars this run layers: a dedicated server and a headless run leave out
    /// a jar whose `take` names no `data/` (`LaunchArguments::jar_side`).
    pub(super) jar_side: horizon_mod_package::manifest::Side,
    pub(super) overrides_dir: PathBuf,
    pub(super) load_notices: Arc<Mutex<Vec<horizon_mod_package::dependencies::Notice>>>,
    pub(super) selected: std::sync::Arc<[horizon_mod_package::selection::SelectedPackage]>,
    /// The content mods the loaded resources were built with: a switch the
    /// game can apply live moves it to the player's choice (`switch_mods`).
    pub(super) applied: Option<std::collections::BTreeSet<String>>,
    /// A live switch's resource reload is running: when it applied, the server
    /// reloads its data from the new root. Its start, for the log.
    pub(super) live: Option<std::time::Instant>,
    /// The content mods installed, and those of them with only assets and
    /// data (`mod_content::live_switch`): they switch with a world open.
    pub(super) content_ids: std::collections::BTreeSet<String>,
    pub(super) live_ids: std::collections::BTreeSet<String>,
    /// The server's data comes from a root a live switch built, not the one
    /// `res` was loaded from: the world tables are built from it even with no
    /// data pack (`stage_world_tables`).
    pub(super) data_switched: bool,
    /// Structured load refusals, rendered only at the existing Mods-page boundary.
    pub(super) refused: Arc<Mutex<Vec<MissingJar>>>,
    /// Content-only mods whose declarations the content root refused, with why
    /// (`admitted_overlay`): left out of every overlay this selection builds.
    pub(super) content_refused: Arc<Mutex<Vec<(String, String)>>>,
    /// The entries of the mods' datapack registries this world session has published, at the
    /// generation of the load or reload that built them; `None` when no mod declared one.
    pub(super) datapack_registries: Option<Arc<mod_api::DatapackRegistrySet>>,
    /// `Game::mod_data_root`, asked for once: a mod may read settings many times a frame.
    pub(super) data_root: std::sync::OnceLock<PathBuf>,
}

impl ModsState {
    pub(super) fn capture_code_switches(&mut self, disabled: &std::collections::BTreeSet<String>) {
        self.code_switches = Some(Arc::new(CodeSwitches {
            disabled: disabled.clone(),
            applied: Default::default(),
        }));
    }

    fn apply_code_switches(&self, disabled: &std::collections::BTreeSet<String>) {
        for id in mod_api::__private::installed_code_ids() {
            mod_api::__private::set_mod_enabled(id, !disabled.contains(id));
        }
        if let Some(switches) = &self.code_switches {
            switches
                .applied
                .store(true, std::sync::atomic::Ordering::Release);
        }
    }

    pub(in crate::game) fn code_owner_enabled(&self, owner: &str) -> bool {
        let initially_disabled = self.code_switches.as_ref().is_some_and(|switches| {
            !switches.applied.load(std::sync::atomic::Ordering::Acquire)
                && switches.disabled.contains(owner)
        });
        !initially_disabled
            && mod_api::__private::mod_index(owner).is_some_and(mod_api::__private::mod_index_on)
    }

    /// One admission rule for initial composition and later code-only toggles.
    /// Content acceptance belongs to the generation; code admission belongs to
    /// the installed dispatch entries, including their live enabled switches.
    fn enabled_inventory(
        &self,
        accepted_content: impl Fn(&str) -> bool,
    ) -> horizon_mod_package::enabled::EnabledMods {
        let native = self
            .native
            .packages()
            .iter()
            .map(|package| (&package.manifest, true));
        let selected = self.selected.iter().map(|selected| {
            (
                &selected.package.manifest,
                selected.package.manifest.wasm.is_some(),
            )
        });
        horizon_mod_package::enabled::EnabledMods::new(native.chain(selected).filter_map(
            |(manifest, code)| {
                let enabled = if code {
                    self.code_owner_enabled(&manifest.id)
                } else {
                    accepted_content(&manifest.id)
                };
                enabled.then(|| (manifest.id.clone(), manifest.side))
            },
        ))
    }

    pub(super) fn select(
        &mut self,
        game_dir: &std::path::Path,
        enabled: &std::collections::BTreeSet<String>,
    ) {
        self.selected = horizon_mod_package::selection::content_packages_with_snapshot(
            game_dir,
            enabled,
            &self.dev,
            self.startup_packages.as_deref(),
        )
        .filter(|selected| {
            let id = &selected.package.manifest.id;
            // A refused wasm mod's content stays out with its code.
            !self.native.built().iter().any(|built| built.id == *id)
                && !crate::entry::code_startup_refused(id)
        })
        .collect();
        self.refused = Default::default();
        self.content_refused = Default::default();
    }

    /// Leaves `refused`'s mod out of the overlays from here on, when it is a
    /// content-only mod not refused already: a code mod's content stays with its code.
    fn refuse_content(&self, refused: &horizon_client::mod_content::ContentModRefused) -> bool {
        let content_only = self.selected.iter().any(|selected| {
            let manifest = &selected.package.manifest;
            manifest.id == refused.id && manifest.wasm.is_none() && manifest.native.is_none()
        });
        let mut list = self.content_refused.lock().unwrap();
        if !content_only || list.iter().any(|(id, _)| *id == refused.id) {
            return false;
        }
        list.push((refused.id.clone(), refused.to_string()));
        true
    }

    pub(super) fn stage_enabled_inventory(
        &self,
        current_resources: &std::path::Path,
        vanilla_root: &std::path::Path,
    ) -> horizon_client::Result<Option<horizon_assets::resource_source::ResourceRoot>> {
        let previous = horizon_mod_package::enabled::EnabledMods::read(current_resources)?;
        let next = self.enabled_inventory(|id| previous.client_ids().any(|loaded| loaded == id));
        if previous == next && !self.condition_root_needs_reload() {
            return Ok(None);
        }
        let base = self
            .content_base
            .get()
            .cloned()
            .unwrap_or_else(|| vanilla_root.to_path_buf());
        let jars = horizon_client::logging::game_home().join("jars");
        Ok(Some(content_overlay(&base, self, &jars)?.root))
    }

    fn report_refusals(&self, rows: &mut [Installed]) {
        let refused = self.refused.lock().unwrap();
        for row in rows {
            let problems: Vec<_> = refused
                .iter()
                .filter(|missing| missing.owners.contains(&row.id))
                .map(ToString::to_string)
                .chain(
                    (self.content_refused.lock().unwrap().iter())
                        .filter(|(id, _)| *id == row.id)
                        .map(|(_, why)| lang::tr("horizon.mods.screen.not_loaded", &[why])),
                )
                .collect();
            if !problems.is_empty() {
                row.problem = Some(problems.join("\n"));
            }
        }
    }
}

mod item_data_load;
pub(super) use item_data_load::{LoadRole, load_item_data};

/// The built-in registries' names in ID order, with Horizon's own data components.
fn builtin_registry_names(root: &Path) -> horizon_client::Result<BTreeMap<String, Vec<String>>> {
    let mut registries: BTreeMap<_, _> = builtin_registries(root)?
        .registries
        .into_iter()
        .map(|(name, ids)| (name, ids.names))
        .collect();
    if let Some(types) = registries.get_mut("minecraft:data_component_type") {
        types.extend(horizon_protocol::item::custom::entries().map(|(_, name)| name.to_owned()));
    }
    Ok(registries)
}

/// Capture registration's stable registries, settings and stock capability type owners.
pub(super) fn install_registration_data(root: &Path) -> horizon_client::Result<()> {
    let packages = mod_api::__private::loaded_mods();
    let directory = Game::game_dir();
    #[cfg(unix)]
    let directory = {
        use std::os::unix::ffi::OsStrExt;
        mod_api::InstanceDirectory::Unix(directory.as_os_str().as_bytes().to_vec())
    };
    #[cfg(windows)]
    let directory = {
        use std::os::windows::ffi::OsStrExt;
        mod_api::InstanceDirectory::Windows(directory.as_os_str().encode_wide().collect())
    };
    (horizon_engine_slots::platform()?.install_registration_data)(
        mod_api::__private::RegistrationData::new(
            builtin_registry_names(root)?,
            horizon_world::native_load_context::capture_settings(
                &Game::mod_data_root(),
                packages.ids(),
            ),
            directory,
            crate::entry::runtime_environment::get().clone(),
        )
        .with_capability_coverage(coverage::builtin, coverage::block_entity)
        .with_entity_living(coverage::entity_type_is_living),
    );
    Ok(())
}

fn builtin_registries(root: &Path) -> horizon_client::Result<horizon_protocol::registry::Builtin> {
    let path = horizon_protocol::registry::Builtin::require(root)?;
    Ok(horizon_protocol::registry::Builtin::load(&path)?)
}

/// Freeze native component IDs before reading content or opening a connection.
/// With no mod registering any, nothing is installed, which every reader
/// treats as no custom components, and `registries.json` isn't read.
pub(super) fn register_components(root: &std::path::Path) -> horizon_client::Result<()> {
    let mut names = Vec::new();
    Game::native_component_types(&RegistrationContext::new(), &mut names);
    if names.is_empty() {
        return Ok(());
    }
    let builtin = builtin_registries(root)?;
    let types = builtin
        .get("minecraft:data_component_type")
        .ok_or("missing data component registry")?;
    let first = i32::try_from(types.names.len())?;
    horizon_client::mod_content::install_components(first, names)
        .map_err(|error| format!("invalid native component registration: {error}"))?;
    Ok(())
}

/// Finish every once-only content declaration on the registration thread.
pub(super) fn freeze_declarations() -> horizon_client::Result<()> {
    let declared = native_declared();
    if !declared.errors.is_empty() {
        return Err(declared.errors.join("\n").into());
    }
    Ok(())
}

include!("client_registrations.rs");
include!("content_overlay.rs");
include!("registries.rs");
include!("lifecycle.rs");

/// Mob types loaded from a scratch root whose `entity-types.json` has a
/// zombie, a skeleton, a drowned, a villager, a wandering trader, a wolf, a
/// cat and a parrot, and the rows a content root writes for a mod's types
/// (`mod_content`): `ruby:ghoul` (a zombie with 40 health), `ruby:archer` (a
/// skeleton with 30 health), `ruby:kelpie` (a drowned with 26 health),
/// `ruby:settler` (a villager as it is), `ruby:merchant` (a wandering trader),
/// the tameable `ruby:hound`, `ruby:tabby` and `ruby:macaw` (a wolf, a cat and
/// a parrot) and `ruby:bolt` (a thrown snowball, not a mob).
#[cfg(test)]
pub(super) fn living_mod_types()
-> std::collections::HashMap<String, std::sync::Arc<horizon_client::mobs::MobType>> {
    let zombie =
        r#""width":0.6,"height":1.95,"eye_height":1.74,"category":"monster","fire_immune":false"#;
    let skeleton =
        r#""width":0.6,"height":1.99,"eye_height":1.74,"category":"monster","fire_immune":false"#;
    let drowned =
        r#""width":0.6,"height":1.95,"eye_height":1.74,"category":"monster","fire_immune":false"#;
    let villager =
        r#""width":0.6,"height":1.95,"eye_height":1.62,"category":"misc","fire_immune":false"#;
    let trader =
        r#""width":0.6,"height":1.95,"eye_height":1.62,"category":"creature","fire_immune":false"#;
    let wolf =
        r#""width":0.6,"height":0.85,"eye_height":0.68,"category":"creature","fire_immune":false"#;
    let cat =
        r#""width":0.6,"height":0.7,"eye_height":0.35,"category":"creature","fire_immune":false"#;
    let parrot =
        r#""width":0.5,"height":0.9,"eye_height":0.54,"category":"creature","fire_immune":false"#;
    let table = format!(
        r#"{{"minecraft:zombie":{{{zombie},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.23000000417232513}}}},
        "minecraft:skeleton":{{{skeleton},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.25}}}},
        "minecraft:drowned":{{{drowned},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.23000000417232513}}}},
        "minecraft:villager":{{{villager},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.5}}}},
        "minecraft:wandering_trader":{{{trader},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.7}}}},
        "minecraft:wolf":{{{wolf},"attributes":{{"minecraft:max_health":8.0,"minecraft:movement_speed":0.30000001192092896}}}},
        "minecraft:cat":{{{cat},"attributes":{{"minecraft:max_health":10.0,"minecraft:movement_speed":0.30000001192092896}}}},
        "minecraft:parrot":{{{parrot},"attributes":{{"minecraft:max_health":6.0,"minecraft:movement_speed":0.20000000298023224}}}},
        "minecraft:snowball":{{"width":0.25,"height":0.25,"eye_height":0.0,"category":"misc","fire_immune":false}},
        "ruby:ghoul":{{{zombie},"attributes":{{"minecraft:max_health":40.0,"minecraft:movement_speed":0.23000000417232513}},"template":"minecraft:zombie"}},
        "ruby:archer":{{{skeleton},"attributes":{{"minecraft:max_health":30.0,"minecraft:movement_speed":0.25}},"template":"minecraft:skeleton"}},
        "ruby:kelpie":{{{drowned},"attributes":{{"minecraft:max_health":26.0,"minecraft:movement_speed":0.23000000417232513}},"template":"minecraft:drowned"}},
        "ruby:settler":{{{villager},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.5}},"template":"minecraft:villager"}},
        "ruby:merchant":{{{trader},"attributes":{{"minecraft:max_health":20.0,"minecraft:movement_speed":0.7}},"template":"minecraft:wandering_trader"}},
        "ruby:hound":{{{wolf},"attributes":{{"minecraft:max_health":8.0,"minecraft:movement_speed":0.30000001192092896}},"template":"minecraft:wolf"}},
        "ruby:tabby":{{{cat},"attributes":{{"minecraft:max_health":10.0,"minecraft:movement_speed":0.30000001192092896}},"template":"minecraft:cat"}},
        "ruby:macaw":{{{parrot},"attributes":{{"minecraft:max_health":6.0,"minecraft:movement_speed":0.20000000298023224}},"template":"minecraft:parrot"}},
        "ruby:bolt":{{"width":0.25,"height":0.25,"eye_height":0.0,"category":"misc","fire_immune":false,"template":"minecraft:snowball"}}}}"#
    );
    // A folder per call: tests run in parallel in one process, and each removes its own.
    static CALLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let call = CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "horizon-living-mod-types-{}-{call}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("entity-types.json"), table).unwrap();
    // No attribute catalog: the rows' values stay as written.
    let attributes = &horizon_world::attributes::entity::Catalog::from_json(&serde_json::json!({
        "data_version": horizon_world::DATA_VERSION,
        "attributes": [],
        "entities": {},
    }))
    .unwrap();
    let types = horizon_client::mobs::MobTypes::load_for_server(&root, attributes).unwrap();
    let _ = std::fs::remove_dir_all(&root);
    types
        .types
        .into_iter()
        .map(|(id, t)| (id, std::sync::Arc::new(t)))
        .collect()
}

#[cfg(test)]
mod concurrent_content_tests;
#[cfg(test)]
mod particle_registry_reload_tests;
#[cfg(test)]
mod server_side_tests;
#[cfg(test)]
mod tests;
