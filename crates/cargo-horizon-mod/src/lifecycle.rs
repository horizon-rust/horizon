//! Author-side advice from the policy at the exact, already verified SDK source commit.
//! This review metadata is not a signed SDK asset. Nothing here decides fit, loading or pinning.
use crate::{sdk_fetch::PinnedSdk, uses_table::place};
use horizon_mod_package::manifest::revision;
use mod_surface::uses::{Origin, Used, Uses};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::Path,
    time::Duration,
};

const MAX: u64 = 1 << 20; // tools/ci/api_lifecycle.py's limit
const UNKNOWN: &str = "SDK deprecation status unknown";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Catalog {
    schema: u32,
    groups: Vec<Group>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    name: String,
    owner: String,
    design: u64,
    level: String,
    #[serde(default, deserialize_with = "present_text")]
    guidance: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    deprecated_since: Option<String>,
    #[serde(default, deserialize_with = "present_text")]
    replacement: Option<String>,
    #[serde(default)]
    items: Vec<String>,
    #[serde(default)]
    calls: Vec<String>,
}

// Omission is allowed, but a present null is malformed metadata, not "not deprecated".
fn present_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

fn text(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && !s.chars().any(char::is_control)
}

fn date(s: &str) -> bool {
    s.len() == 10
        && s.parse::<toml::value::Datetime>().is_ok_and(|d| {
            d.date.is_some_and(|v| v.year > 0) && d.time.is_none() && d.to_string() == s
        })
}

impl Catalog {
    fn read(raw: &str) -> Option<Self> {
        if raw.len() as u64 > MAX {
            return None;
        }
        let c: Self = serde_json::from_str(raw).ok()?;
        let (mut names, mut items, mut calls) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        if c.schema != 1
            || !c.groups.iter().all(|g| {
                text(&g.name)
                    && names.insert(&g.name)
                    && text(&g.owner)
                    && g.design != 0
                    && matches!(
                        g.level.as_str(),
                        "experimental" | "preview" | "stable" | "protected"
                    )
                    && g.guidance.as_deref().is_none_or(text)
                    && (!g.items.is_empty() || !g.calls.is_empty())
                    && g.items.iter().all(|v| text(v) && items.insert(v))
                    && g.calls.iter().all(|v| text(v) && calls.insert(v))
                    && match (&g.deprecated_since, &g.replacement) {
                        (None, None) => true,
                        (Some(s), Some(r)) => g.level != "experimental" && date(s) && text(r),
                        _ => false,
                    }
            })
        {
            return None;
        }
        Some(c)
    }

    fn report(&self, uses: &Uses, wasm: bool, commit: &str) -> String {
        if self.groups.iter().all(|g| g.deprecated_since.is_none()) {
            return String::new();
        }
        let mut ids = BTreeMap::new();
        // The scanner keeps all possible owners of a member named in source; its
        // first location is not a resolved call site. Group candidates by leaf
        // even across files or lines, then keep only names with one call key.
        let mut by_name: BTreeMap<&str, Option<(String, &Used)>> = BTreeMap::new();
        for used in &uses.items {
            let id = used.entry.id.as_str();
            ids.insert(id, used);
            // Only direct source candidates. A generated Wasm vtable can contain
            // every import whether or not the mod calls it.
            if wasm
                && matches!(used.origin, Origin::Source { .. })
                && let Some((kind, path)) = id.split_once(':')
            {
                let call = match kind {
                    "hook" if !path.contains('.') => format!("Hooks::{path}"),
                    "method" | "handle" | "assoc" if path.contains("::") => path.to_owned(),
                    _ => continue,
                };
                let name = mod_surface::leaf(id);
                by_name
                    .entry(name)
                    .and_modify(|candidate| {
                        if let Some((key, prior)) = candidate {
                            if *key != call {
                                *candidate = None;
                            } else if evidence_order(used) < evidence_order(prior) {
                                *prior = used;
                            }
                        }
                    })
                    .or_insert(Some((call, used)));
            }
        }
        let calls: BTreeMap<_, _> = by_name.into_values().flatten().collect();
        let mut out = String::new();
        for group in &self.groups {
            let (Some(since), Some(replacement)) = (&group.deprecated_since, &group.replacement)
            else {
                continue;
            };
            let best = group
                .items
                .iter()
                .filter_map(|id| ids.get(id.as_str()))
                .chain(group.calls.iter().filter_map(|id| calls.get(id)))
                .copied()
                .min_by(|a, b| evidence_order(a).cmp(&evidence_order(b)));
            if let Some(used) = best {
                // Quote the untrusted display text (including user-provided filenames).
                out.push_str(&format!(
                    "warning: SDK {commit} deprecation advisory (unsigned catalog): {:?} at {:?}: {:?} deprecated since {since}; replacement: {replacement:?}\n",
                    used.entry.id, place(&used.origin), group.name
                ));
            }
        }
        out
    }
}

fn evidence_order(used: &Used) -> (u8, &str) {
    (
        match used.origin {
            Origin::Source { .. } => 0,
            Origin::Manifest => 1,
            Origin::Via(_) => 2,
        },
        &used.entry.id,
    )
}

/// Pin both the request and the cache envelope. A mirror or offline run never contacts GitHub.
fn catalog(
    cache: &Path,
    commit: &str,
    online: bool,
    fetch: impl FnOnce(&str) -> Option<String>,
) -> Option<Catalog> {
    if !revision(commit) {
        return None;
    }
    let path = cache.join(format!("{commit}.catalog"));
    // Do not follow a link or read a device/pipe from an advisory cache. Writes replace
    // a regular file atomically; never create files through a linked cache directory.
    let cache_ok = cache.parent().is_some_and(real_dir_or_missing) && real_dir_or_missing(cache);
    if cache_ok
        && let Some(saved) = cache_read(&path)
        && let Some((saved_commit, raw)) = saved.split_once('\n')
        && saved_commit == commit
        && let Some(c) = Catalog::read(raw)
    {
        return Some(c);
    }
    if !online {
        return None;
    }
    let url = format!(
        "{}{commit}/tools/ci/api-lifecycle.json",
        horizon_addresses::GITHUB_RAW_REPO_PREFIX
    );
    let raw = fetch(&url)?;
    let c = Catalog::read(&raw)?;
    // Just a cache: disk errors must not lose a valid report or fail the calling command.
    if cache_ok
        && fs::create_dir_all(cache).is_ok()
        && real_dir_or_missing(cache)
        && fs::symlink_metadata(&path).map_or_else(
            |e| e.kind() == std::io::ErrorKind::NotFound,
            |m| m.file_type().is_file(),
        )
        && let Ok(mut file) = tempfile::NamedTempFile::new_in(cache)
        && writeln!(file, "{commit}").is_ok()
        && file.write_all(raw.as_bytes()).is_ok()
    {
        let _ = file.persist(path);
    }
    Some(c)
}

fn real_dir_or_missing(path: &Path) -> bool {
    fs::symlink_metadata(path).map_or_else(
        |e| e.kind() == std::io::ErrorKind::NotFound,
        |m| m.file_type().is_dir(),
    )
}

fn cache_read(path: &Path) -> Option<String> {
    if !fs::symlink_metadata(path).ok()?.file_type().is_file() {
        return None;
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
    }
    let file = opts.open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.file_type().is_file() || metadata.len() > MAX + 41 {
        return None;
    }
    let mut saved = String::new();
    file.take(MAX + 42).read_to_string(&mut saved).ok()?;
    (saved.len() as u64 <= MAX + 41).then_some(saved)
}

fn fetch(url: &str) -> Option<String> {
    let proxy = horizon_port_pack::net::spec_for(url);
    let builder = ureq::AgentBuilder::new()
        .https_only(true)
        .redirects(0)
        .timeout(Duration::from_secs(3));
    let agent = horizon_port_pack::net::keep("sdk-lifecycle", proxy.as_deref(), |proxy| {
        horizon_port_pack::net::configure_builder(builder, proxy).build()
    });
    let response = agent.get(url).call().ok()?;
    if response.status() != 200 {
        return None;
    }
    let mut raw = String::new();
    response
        .into_reader()
        .take(MAX + 1)
        .read_to_string(&mut raw)
        .ok()?;
    (raw.len() as u64 <= MAX).then_some(raw)
}

/// A warm SDK never initiates a download without an author's explicit request.
fn advisory(commit: &str, allow_fetch: bool) -> Option<Catalog> {
    let cache = crate::jar::default_jar_store()
        .with_file_name("cargo-horizon-mod")
        .join("lifecycle");
    let mirror = std::env::var_os("HORIZON_SDK_BASE").is_some_and(|v| !v.is_empty());
    let offline = std::env::var("CARGO_NET_OFFLINE")
        .is_ok_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
    catalog(&cache, commit, allow_fetch && !mirror && !offline, fetch)
}

// Best-effort, only after a successful fresh official SDK preparation, never on a cache hit.
pub(crate) fn prime(commit: &str) -> Option<Catalog> {
    advisory(commit, true)
}

fn report_from(
    primed: Option<&Catalog>,
    uses: &Uses,
    wasm: bool,
    commit: &str,
    load: impl FnOnce() -> Option<Catalog>,
) -> String {
    if uses.items.is_empty() {
        return format!("{UNKNOWN} for {commit}: no usage records.\n");
    }
    // A successful fresh read remains useful even if persisting the cache failed.
    // Don't reread disk or retry the request when the current command has it.
    primed
        .map(|c| c.report(uses, wasm, commit))
        .or_else(|| load().map(|c| c.report(uses, wasm, commit)))
        .unwrap_or_else(|| format!("{UNKNOWN} for {commit}: no usable catalog for this build.\n"))
}

pub(crate) fn show(sdk: &PinnedSdk, uses: &Uses, wasm: bool, allow_fetch: bool) {
    eprint!(
        "{}",
        report_from(sdk.deprecations.as_ref(), uses, wasm, &sdk.build, || {
            advisory(&sdk.build, allow_fetch)
        })
    );
}

#[cfg(test)]
mod tests;
