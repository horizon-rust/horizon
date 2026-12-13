use super::*;

#[test]
fn selected_language_and_english_fallback_read_resolved_resources() {
    use horizon_assets::resource_source::{Resource, ResourceSource};
    let source = ResourceSource::indexed(std::collections::BTreeMap::from([
        (
            "assets/reader/lang/en_us.json".into(),
            Resource::bytes(
                br#"{"reader.hello":"Hello","reader.only":"English fallback"}"#.to_vec(),
            ),
        ),
        (
            "assets/reader/lang/fr_fr.json".into(),
            Resource::bytes(br#"{"reader.hello":"Bonjour"}"#.to_vec()),
        ),
        (
            "assets/mod_fixture/lang/fr_fr.json".into(),
            Resource::bytes(br#"{"mod_fixture.menu":"Mod layer"}"#.to_vec()),
        ),
    ]));
    let language = Language::load(&[&source], "fr_fr");
    assert_eq!(language.map["reader.hello"], "Bonjour");
    assert_eq!(language.map["reader.only"], "English fallback");
    assert_eq!(language.map["mod_fixture.menu"], "Mod layer");
}
