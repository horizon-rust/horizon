//! A mod folder as `horizon-stage uses` scans it: its Rust sources and what its manifest names.
use mod_surface::scan::{Token, tokens};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// The largest Rust source file read, in bytes; a larger one is refused, never truncated.
pub const MAX_SOURCE_BYTES: u64 = 8 << 20;
/// The most Rust source read from one mod, in bytes.
pub const MAX_TOTAL_BYTES: u64 = 64 << 20;
/// The most Rust source files read from one mod.
pub const MAX_FILES: usize = 4096;

/// Declared game code read from `horizon-mod.toml` whose fingerprints are recorded in `uses.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeclaredGameCode {
    /// Mixin target paths from `[[native.mixin]]` (`game:fn:<path>`).
    pub functions: Vec<String>,
    /// Published loop names from `[[native.loop]]` (`game:loop:<name>`).
    pub loops: Vec<String>,
    /// Declared game internals from `[[internals]]`: `(kind, path)` (`game:internal:<kind>:<path>`).
    /// The manifest's optional pinned `hash` is not kept: the fingerprint written is the pinned
    /// build's own, from its build data.
    pub internals: Vec<(Option<String>, String)>,
}

impl DeclaredGameCode {
    pub fn is_empty(&self) -> bool {
        self.functions.is_empty() && self.loops.is_empty() && self.internals.is_empty()
    }
}

/// Manifest facts needed by the uses scan, supplied by the package crate's typed reader.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ManifestUses {
    /// The capability keys `horizon-mod.toml` lists.
    pub manifest_names: Vec<String>,
    /// Declared mixins, loops and internals from `horizon-mod.toml`.
    pub game_code: DeclaredGameCode,
    /// Rust files named by the manifest or Cargo as code roots built in production.
    pub production_roots: Vec<String>,
    /// Whether the package metadata did not yield a complete set of production roots.
    pub production_roots_unclear: bool,
}

/// What [`read_with_manifest`] found in a mod folder.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ModInput {
    /// Each `.rs` file's path, relative and `/`-separated, with its text, sorted by path.
    pub sources: Vec<(String, String)>,
    /// The capability keys `horizon-mod.toml` lists.
    pub manifest_names: Vec<String>,
    /// Declared mixins, loops and internals from `horizon-mod.toml`.
    pub game_code: DeclaredGameCode,
    /// Rust files named by the manifest or Cargo as code roots built in production.
    pub production_roots: Vec<String>,
}

/// Why a mod folder cannot be judged.
#[derive(Debug, PartialEq, Eq)]
pub enum ReadError {
    /// A file or folder could not be read.
    Io { path: PathBuf, error: String },
    /// A symbolic link in the folder: what it points to is not the mod's own.
    Symlink(PathBuf),
    /// A `#[path]` or `include!` in `file` brings in source from outside the folder, or from a
    /// place the scan cannot know.
    Escapes { file: String, target: String },
    /// A `#[path]` or `include!` in `file` brings in a file of the folder the scan does not read:
    /// not a `.rs` file, under the root `target/` or a hidden folder, or missing.
    NotScanned { file: String, target: String },
    /// The mod is made for exactly one build (a `[native.*]` table or internals): why.
    Exact(String),
    /// More source than is read: a file, or the whole mod.
    TooLarge { what: String, size: u64, most: u64 },
    /// `horizon-mod.toml` is not valid TOML.
    Manifest(String),
}

impl std::fmt::Display for ReadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Symlink(path) => write!(
                f,
                "{} is a symbolic link; the mod's source cannot be judged",
                path.display()
            ),
            Self::Escapes { file, target } => write!(
                f,
                "{file} brings in `{target}`, outside the mod's folder; the mod's source cannot be judged"
            ),
            Self::NotScanned { file, target } => write!(
                f,
                "{file} brings in `{target}`, which the scan does not read; the mod's source cannot be judged"
            ),
            Self::Exact(why) => write!(
                f,
                "this mod is tied to one build ({why}); fit checks do not apply"
            ),
            Self::TooLarge { what, size, most } => {
                write!(f, "{what} is {size} bytes; the most read is {most}")
            }
            Self::Manifest(error) => {
                if error.starts_with("horizon-mod.toml:") {
                    f.write_str(error)
                } else {
                    write!(f, "horizon-mod.toml: {error}")
                }
            }
        }
    }
}

impl std::error::Error for ReadError {}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> ReadError + '_ {
    move |error| ReadError::Io {
        path: path.to_path_buf(),
        error: error.to_string(),
    }
}

/// `target` joined to `base` (both relative to the mod's folder), `/`-separated, if it stays
/// inside the folder.
fn inside(base: &[String], target: &str) -> Option<String> {
    if target.starts_with('/') || target.starts_with('\\') || target.contains(':') {
        return None;
    }
    let mut parts: Vec<&str> = base.iter().map(String::as_str).collect();
    for component in target.split(['/', '\\']) {
        match component {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

/// The text of a string literal token as Rust reads it: `"…"` with its escapes, or a raw string
/// `r"…"` / `r#"…"#`. `None` for any other literal or an escape this does not know.
fn decode(literal: &str) -> Option<String> {
    if let Some(raw) = literal.strip_prefix('r') {
        let hashes = raw.len() - raw.trim_start_matches('#').len();
        let body = raw.get(hashes..raw.len().checked_sub(hashes)?)?;
        return body.strip_prefix('"')?.strip_suffix('"').map(str::to_owned);
    }
    let body = literal.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'x' => {
                let code =
                    u8::from_str_radix(&chars.by_ref().take(2).collect::<String>(), 16).ok()?;
                out.push(char::from(code).is_ascii().then_some(char::from(code))?);
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let digits: String = chars.by_ref().take_while(|c| *c != '}').collect();
                out.push(char::from_u32(
                    u32::from_str_radix(&digits.replace('_', ""), 16).ok()?,
                )?);
            }
            '\n' => {
                // A line continuation: the newline and the whitespace after it are skipped.
                let rest: String = chars.collect();
                out.push_str(&decode(&format!("\"{}\"", rest.trim_start()))?);
                return Some(out);
            }
            _ => return None,
        }
    }
    Some(out)
}

/// For each token, whether it sits inside an attribute's brackets, `#[…]` or `#![…]`, at any
/// depth. One pass.
fn in_attributes(list: &[Token<'_>]) -> Vec<bool> {
    let mut inside = Vec::with_capacity(list.len());
    // Each open bracket, and whether it is or lies inside an attribute's.
    let mut open: Vec<bool> = Vec::new();
    for (at, token) in list.iter().enumerate() {
        let outer = open.last().copied().unwrap_or(false);
        match token {
            Token::Punct(b'(' | b'[' | b'{') => {
                let attribute = *token == Token::Punct(b'[')
                    && at >= 1
                    && (list[at - 1] == Token::Punct(b'#')
                        || (at >= 2
                            && list[at - 1] == Token::Punct(b'!')
                            && list[at - 2] == Token::Punct(b'#')));
                inside.push(outer);
                open.push(outer || attribute);
            }
            Token::Punct(b')' | b']' | b'}') => {
                open.pop();
                inside.push(outer);
            }
            _ => inside.push(outer),
        }
    }
    inside
}

/// Every file `text` brings in with `#[path = "…"]` or `include!(…)` (any delimiter), each as a
/// path relative to the mod's folder, given the file's folder. `Err` names the first one that
/// leaves the folder or that the scan cannot read: a computed or undecodable path, an `include!`
/// renamed by a `use` (`use std::include as inc;`), or a
/// `#[path]` inside braces (an inline module, whose files nest by its name).
fn references(text: &str, folder: &[String]) -> Result<Vec<String>, String> {
    let list: Vec<Token<'_>> = tokens(text).map(|(t, _)| t).collect();
    let in_attribute = in_attributes(&list);
    let mut found = Vec::new();
    let mut depth = 0usize;
    let resolve = |at: usize, found: &mut Vec<String>| match list.get(at) {
        Some(Token::Literal(literal)) => match decode(literal) {
            Some(target) => match inside(folder, &target) {
                Some(path) => {
                    found.push(path);
                    Ok(())
                }
                None => Err(target),
            },
            None => Err(format!("{literal}, a path the scan cannot read")),
        },
        _ => Err("a path the scan cannot read".to_owned()),
    };
    for at in 0..list.len() {
        match list[at] {
            Token::Punct(b'{') => depth += 1,
            Token::Punct(b'}') => depth = depth.saturating_sub(1),
            // `path = "…"` anywhere inside an attribute, `cfg_attr(…, path = …)` included.
            Token::Ident("path")
                if list.get(at + 1) == Some(&Token::Punct(b'='))
                    && list.get(at + 2) != Some(&Token::Punct(b'='))
                    && in_attribute[at] =>
            {
                if depth > 0 {
                    return Err("a #[path] inside braces".to_owned());
                }
                resolve(at + 2, &mut found)?;
            }
            // `use std::include as inc;`: an `include!` the scan would not see by its name.
            Token::Ident("include") if list.get(at + 1) == Some(&Token::Ident("as")) => {
                return Err("`include!` under another name".to_owned());
            }
            Token::Ident("include") if list.get(at + 1) == Some(&Token::Punct(b'!')) => {
                let close = match list.get(at + 2) {
                    Some(Token::Punct(b'(')) => b')',
                    Some(Token::Punct(b'[')) => b']',
                    Some(Token::Punct(b'{')) => b'}',
                    _ => continue,
                };
                if list.get(at + 4) != Some(&Token::Punct(close)) {
                    return Err("a computed path".to_owned());
                }
                resolve(at + 3, &mut found)?;
            }
            _ => {}
        }
    }
    Ok(found)
}

/// Reads at most `most` bytes of `path`, refusing a larger file by its size.
fn read_bounded(path: &Path, shown: &str, most: u64) -> Result<String, ReadError> {
    use std::io::Read;
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(most + 1).read_to_end(&mut bytes))
        .map_err(io(path))?;
    if bytes.len() as u64 > most {
        return Err(ReadError::TooLarge {
            what: shown.to_owned(),
            size: bytes.len() as u64,
            most,
        });
    }
    String::from_utf8(bytes).map_err(|e| ReadError::Io {
        path: path.to_path_buf(),
        error: e.to_string(),
    })
}

/// Reads every `.rs` file in `dir` outside the mod's root `target/` and hidden folders, refusing
/// symlinks and any `#[path]` or `include!` that escapes the folder or points to an unscanned file.
pub fn read_sources(dir: &Path) -> Result<Vec<(String, String)>, ReadError> {
    let mut sources = Vec::new();
    let mut total = 0u64;
    let mut brought: Vec<(String, String)> = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(folder) = pending.pop() {
        for entry in std::fs::read_dir(&folder).map_err(io(&folder))? {
            let entry = entry.map_err(io(&folder))?;
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let kind = entry.file_type().map_err(io(&path))?;
            if kind.is_symlink() {
                return Err(ReadError::Symlink(path));
            }
            if kind.is_dir() {
                let build_output = folder == dir && name == "target";
                if !name.starts_with('.') && !build_output {
                    pending.push(path);
                }
            } else if kind.is_file() && name.ends_with(".rs") {
                let relative: Vec<String> = path
                    .strip_prefix(dir)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                let shown = relative.join("/");
                let text = read_bounded(&path, &shown, MAX_SOURCE_BYTES)?;
                total += text.len() as u64;
                if total > MAX_TOTAL_BYTES || sources.len() >= MAX_FILES {
                    return Err(ReadError::TooLarge {
                        what: format!("the mod's source ({} files)", sources.len() + 1),
                        size: total,
                        most: MAX_TOTAL_BYTES,
                    });
                }
                match references(&text, &relative[..relative.len() - 1]) {
                    Ok(paths) => brought.extend(paths.into_iter().map(|p| (shown.clone(), p))),
                    Err(target) => {
                        return Err(ReadError::Escapes {
                            file: shown,
                            target,
                        });
                    }
                }
                sources.push((shown, text));
            }
        }
    }
    sources.sort();
    for (file, target) in brought {
        if sources
            .binary_search_by(|(path, _)| path.as_str().cmp(&target))
            .is_err()
        {
            return Err(ReadError::NotScanned { file, target });
        }
    }
    Ok(sources)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Reach {
    Production,
    Test,
}

impl Reach {
    fn is_production(self) -> bool {
        matches!(self, Self::Production)
    }
}

fn module_base(path: &str) -> String {
    let path = Path::new(path);
    let parent = path.parent().and_then(Path::to_str).unwrap_or("");
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("");
    if matches!(stem, "lib" | "main" | "mod") {
        parent.to_owned()
    } else {
        format!("{parent}/{stem}")
            .trim_start_matches('/')
            .to_owned()
    }
}

/// Finds a conventional external module file. Ambiguous or missing modules are retained as an
/// uncertainty by the caller.
fn external_module_path(
    files: &BTreeMap<String, String>,
    base: &str,
    name: &str,
) -> Option<String> {
    let base = if base.is_empty() {
        name.to_owned()
    } else {
        format!("{base}/{name}")
    };
    let file = format!("{base}.rs");
    let directory = format!("{base}/mod.rs");
    match (files.contains_key(&file), files.contains_key(&directory)) {
        (true, false) => Some(file),
        (false, true) => Some(directory),
        _ => None,
    }
}

fn path_attribute(attrs: &[syn::Attribute]) -> Result<Option<String>, ()> {
    let mut path = None;
    for attr in attrs {
        if !attr.path().is_ident("path") {
            continue;
        }
        let syn::Meta::NameValue(value) = &attr.meta else {
            return Err(());
        };
        let syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(value),
            ..
        }) = &value.value
        else {
            return Err(());
        };
        if path.replace(value.value()).is_some() {
            return Err(());
        }
    }
    Ok(path)
}

fn is_cfg_test(attr: &syn::Attribute) -> bool {
    attr.path().is_ident("cfg")
        && matches!(&attr.meta, syn::Meta::List(list) if list.tokens.to_string() == "test")
}

fn cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(is_cfg_test)
}

/// A macro collector that keeps the source file's module context while finding `include!` calls.
struct Includes {
    paths: Vec<String>,
    invalid: bool,
}

impl<'ast> syn::visit::Visit<'ast> for Includes {
    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if mac
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "include")
        {
            match syn::parse2::<syn::LitStr>(mac.tokens.clone()) {
                Ok(path) => self.paths.push(path.value()),
                Err(_) => self.invalid = true,
            }
        }
        syn::visit::visit_macro(self, mac);
    }
}

fn include_paths(items: &[syn::Item], folder: &[String]) -> Result<Vec<String>, ()> {
    let mut includes = Includes {
        paths: Vec::new(),
        invalid: false,
    };
    for item in items {
        if !matches!(item, syn::Item::Mod(_)) {
            syn::visit::Visit::visit_item(&mut includes, item);
        }
    }
    if includes.invalid {
        return Err(());
    }
    includes
        .paths
        .into_iter()
        .map(|path| inside(folder, &path).ok_or(()))
        .collect()
}

fn path_folder(path: &str) -> Vec<String> {
    path.rsplit_once('/').map_or_else(Vec::new, |(folder, _)| {
        folder.split('/').map(str::to_owned).collect()
    })
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct SeenVisit {
    path: String,
    base: String,
    folder: Vec<String>,
    reach: Reach,
}

struct Walker<'a> {
    files: &'a BTreeMap<String, String>,
    seen: BTreeSet<SeenVisit>,
    production: BTreeSet<String>,
    test: BTreeSet<String>,
}

struct NonItemModules {
    block_depth: usize,
    invalid: bool,
}

fn token_stream_contains_mod(tokens: proc_macro2::TokenStream) -> bool {
    tokens.into_iter().any(|token| match token {
        proc_macro2::TokenTree::Ident(ident) => ident == "mod",
        proc_macro2::TokenTree::Group(group) => token_stream_contains_mod(group.stream()),
        _ => false,
    })
}

impl<'ast> syn::visit::Visit<'ast> for NonItemModules {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if self.block_depth > 0 {
            self.invalid = true;
        }
        syn::visit::visit_item_mod(self, module);
    }

    fn visit_block(&mut self, block: &'ast syn::Block) {
        self.block_depth += 1;
        syn::visit::visit_block(self, block);
        self.block_depth -= 1;
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if token_stream_contains_mod(mac.tokens.clone()) {
            self.invalid = true;
        }
        syn::visit::visit_macro(self, mac);
    }
}

fn only_item_level_modules(file: &syn::File) -> bool {
    let mut modules = NonItemModules {
        block_depth: 0,
        invalid: false,
    };
    syn::visit::Visit::visit_file(&mut modules, file);
    !modules.invalid
}

impl<'a> Walker<'a> {
    fn items(
        &mut self,
        items: &[syn::Item],
        base: &str,
        folder: &[String],
        reach: Reach,
        inside_inline_module: bool,
    ) -> Result<(), ()> {
        for target in include_paths(items, folder)? {
            if !self.files.contains_key(&target) {
                return Err(());
            }
            // `include!` is relative to the physical file containing it. The included file's
            // own includes are relative to that included file, while its `mod` declarations
            // remain in the containing module's resolution base.
            self.file(target.clone(), base, &path_folder(&target), reach)?;
        }
        for item in items {
            let syn::Item::Mod(module) = item else {
                continue;
            };
            // A `#[path]` in an inline module is relative to a module directory that the source
            // text does not establish safely. Retain every source when it appears.
            if inside_inline_module && path_attribute(&module.attrs)?.is_some() {
                return Err(());
            }
            // A different cfg may remove a module in the player build. Keep all sources when its
            // effect cannot be established from the syntax we understand.
            if module.attrs.iter().any(|attr| {
                (attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
                    && !is_cfg_test(attr)
            }) {
                return Err(());
            }
            let child_reach = if cfg_test(&module.attrs) {
                Reach::Test
            } else {
                reach
            };
            let name = module.ident.to_string();
            if let Some((_, nested)) = &module.content {
                let child_base = if base.is_empty() {
                    name.clone()
                } else {
                    format!("{base}/{name}")
                };
                // Inline module paths affect `#[path]`, but an include remains relative to the
                // physical file containing the inline module.
                self.items(nested, &child_base, folder, child_reach, true)?;
                continue;
            }
            let target = if let Some(path) = path_attribute(&module.attrs)? {
                inside(folder, &path).ok_or(())?
            } else {
                external_module_path(self.files, base, &name).ok_or(())?
            };
            if !self.files.contains_key(&target) {
                return Err(());
            }
            self.file(
                target.clone(),
                &module_base(&target),
                &path_folder(&target),
                child_reach,
            )?;
        }
        Ok(())
    }

    fn file(
        &mut self,
        path: String,
        base: &str,
        folder: &[String],
        reach: Reach,
    ) -> Result<(), ()> {
        let visit = SeenVisit {
            path: path.clone(),
            base: base.to_owned(),
            folder: folder.to_owned(),
            reach,
        };
        if !self.seen.insert(visit) {
            return Ok(());
        }
        if reach.is_production() {
            self.production.insert(path.clone());
        } else {
            self.test.insert(path.clone());
        }
        let text = self.files.get(&path).ok_or(())?;
        if !text.contains("mod") && !text.contains("include") {
            return Ok(());
        }
        let file = syn::parse_file(text).map_err(|_| ())?;
        if !only_item_level_modules(&file) {
            return Err(());
        }
        self.items(&file.items, base, folder, reach, false)
    }
}

/// Removes source files reachable only through a cfg(test) module. Cargo does not compile those
/// modules in a player build, so their API uses must not make a published mod look incompatible.
/// If the module graph cannot be followed with certainty, every source is retained.
fn without_cfg_test_modules(
    sources: Vec<(String, String)>,
    production_roots: &[String],
    production_roots_unclear: bool,
) -> Vec<(String, String)> {
    if production_roots_unclear {
        return sources;
    }
    let files: BTreeMap<_, _> = sources.iter().cloned().collect();
    let mut roots: Vec<_> = ["src/lib.rs", "src/main.rs"]
        .into_iter()
        .filter(|root| files.contains_key(*root))
        .map(str::to_owned)
        .collect();
    for root in production_roots {
        if !files.contains_key(root) {
            return sources;
        }
        if !roots.contains(root) {
            roots.push(root.clone());
        }
    }
    if roots.is_empty() {
        return sources;
    }
    let mut walker = Walker {
        files: &files,
        seen: BTreeSet::new(),
        production: BTreeSet::new(),
        test: BTreeSet::new(),
    };
    for root in roots {
        if walker
            .file(
                root.clone(),
                &module_base(&root),
                &path_folder(&root),
                Reach::Production,
            )
            .is_err()
        {
            return sources;
        }
    }
    sources
        .into_iter()
        .filter(|(path, _)| !walker.test.contains(path) || walker.production.contains(path))
        .collect()
}

/// Reads `dir`: every `.rs` file outside the mod's `target/` and hidden folders, and
/// `horizon-mod.toml` when there is one via `read_manifest`.
pub fn read_with_manifest(
    dir: &Path,
    read_manifest: impl FnOnce(&Path) -> Result<ManifestUses, ReadError>,
) -> Result<ModInput, ReadError> {
    let all_sources = read_sources(dir)?;
    let mut input = ModInput {
        sources: all_sources,
        ..ModInput::default()
    };
    let manifest = dir.join("horizon-mod.toml");
    if manifest.is_file() {
        let parsed = read_manifest(&manifest)?;
        input.sources = without_cfg_test_modules(
            input.sources,
            &parsed.production_roots,
            parsed.production_roots_unclear,
        );
        input.manifest_names = parsed.manifest_names;
        input.game_code = parsed.game_code;
        input.production_roots = parsed.production_roots;
    } else {
        input.sources = without_cfg_test_modules(input.sources, &[], false);
    }
    Ok(input)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(dir: &Path) -> Result<ModInput, ReadError> {
        read_with_manifest(dir, |_| Ok(ManifestUses::default()))
    }

    fn source_paths(input: &ModInput) -> Vec<&str> {
        input
            .sources
            .iter()
            .map(|(path, _)| path.as_str())
            .collect()
    }

    #[test]
    fn omits_a_module_reachable_only_from_cfg_test() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/lib.rs", "#[cfg(test)] mod tests;\n");
        write(
            dir.path(),
            "src/tests.rs",
            "fn test_only(value: mod_api::ScreenSlot) {}\n",
        );
        assert_eq!(source_paths(&read(dir.path()).unwrap()), ["src/lib.rs"]);
    }

    #[test]
    fn keeps_a_cfg_test_target_reached_by_a_normal_module() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "#[cfg(test)] mod shared;\nmod entry;\n",
        );
        write(dir.path(), "src/entry.rs", "mod shared;\n");
        write(
            dir.path(),
            "src/shared.rs",
            "fn shared(value: mod_api::ScreenSlot) {}\n",
        );
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            ["src/entry.rs", "src/lib.rs", "src/shared.rs"]
        );
    }

    #[test]
    fn keeps_a_cfg_test_target_reached_by_path_attribute() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "#[cfg(test)] mod shared;\nmod entry;\n",
        );
        write(
            dir.path(),
            "src/entry.rs",
            "#[path = \"shared.rs\"] mod renamed;\n",
        );
        write(
            dir.path(),
            "src/shared.rs",
            "fn shared(value: mod_api::ScreenSlot) {}\n",
        );
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            ["src/entry.rs", "src/lib.rs", "src/shared.rs"]
        );
    }

    #[test]
    fn keeps_a_cfg_test_target_reached_by_include() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "#[cfg(test)] mod shared;\nmod entry;\n",
        );
        write(dir.path(), "src/entry.rs", "include!(\"shared.rs\");\n");
        write(
            dir.path(),
            "src/shared.rs",
            "fn shared(value: mod_api::ScreenSlot) {}\n",
        );
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            ["src/entry.rs", "src/lib.rs", "src/shared.rs"]
        );
    }

    #[test]
    fn keeps_a_cfg_test_target_reached_inside_an_inline_module() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "#[cfg(test)] mod shared;\nmod entry;\n",
        );
        write(
            dir.path(),
            "src/entry.rs",
            "mod outer { include!(\"shared.rs\"); }\n",
        );
        write(dir.path(), "src/outer/shared.rs", "fn wrong() {}\n");
        write(
            dir.path(),
            "src/shared.rs",
            "include!(\"nested.rs\");\nfn shared(value: mod_api::ScreenSlot) {}\n",
        );
        write(dir.path(), "src/nested.rs", "fn nested() {}\n");
        write(
            dir.path(),
            "src/outer/shared.rs",
            "include!(\"nested.rs\");\n",
        );
        write(dir.path(), "src/outer/nested.rs", "fn wrong_nested() {}\n");
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            [
                "src/entry.rs",
                "src/lib.rs",
                "src/nested.rs",
                "src/outer/nested.rs",
                "src/outer/shared.rs",
                "src/shared.rs",
            ]
        );
    }

    #[test]
    fn keeps_every_source_when_an_include_path_is_computed() {
        let sources = vec![
            (
                "src/lib.rs".into(),
                "#[cfg(test)] mod shared; mod entry;\n".into(),
            ),
            (
                "src/entry.rs".into(),
                "include!(concat!(\"shared\", \".rs\"));\n".into(),
            ),
            (
                "src/shared.rs".into(),
                "fn shared(value: mod_api::ScreenSlot) {}\n".into(),
            ),
        ];
        assert_eq!(
            without_cfg_test_modules(sources.clone(), &[], false),
            sources
        );
    }

    #[test]
    fn keeps_every_source_when_a_path_attribute_is_inside_an_inline_module() {
        let sources = vec![
            (
                "src/lib.rs".into(),
                "#[cfg(test)] mod shared; mod outer { #[path = \"shared.rs\"] mod inner; }\n"
                    .into(),
            ),
            (
                "src/shared.rs".into(),
                "fn shared(value: mod_api::ScreenSlot) {}\n".into(),
            ),
        ];
        assert_eq!(
            without_cfg_test_modules(sources.clone(), &[], false),
            sources
        );
    }

    #[test]
    fn follows_the_same_included_file_again_with_a_new_resolution_base() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "include!(\"common.rs\");\n#[cfg(test)] mod outer { include!(\"common.rs\"); }\n#[cfg(test)] mod inner { include!(\"common.rs\"); }\n",
        );
        write(dir.path(), "src/common.rs", "#[cfg(test)] mod leaf;\n");
        write(dir.path(), "src/leaf.rs", "fn leaf() {}\n");
        write(
            dir.path(),
            "src/outer/leaf.rs",
            "fn leaf(value: mod_api::ScreenSlot) {}\n",
        );
        write(
            dir.path(),
            "src/inner/leaf.rs",
            "fn leaf(value: mod_api::ScreenSlot) {}\n",
        );
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            ["src/common.rs", "src/lib.rs"]
        );
    }

    #[test]
    fn keeps_every_source_when_mod_is_inside_a_block_or_macro_input() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "src/lib.rs",
            "#[cfg(test)] mod hidden; mod entry;\n",
        );
        write(
            dir.path(),
            "src/entry.rs",
            "fn function() { mod hidden_fn; }\nmacro_rules! make { () => { mod hidden_macro; } }\n",
        );
        write(
            dir.path(),
            "src/hidden.rs",
            "fn hidden(value: mod_api::ScreenSlot) {}\n",
        );
        write(dir.path(), "src/hidden_fn.rs", "fn hidden_fn() {}\n");
        write(dir.path(), "src/hidden_macro.rs", "fn hidden_macro() {}\n");
        assert_eq!(
            source_paths(&read(dir.path()).unwrap()),
            [
                "src/entry.rs",
                "src/hidden.rs",
                "src/hidden_fn.rs",
                "src/hidden_macro.rs",
                "src/lib.rs",
            ]
        );
    }

    #[test]
    fn reads_sources_outside_target_and_hidden_folders_and_passes_manifest_to_reader() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/lib.rs", "a");
        write(root, "src/deep/b.rs", "b");
        write(root, "build.rs", "c");
        write(root, "target/debug/build/x.rs", "no");
        write(root, "src/target/aim.rs", "d");
        write(root, ".horizon/sdk/api/lib.rs", "no");
        write(root, "src/notes.txt", "no");
        write(root, "horizon-mod.toml", "manifest text");
        let input = read_with_manifest(root, |path| {
            assert_eq!(path, root.join("horizon-mod.toml"));
            Ok(ManifestUses {
                manifest_names: vec!["registries".into()],
                game_code: DeclaredGameCode::default(),
                ..ManifestUses::default()
            })
        })
        .unwrap();
        let sources: Vec<(&str, &str)> = input
            .sources
            .iter()
            .map(|(p, t)| (p.as_str(), t.as_str()))
            .collect();
        assert_eq!(
            sources,
            [
                ("build.rs", "c"),
                ("src/deep/b.rs", "b"),
                ("src/lib.rs", "a"),
                ("src/target/aim.rs", "d")
            ]
        );
        assert_eq!(input.manifest_names, ["registries"]);
    }

    #[test]
    fn each_source_is_read_with_a_cap() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "src/lib.rs",
            &"/".repeat(MAX_SOURCE_BYTES as usize + 1),
        );
        assert!(matches!(
            read(root).unwrap_err(),
            ReadError::TooLarge { what, most: MAX_SOURCE_BYTES, .. } if what == "src/lib.rs"
        ));
    }

    #[test]
    fn source_from_outside_the_folder_cannot_be_judged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        // Inside the folder and scanned: fine, with any delimiter and a decoded or raw literal.
        write(root, "src/gen/x.rs", "");
        write(root, "src/y.rs", "");
        write(
            root,
            "src/lib.rs",
            "#[path = \"gen/x.rs\"] mod x;\ninclude!(\"../src/y.rs\");\ninclude! { r#\"y.rs\"# }\ninclude![\"\\x79.rs\"];\ninclude!(\"\\u{79}.rs\");\n// #[path = \"/etc\"]",
        );
        assert!(read(root).is_ok());
        let escapes = |text: &str| {
            write(root, "src/lib.rs", text);
            read(root).unwrap_err()
        };
        // Escapes decoded before the check, with every delimiter.
        for text in [
            "include!(\"./\\x2e\\x2e/\\x2e\\x2e/shared.rs\");",
            "include!(\"\\u{2e}\\u{2e}/../shared.rs\");",
            "include! { \"../../shared.rs\" }",
            "include![\"../../shared.rs\"];",
            "#[path = r\"../../shared.rs\"] mod x;",
        ] {
            assert!(matches!(escapes(text), ReadError::Escapes { .. }), "{text}");
        }
        // An escape the scan cannot decode cannot be judged.
        assert!(matches!(
            escapes("include!(\"\\q.rs\");"),
            ReadError::Escapes { .. }
        ));
        // A file of the folder the scan does not read cannot be judged.
        write(root, "src/part.inc", "");
        write(root, "target/gen.rs", "");
        write(root, ".hidden/gen.rs", "");
        for (text, target) in [
            ("include!(\"part.inc\");", "src/part.inc"),
            ("include!(\"../target/gen.rs\");", "target/gen.rs"),
            ("#[path = \"../.hidden/gen.rs\"] mod gen;", ".hidden/gen.rs"),
            ("include!(\"missing.rs\");", "src/missing.rs"),
        ] {
            assert_eq!(
                escapes(text),
                ReadError::NotScanned {
                    file: "src/lib.rs".into(),
                    target: target.into()
                }
            );
        }
        // `include!` under another name is not seen by its name: not judged.
        for text in [
            "use std::include as inc;\ninc!(\"y.rs\");",
            "use core::{include as inc};\ninc!(\"../../shared/gen.rs\");",
        ] {
            assert!(matches!(escapes(text), ReadError::Escapes { .. }), "{text}");
        }
        // Many `path = …` statements outside attributes are read in one pass.
        let many = format!("fn f() {{ {} }}", "path = x; ".repeat(400_000));
        let started = std::time::Instant::now();
        write(root, "src/lib.rs", &many);
        assert!(read(root).is_ok());
        assert!(started.elapsed() < std::time::Duration::from_millis(1500));
        // A `#[path]` inside an inline module nests by its name: not judged.
        assert!(matches!(
            escapes("mod outer { #[path = \"y.rs\"] mod inner; }"),
            ReadError::Escapes { .. }
        ));
        assert_eq!(
            escapes("#[path = \"../../other/x.rs\"] mod x;"),
            ReadError::Escapes {
                file: "src/lib.rs".into(),
                target: "../../other/x.rs".into()
            }
        );
        assert!(matches!(
            escapes("#[path = \"/abs/x.rs\"] mod x;"),
            ReadError::Escapes { .. }
        ));
        assert!(matches!(
            escapes("#[path = \"C:\\\\x.rs\"] mod x;"),
            ReadError::Escapes { .. }
        ));
        assert_eq!(
            escapes("#[cfg_attr(all(), path = \"../../elsewhere/x.rs\")] mod x;"),
            ReadError::Escapes {
                file: "src/lib.rs".into(),
                target: "../../elsewhere/x.rs".into()
            }
        );
        assert_eq!(
            escapes("include!(concat!(env!(\"OUT_DIR\"), \"/gen.rs\"));"),
            ReadError::Escapes {
                file: "src/lib.rs".into(),
                target: "a computed path".into()
            }
        );
    }

    #[test]
    fn a_deep_folder_tree_is_read_without_recursion() {
        let dir = tempfile::tempdir().unwrap();
        let deep = "m/".repeat(200);
        write(dir.path(), &format!("src/{deep}x.rs"), "x");
        let input = read(dir.path()).unwrap();
        assert_eq!(input.sources, [(format!("src/{deep}x.rs"), "x".to_owned())]);
    }

    #[cfg(unix)]
    #[test]
    fn a_symbolic_link_cannot_be_judged() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/lib.rs", "a");
        std::os::unix::fs::symlink(root.join("src"), root.join("linked")).unwrap();
        assert_eq!(
            read(root).unwrap_err(),
            ReadError::Symlink(root.join("linked"))
        );
    }
}
