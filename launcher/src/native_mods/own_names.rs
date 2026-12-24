//! The names a mod's source has for something of its own. A rename must not touch those: a type,
//! a field or a variant under another name would still compile, and mean something else (a derived
//! or stringified name is a key the mod may have saved). Where it can't be told apart, the mod is
//! left as it was written.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use syn::visit::{self, Visit};

/// Words that declare the name after them.
const DECLARING: [&str; 9] = [
    "struct", "enum", "union", "trait", "type", "const", "static", "fn", "mod",
];

/// What one file declares.
#[derive(Default)]
struct Declared {
    /// Only this file (and modules inside it) can name these.
    private: HashSet<String>,
    /// Other files can name these too, or they are a part of a type.
    shared: HashSet<String>,
    has_modules: bool,
}

impl Declared {
    fn item(&mut self, visibility: &syn::Visibility, name: &syn::Ident) {
        if matches!(visibility, syn::Visibility::Inherited) {
            self.private.insert(name.to_string());
        } else {
            self.shared.insert(name.to_string());
        }
    }
    fn part(&mut self, name: &syn::Ident) {
        self.shared.insert(name.to_string());
    }
}

/// A module that is only built for the mod's tests.
fn for_tests(attributes: &[syn::Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && (attribute.parse_args::<syn::Ident>()).is_ok_and(|only| only == "test")
    })
}

impl<'a> Visit<'a> for Declared {
    fn visit_item_struct(&mut self, item: &'a syn::ItemStruct) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_struct(self, item);
    }
    fn visit_item_enum(&mut self, item: &'a syn::ItemEnum) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_enum(self, item);
    }
    fn visit_item_union(&mut self, item: &'a syn::ItemUnion) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_union(self, item);
    }
    fn visit_item_trait(&mut self, item: &'a syn::ItemTrait) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_trait(self, item);
    }
    fn visit_item_type(&mut self, item: &'a syn::ItemType) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_type(self, item);
    }
    fn visit_item_const(&mut self, item: &'a syn::ItemConst) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_const(self, item);
    }
    fn visit_item_static(&mut self, item: &'a syn::ItemStatic) {
        self.item(&item.vis, &item.ident);
        visit::visit_item_static(self, item);
    }
    fn visit_item_fn(&mut self, item: &'a syn::ItemFn) {
        self.item(&item.vis, &item.sig.ident);
        visit::visit_item_fn(self, item);
    }
    fn visit_item_mod(&mut self, item: &'a syn::ItemMod) {
        if for_tests(&item.attrs) {
            return;
        }
        self.has_modules = true;
        self.item(&item.vis, &item.ident);
        visit::visit_item_mod(self, item);
    }
    fn visit_item_macro(&mut self, item: &'a syn::ItemMacro) {
        if let Some(name) = &item.ident {
            self.part(name);
        }
        visit::visit_item_macro(self, item);
    }
    fn visit_use_rename(&mut self, renamed: &'a syn::UseRename) {
        self.part(&renamed.rename);
    }
    fn visit_variant(&mut self, variant: &'a syn::Variant) {
        self.part(&variant.ident);
        visit::visit_variant(self, variant);
    }
    fn visit_field(&mut self, field: &'a syn::Field) {
        if let Some(name) = &field.ident {
            self.part(name);
        }
        visit::visit_field(self, field);
    }
    fn visit_trait_item_fn(&mut self, item: &'a syn::TraitItemFn) {
        self.part(&item.sig.ident);
        visit::visit_trait_item_fn(self, item);
    }
    fn visit_item_impl(&mut self, block: &'a syn::ItemImpl) {
        // What a trait's `impl` declares are the trait's names; a plain `impl`'s are the mod's.
        if block.trait_.is_none() {
            for item in &block.items {
                match item {
                    syn::ImplItem::Fn(item) => self.part(&item.sig.ident),
                    syn::ImplItem::Const(item) => self.part(&item.ident),
                    _ => {}
                }
            }
        }
        visit::visit_item_impl(self, block);
    }
}

/// The tokens of each group that follows `name !`, for the `name`s given.
fn invocations<'a>(tokens: &'a [String], names: &HashSet<&str>) -> Vec<&'a [String]> {
    let mut out = Vec::new();
    for at in 0..tokens.len() {
        let called = names.contains(&*tokens[at]) && tokens.get(at + 1).is_some_and(|t| t == "!");
        if !called {
            continue;
        }
        let start = at + 2;
        let mut depth = 0usize;
        for end in start..tokens.len() {
            match &*tokens[end] {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                _ => {}
            }
            if depth == 0 {
                out.push(&tokens[start..=end]);
                break;
            }
        }
    }
    out
}

/// The mod's macros that turn what they are given into text or into declarations.
fn telling_macros(tokens: &[String]) -> HashSet<&str> {
    let mut out = HashSet::new();
    for at in 0..tokens.len().saturating_sub(2) {
        if tokens[at] != "macro_rules" || tokens[at + 1] != "!" {
            continue;
        }
        let name = &tokens[at + 2];
        let mut depth = 0usize;
        for token in &tokens[at + 3..] {
            match &**token {
                "(" | "[" | "{" => depth += 1,
                ")" | "]" | "}" => depth = depth.saturating_sub(1),
                word if word == "stringify" || DECLARING.contains(&word) => {
                    out.insert(&**name);
                }
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
    }
    out
}

/// Of `names`, those each file declares for itself alone (a rename there may only touch the ones
/// written as the SDK's path), or the first name that can't be told apart from the SDK's.
///
/// `files` are each file's path, text and tokens.
pub(super) fn in_files(
    files: &[(PathBuf, String, Vec<String>)],
    names: &HashSet<&str>,
) -> Result<HashMap<PathBuf, HashSet<String>>, String> {
    let macros: HashSet<&str> = (files.iter())
        .flat_map(|(_, _, tokens)| telling_macros(tokens))
        .chain(["stringify"])
        .collect();
    let mut local = HashMap::new();
    for (path, source, tokens) in files {
        for group in invocations(tokens, &macros) {
            if let Some(name) = group.iter().find(|token| names.contains(&***token)) {
                return Err(name.clone());
            }
        }
        // The syntax tree doesn't show what is declared inside a macro's arguments.
        let called: HashSet<&str> = (tokens.windows(2))
            .filter(|pair| pair[1] == "!")
            .map(|pair| pair[0].as_str())
            .collect();
        for group in invocations(tokens, &called) {
            let declared = (group.windows(2))
                .find(|pair| DECLARING.contains(&&*pair[0]) && names.contains(&*pair[1]));
            if let Some(pair) = declared {
                return Err(pair[1].clone());
            }
        }
        let Ok(file) = syn::parse_file(source) else {
            // Not Rust this launcher reads: nothing about it is certain.
            match tokens.iter().find(|token| names.contains(&***token)) {
                Some(name) => return Err(name.clone()),
                None => continue,
            }
        };
        let mut declared = Declared::default();
        declared.visit_file(&file);
        let own = |name: &&&str| declared.private.contains(**name);
        if let Some(name) = names.iter().find(|name| declared.shared.contains(**name)) {
            return Err((*name).to_owned());
        }
        let private: HashSet<String> = (names.iter().filter(own))
            .map(|name| (*name).to_owned())
            .collect();
        if private.is_empty() {
            continue;
        }
        if declared.has_modules {
            return Err(private.into_iter().next().unwrap_or_default());
        }
        local.insert(path.clone(), private);
    }
    Ok(local)
}
