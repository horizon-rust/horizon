use horizon_mod_package::content::Content;
use std::collections::BTreeMap;

pub(super) struct ModLangSource<'a>(pub(super) &'a Content);

impl crate::lang::ResourceSource for ModLangSource<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.file(path).ok()
    }
    fn namespaces(&self) -> Vec<String> {
        self.0.namespaces.clone()
    }
}

pub(super) fn for_mods(mods: &[&super::ContentMod]) -> BTreeMap<String, String> {
    let mod_sources: Vec<ModLangSource<'_>> =
        mods.iter().map(|m| ModLangSource(&m.content)).collect();
    let sources: Vec<&dyn crate::lang::ResourceSource> = mod_sources
        .iter()
        .map(|s| s as &dyn crate::lang::ResourceSource)
        .collect();
    english_names(&sources)
}

pub(super) fn english_names(
    sources: &[&dyn crate::lang::ResourceSource],
) -> BTreeMap<String, String> {
    crate::lang::Language::english(sources)
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_over_a_mods_english_wins_in_the_plans_names() {
        struct MapSource {
            ns: String,
            files: BTreeMap<String, Vec<u8>>,
        }
        impl crate::lang::ResourceSource for MapSource {
            fn read(&self, path: &str) -> Option<Vec<u8>> {
                self.files.get(path).cloned()
            }
            fn namespaces(&self) -> Vec<String> {
                vec![self.ns.clone()]
            }
        }
        let mod_source = MapSource {
            ns: "ruby".into(),
            files: BTreeMap::from([(
                "assets/ruby/lang/en_us.json".into(),
                b"// mod lang\n{\"item.ruby.gem\": \"Mod Gem %d\", \"item.ruby.tier\": 3}".to_vec(),
            )]),
        };
        let pack_source = MapSource {
            ns: "ruby".into(),
            files: BTreeMap::from([(
                "assets/ruby/lang/en_us.json".into(),
                b"# pack override\n{\"item.ruby.gem\": \"Pack Gem %d\"}".to_vec(),
            )]),
        };
        let names = english_names(&[&mod_source, &pack_source]);
        assert_eq!(
            names.get("item.ruby.gem").map(String::as_str),
            Some("Pack Gem %s")
        );
        assert_eq!(names.get("item.ruby.tier").map(String::as_str), Some("3"));
    }
}
