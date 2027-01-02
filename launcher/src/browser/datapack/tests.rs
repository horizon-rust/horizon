use super::*;

fn support(meta: &str, files: &[&str]) -> Support {
    let listing = serde_json::json!({
        "meta": serde_json::from_str::<serde_json::Value>(meta).ok(),
        "files": files,
    });
    support_of(&serde_json::from_value(listing).unwrap())
}

const NOW: &str = r#"{"pack":{"min_format":129,"max_format":129,"description":"T"}}"#;

#[test]
fn a_pack_loads_when_the_game_reads_all_of_it() {
    let structures = [
        "pack.png",
        "data/a/structure/tower.nbt",
        "data/a/worldgen/structure/tower.json",
        "data/a/worldgen/structure_icons.json",
        "data/a/tags/worldgen/structure/towers.json",
        "data/a/enchantment/reach.json",
    ];
    assert_eq!(support(NOW, &structures), Support::Loads);
    assert_eq!(
        support(
            NOW,
            &["data/a/recipe/r.json", "data/a/tags/worldgen/noise/n.json"]
        ),
        Support::Partial("Not read yet: 1 noise tag.".into())
    );
    // VeinMiner 1.3.6: listed for 26.4.1, made for an older format.
    let old = support(
        r#"{"pack":{"pack_format":121,"min_format":[121,0],"max_format":121,"description":"T"}}"#,
        &["data/a/function/x.mcfunction"],
    );
    assert!(
        old.reason().unwrap().starts_with("Made for an older"),
        "{old:?}"
    );
    assert!(old.installable());
    assert!(!support(NOW, &["data/a/tags/worldgen/noise/n.json"]).installable());
    assert!(!support("not json", &["data/a/recipe/r.json"]).installable());
    // The game drops a pack whose description is no text component.
    let bad = NOW.replace(r#""T""#, "[]");
    assert!(!support(&bad, &["data/a/recipe/r.json"]).installable());
}

/// A source with one data pack, whose zip can be taken away.
struct One {
    version: Version,
    zip: std::sync::Mutex<Option<Vec<u8>>>,
}

impl Source for One {
    fn id(&self) -> super::super::SourceId {
        super::super::SourceId::Modrinth
    }
    fn search(&self, _: &super::super::Query) -> Result<Vec<Project>, String> {
        Ok(Vec::new())
    }
    fn project(&self, _: &str) -> Result<Project, String> {
        Err("unused".into())
    }
    fn versions(&self, _: &Project) -> Result<Vec<Version>, String> {
        Ok(vec![self.version.clone()])
    }
    fn fetch(&self, file: &FileRef, to: &Path, _: &dyn Fn(f32)) -> Result<PathBuf, String> {
        let bytes = self.zip.lock().unwrap().clone().ok_or("offline")?;
        let path = to.join(&file.name);
        fs::write(&path, bytes).unwrap();
        Ok(path)
    }
}

#[test]
fn a_pack_is_downloaded_once() {
    let home = tempfile::tempdir().unwrap();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [("pack.mcmeta", NOW), ("data/a/recipe/r.json", "{}")] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    let file = FileRef {
        url: String::new(),
        name: "a.zip".into(),
        size: 0,
        sha512: Some("ab".repeat(64)),
        sha256: None,
        sha1: None,
        primary: true,
    };
    let source = One {
        version: Version {
            id: "1".into(),
            number: "1".into(),
            published: String::new(),
            game_versions: vec![GAME.into()],
            loaders: vec!["datapack".into()],
            files: vec![file],
            required: Vec::new(),
            optional: Vec::new(),
            dependencies: Vec::new(),
            pinned: Vec::new(),
            blocked: None,
        },
        zip: std::sync::Mutex::new(Some(zip.finish().unwrap().into_inner())),
    };
    let project = Project {
        source: super::super::SourceId::Modrinth,
        id: "a".into(),
        slug: "a".into(),
        title: "A".into(),
        summary: String::new(),
        author: String::new(),
        downloads: 0,
        page: String::new(),
        icon: None,
        license: String::new(),
        kind: Kind::DataPack,
        game_versions: vec![GAME.into()],
        loaders: vec!["datapack".into()],
        built_for: None,
        blocked: None,
    };
    let check = || check_project(home.path(), &source, &project, false);
    assert_eq!(check(), Ok(Support::Loads));
    *source.zip.lock().unwrap() = None;
    assert_eq!(check(), Ok(Support::Loads), "the kept listing answers");
    let left = fs::read_dir(home.path().join(LISTINGS)).unwrap().count();
    assert_eq!(left, 1, "only the listing is kept");
}
