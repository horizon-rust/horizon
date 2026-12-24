//! The SDK's list of names that a mod made for one earlier build has to use here
//! (`mod-renames.toml`). An SDK can hold only one form of a type: a mod whose source has another
//! published form gets that form's name in this SDK, in the launcher's own copy, before it
//! compiles. The installed package, its checksum and the player's consent stay as they are.
//!
//! Only whole Rust tokens change, on their own line, so an error names the author's own line. A
//! mod made for a build the list doesn't name is not touched.
use super::api::Project;
use super::Bundle;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// The list's file, in the `api` slice.
pub(super) const FILE: &str = "mod-renames.toml";
/// The form of the list this launcher reads. A later one is left alone: the mods then build as
/// they would without a list.
const FORMAT: i64 = 1;

/// A row of tokens and the row that takes its place, token for token.
struct Rename {
    from: Vec<String>,
    to: Vec<String>,
}

/// The renames for mods made for `pin`.
fn read(api: &Path, pin: &str) -> Result<Vec<Rename>, String> {
    let text = match fs::read_to_string(api.join(FILE)) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{FILE}: {error}")),
    };
    let list: toml::Table = text.parse().map_err(|e| format!("{FILE}: {e}"))?;
    if list.get("format").and_then(toml::Value::as_integer) != Some(FORMAT) {
        return Ok(Vec::new());
    }
    let rows = |table: &toml::Table, key: &str| {
        let rows = table.get(key).and_then(toml::Value::as_array);
        rows.cloned().unwrap_or_default()
    };
    let mut renames = Vec::new();
    for made_for in rows(&list, "made_for") {
        let made_for = made_for.as_table().cloned().unwrap_or_default();
        if made_for.get("horizon").and_then(toml::Value::as_str) != Some(pin) {
            continue;
        }
        for row in rows(&made_for, "rename") {
            let tokens = |key: &str| -> Vec<String> {
                let text = row.get(key).and_then(toml::Value::as_str);
                text.unwrap_or_default()
                    .split_whitespace()
                    .map(str::to_owned)
                    .collect()
            };
            let (from, to) = (tokens("from"), tokens("to"));
            if from.is_empty() || from.len() != to.len() {
                return Err(format!(
                    "{FILE}: a rename needs as many tokens as it replaces"
                ));
            }
            renames.push(Rename { from, to });
        }
    }
    Ok(renames)
}

/// One token of a file and where it is. A group's two ends are tokens of their own.
type Token = (String, std::ops::Range<usize>);

fn tokens(stream: proc_macro2::TokenStream, out: &mut Vec<Token>) {
    for tree in stream {
        if let proc_macro2::TokenTree::Group(group) = tree {
            let (open, close) = match group.delimiter() {
                proc_macro2::Delimiter::Parenthesis => ("(", ")"),
                proc_macro2::Delimiter::Brace => ("{", "}"),
                proc_macro2::Delimiter::Bracket => ("[", "]"),
                proc_macro2::Delimiter::None => ("", ""),
            };
            out.push((open.to_owned(), group.span_open().byte_range()));
            tokens(group.stream(), out);
            out.push((close.to_owned(), group.span_close().byte_range()));
        } else {
            out.push((tree.to_string(), tree.span().byte_range()));
        }
    }
}

/// `source`'s tokens, or none when it isn't Rust this launcher can read: rustc then says so.
fn lex(source: &str) -> Vec<Token> {
    let mut out = Vec::new();
    if let Ok(stream) = source.parse() {
        tokens(stream, &mut out);
    }
    out
}

/// `source` with every row of `renames` applied, or none when nothing in it has a new name.
fn rename(source: &str, renames: &[Rename]) -> Option<String> {
    let tokens = lex(source);
    let mut changes: Vec<(&std::ops::Range<usize>, &str)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let here = renames.iter().find(|rename| {
            let there = tokens[at..].iter().map(|(text, _)| text);
            there.take(rename.from.len()).eq(rename.from.iter())
        });
        for (n, to) in here.iter().flat_map(|rename| rename.to.iter().enumerate()) {
            let (text, range) = &tokens[at + n];
            if text != to {
                changes.push((range, to));
            }
        }
        at += here.map_or(1, |rename| rename.from.len());
    }
    if changes.is_empty() {
        return None;
    }
    let mut renamed = source.to_owned();
    for (range, to) in changes.into_iter().rev() {
        renamed.replace_range(range.clone(), to);
    }
    Some(renamed)
}

/// The Rust files under `dir` and their text.
fn rust_files(dir: &Path, out: &mut Vec<(PathBuf, String)>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (path, kind) = (entry.path(), entry.file_type().map_err(|e| e.to_string())?);
        if kind.is_dir() {
            rust_files(&path, out)?;
        } else if kind.is_file() && path.extension().is_some_and(|end| end == "rs") {
            // A file that isn't text is no module; rustc names it when it is one.
            if let Ok(text) = fs::read_to_string(&path) {
                out.push((path, text));
            }
        }
    }
    Ok(())
}

/// `bundle`'s files that need a new name in the SDK whose `api` slice is given, renamed.
///
/// None of them when the mod already uses one of the new names for something of its own: a
/// renamed call could then reach that.
fn renamed(bundle: &Bundle, api: &Path) -> Result<Vec<(PathBuf, String)>, String> {
    let renames = read(api, &bundle.native().horizon)?;
    if renames.is_empty() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    rust_files(&bundle.dir, &mut files)?;
    let new: HashSet<&str> = renames
        .iter()
        .flat_map(|rename| rename.to.iter().filter(|to| !rename.from.contains(to)))
        .map(String::as_str)
        .collect();
    let taken = files
        .iter()
        .any(|(_, source)| lex(source).iter().any(|(text, _)| new.contains(&**text)));
    if taken {
        return Ok(Vec::new());
    }
    Ok(files
        .into_iter()
        .filter_map(|(path, source)| Some((path, rename(&source, &renames)?)))
        .collect())
}

/// What `projects` compile from: each mod's bundle, or a copy of it under `to` when the SDK's list
/// renames something in it; and the ids of those.
pub(super) fn sources(
    projects: &[Project<'_>],
    api: &Path,
    to: &Path,
) -> Result<(Vec<Bundle>, Vec<String>), String> {
    let mut ids = Vec::new();
    let mut bundles = Vec::new();
    for project in projects {
        let mut bundle = project.bundle.clone();
        let files = renamed(&bundle, api)?;
        if !files.is_empty() {
            let id = &bundle.manifest.id;
            let dir = to.join(id);
            super::copy_bundle(&bundle, &dir)?;
            for (path, source) in files {
                let inside = path.strip_prefix(&bundle.dir).map_err(|e| e.to_string())?;
                let path = dir.join(inside);
                fs::write(&path, source).map_err(|e| format!("{}: {e}", path.display()))?;
            }
            ids.push(id.clone());
            bundle.dir = dir;
        }
        bundles.push(bundle);
    }
    Ok((bundles, ids))
}

#[cfg(test)]
#[path = "renames_tests.rs"]
mod tests;
