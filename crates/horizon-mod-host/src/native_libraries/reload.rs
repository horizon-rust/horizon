//! The control command is the only writer after startup. A plan contains typed,
//! SDK-generated slot/value pairs, never code addresses supplied on the socket.
use super::*;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{
    Mutex,
    atomic::{AtomicPtr, Ordering},
};

type Cell = &'static AtomicPtr<()>;
type Replacement = (&'static str, &'static [&'static str], (Cell, *mut ()));
type Plan = unsafe fn() -> Vec<Replacement>;
type Helpers = BTreeMap<String, BTreeSet<String>>;

fn plan(library: &'static libloading::Library) -> Result<Vec<Replacement>, String> {
    // SAFETY: only the patch image from the checked build exports this Rust ABI.
    // open_checked pins the image for the lifetime of all calls and references.
    unsafe {
        let get = library
            .get::<Plan>(b"horizon_native_plan_v1\0")
            .map_err(|e| e.to_string())?;
        Ok(get())
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    startup: String,
    // Require an explicit null to clear the last mixin. A missing field
    // (an incomplete or incompatible request) must never mean "clear".
    #[serde(deserialize_with = "Option::deserialize")]
    patch: Option<Library>,
    #[serde(default)]
    helpers: Helpers,
}

struct Session {
    active: Vec<Cell>,
    names: HashSet<String>,
    mods: HashSet<String>,
    // Helpers introduced after startup that still exist in the project. Only
    // a successful swap advances this list for the next launcher invocation.
    helpers: Helpers,
}

impl Session {
    fn apply(&mut self, folder: &Path, startup: &str, line: &str) -> Result<Value, String> {
        if line == "info" {
            return Ok(json!({
                "ok": true, "folder": folder, "startup": startup, "helpers": self.helpers,
            }));
        }
        let request: Request = serde_json::from_str(line).map_err(|e| e.to_string())?;
        if request.startup != startup || request.helpers.keys().any(|id| !self.mods.contains(id)) {
            return Err("different native build, restart to apply".into());
        }
        let rows = if let Some(row) = request.patch {
            let identity = format!("{GAME_BUILD_ID} horizon_patch 0 {RUSTC_VERSION}");
            if row.id != "horizon_patch"
                || row.identity != identity
                || !row.file.starts_with("horizon-reload-")
                || !row.file.ends_with(std::env::consts::DLL_SUFFIX)
            {
                return Err("expected a fresh patch library for the running build".into());
            }
            verify(folder, std::slice::from_ref(&row)).map_err(|e| e.to_string())?;
            // A loader can return a previous image for a reused name, even after
            // identity validation refused it. Never try that name again.
            if !self.names.insert(row.file.to_ascii_lowercase()) {
                return Err("patch library name already used".into());
            }
            plan(open_checked(folder, &row).map_err(|e| e.to_string())?)?
        } else {
            Vec::new()
        };
        let targets = self.publish(&rows)?;
        mod_api::__private::replace_patched(&targets);
        self.helpers = request.helpers;
        Ok(json!({"ok": true, "patched": targets.len()}))
    }

    fn publish(&mut self, rows: &[Replacement]) -> Result<Vec<&'static str>, String> {
        let mut slots = HashSet::new();
        let mut targets = Vec::with_capacity(rows.len());
        let mut next = Vec::with_capacity(rows.len());
        for &(target, owners, (cell, pointer)) in rows {
            if owners.is_empty()
                || owners.iter().any(|owner| !self.mods.contains(*owner))
                || pointer.is_null()
                || !slots.insert(std::ptr::from_ref(cell))
                || (!cell.load(Ordering::Acquire).is_null()
                    && !self.active.iter().any(|old| std::ptr::eq(*old, cell)))
            {
                return Err(format!("invalid or conflicting replacement for {target}"));
            }
            next.push(cell);
            targets.push(target);
        }
        // No fallible step after this point. Calls in flight keep their old
        // image, and retained targets never pass through the vanilla body.
        for &(_, _, (cell, pointer)) in rows {
            cell.store(pointer, Ordering::Release);
        }
        for cell in &self.active {
            if !slots.contains(&std::ptr::from_ref(*cell)) {
                cell.store(std::ptr::null_mut(), Ordering::Release);
            }
        }
        self.active = next;
        Ok(targets)
    }
}

pub(super) fn register(
    folder: &Path,
    bytes: &[u8],
    record: &Record,
    loaded: &[(&Library, &'static libloading::Library)],
) {
    let folder = folder.to_owned();
    let startup = format!("{:x}", Sha256::digest(bytes));
    let session = (|| {
        if !record.mixin_reload {
            return Err(
                "this build does not support mixin reload (published loops require a restart)"
                    .to_owned(),
            );
        }
        let mut active = Vec::new();
        for (row, image) in loaded {
            if row.id == "horizon_patch" {
                active.extend(plan(image)?.into_iter().map(|(_, _, (cell, _))| cell));
            }
        }
        let mods = record.libraries.iter().map(|row| row.id.clone()).collect();
        Ok(Mutex::new(Session {
            active,
            names: HashSet::new(),
            mods,
            helpers: Helpers::new(),
        }))
    })();
    horizon_client::entry::register_mixin_reload(Box::new(move |request| {
        session
            .as_ref()
            .map_err(Clone::clone)?
            .lock()
            .map_err(|_| "reload unavailable")?
            .apply(&folder, &startup, request)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_cell() -> Cell {
        Box::leak(Box::new(AtomicPtr::new(std::ptr::null_mut())))
    }

    #[test]
    fn a_conflict_at_the_end_leaves_every_previous_target_running() {
        let mut session = Session {
            active: Vec::new(),
            names: HashSet::new(),
            mods: HashSet::from(["one".into(), "two".into()]),
            helpers: Helpers::new(),
        };
        let a = new_cell();
        let b = new_cell();
        let old = std::ptr::dangling_mut::<()>();
        let new = std::ptr::from_ref(a).cast_mut().cast();
        session
            .publish(&[("a", &["one"], (a, old)), ("b", &["one"], (b, old))])
            .unwrap();
        assert!(
            session
                .publish(&[("a", &["two"], (a, new)), ("alias", &["two"], (a, new))])
                .is_err()
        );
        assert!(
            session
                .apply(Path::new("."), "base", r#"{"startup":"base"}"#)
                .is_err()
        );
        assert!(
            session
                .apply(
                    Path::new("."),
                    "base",
                    r#"{"startup":"other","patch":null}"#
                )
                .is_err()
        );
        assert_eq!(a.load(Ordering::Acquire), old);
        assert_eq!(b.load(Ordering::Acquire), old);
        session.publish(&[("b", &["two"], (b, new))]).unwrap();
        assert!(a.load(Ordering::Acquire).is_null());
        assert_eq!(b.load(Ordering::Acquire), new);
        session.publish(&[]).unwrap();
        assert!(b.load(Ordering::Acquire).is_null());
    }
}
