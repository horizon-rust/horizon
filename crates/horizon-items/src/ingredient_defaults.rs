//! Tag-only item table construction.
use super::*;
impl Items {
    /// Only the block and item tags (and the enchantment registry, which the
    /// station rules and loot functions are built from), for tools that need
    /// tag membership.
    pub fn tags_only(root: &Path, overlay: &PackOverlay, defaults: &ItemDefaults) -> Result<Self> {
        let enchantments = Arc::new(crate::enchant::Enchantments::load_with(
            root, overlay, defaults,
        )?);
        let entity_type_tags = load_tags(root, "entity_type", overlay)?;
        let mut items = Self {
            items: Default::default(),
            block_items: Default::default(),
            component_registry: component_registry(root, &enchantments, &entity_type_tags)?,
            component_defaults: component_defaults(defaults)?,
            mob_visibility: HashMap::new(),
            order: Vec::new(),
            registry_order: Vec::new(),
            block_tags: load_tags(root, "block", overlay)?,
            item_tags: load_tags(root, "item", overlay)?,
            fluid_tags: load_tags(root, "fluid", overlay)?,
            item_tag_order: load_tag_lists(root, "item", overlay)?,
            block_tag_order: load_tag_lists(root, "block", overlay)?,
            fluid_tag_order: load_tag_lists(root, "fluid", overlay)?,
            biome_tag_order: load_tag_lists(root, "worldgen/biome", overlay)?,
            structure_tag_order: load_tag_lists(root, "worldgen/structure", overlay)?,
            entity_type_tags: Arc::new(entity_type_tags),
            loot: Default::default(),
            predicates: Default::default(),
            songs: HashMap::new(),
            instruments: HashMap::new(),
            enchantments,
        };
        load_component_damage_registry(root, overlay, &mut items)?;
        Ok(items)
    }

    /// Bind ingredient codecs to the world's frozen damage registry and reloaded tags.
    /// Do this before preparing recipes, alongside binding item damage predicates.
    pub fn bind_component_damage_catalog(
        &mut self,
        catalog: &horizon_world::damage_source::Catalog,
    ) {
        let mut ids: Vec<_> = catalog
            .entries()
            .map(|(_, entry)| entry.name.clone())
            .collect();
        ids.sort();
        let registry = Arc::make_mut(&mut self.component_registry);
        registry.by_registry.insert(
            "minecraft:damage_type".into(),
            horizon_client_core::registries::RegistryIds {
                ids,
                tags: catalog.tags().map(str::to_owned).collect(),
            },
        );
    }
}

/// Standalone catalogs have no world-owned snapshot; load their complete pack registry.
pub(super) fn load_component_damage_registry(
    root: &Path,
    overlay: &PackOverlay,
    items: &mut Items,
) -> Result<()> {
    if root.join("damage-catalog.json").exists() {
        let catalog = horizon_world::damage_source::Catalog::load(root, overlay)?;
        items.bind_component_damage_catalog(&catalog);
    }
    Ok(())
}

/// Preserve the exact loaded prototype, including native default-component changes.
///
/// A function of the snapshot alone, and about a hundred megabytes with a full pack: the
/// tables of the startup and of a world opened over it, both alive at once, hold one.
pub(super) fn component_defaults(
    defaults: &ItemDefaults,
) -> Result<Arc<HashMap<String, horizon_core::nbt::Compound>>> {
    type Table = HashMap<String, horizon_core::nbt::Compound>;
    static LAST: std::sync::Mutex<Option<(u64, std::sync::Weak<Table>)>> =
        std::sync::Mutex::new(None);
    let generation = defaults.generation();
    let held = || {
        let last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        last.as_ref()
            .filter(|(held, _)| *held == generation)
            .and_then(|(_, table)| table.upgrade())
    };
    if let Some(table) = held() {
        return Ok(table);
    }
    let table: Arc<Table> = defaults
        .entries()
        .iter()
        .map(|(id, value)| {
            let object = value
                .as_object()
                .ok_or_else(|| format!("{id}: component prototype is not an object"))?;
            Ok((
                id.clone(),
                horizon_core::json_nbt::json_to_compound(object)?,
            ))
        })
        .collect::<Result<_>>()
        .map(Arc::new)?;
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, Arc::downgrade(&table)));
    Ok(table)
}

/// Catalogs also need Block.getItem for block-tag ingredients, without full block facts.
///
/// Reading the default states' items parses `gameplay-facts.json` (56 MB on a modded registry,
/// over a million states), seconds on a handheld. A start builds several catalogs (the server's
/// data beside the world's preparation, the world's own, the recipes' network copy) over the same
/// files, so the table is kept for the files it was read from (path, size and modification
/// time) and a caller that arrives while another reads them waits for it.
pub(super) fn block_items(root: &Path) -> Result<Arc<HashMap<String, String>>> {
    type Stamp = (u64, Option<std::time::SystemTime>);
    type Held = (std::path::PathBuf, [Stamp; 2], Arc<HashMap<String, String>>);
    static HELD: std::sync::Mutex<Option<Held>> = std::sync::Mutex::new(None);
    let stamp = |name: &str| -> Option<Stamp> {
        let meta = fs::metadata(root.join(name)).ok()?;
        Some((meta.len(), meta.modified().ok()))
    };
    let stamps = stamp("facts.json").zip(stamp("gameplay-facts.json")).map(|(a, b)| [a, b]);
    let Some(stamps) = stamps.filter(|stamps| stamps.iter().all(|(_, modified)| modified.is_some()))
    else {
        return block_items_read(root).map(Arc::new);
    };
    // Held while reading: the second of two concurrent callers takes the first's table.
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((path, kept, table)) = held.as_ref()
        && path == root
        && *kept == stamps
    {
        return Ok(table.clone());
    }
    let table = Arc::new(block_items_read(root)?);
    *held = Some((root.to_owned(), stamps, table.clone()));
    Ok(table)
}

fn block_items_read(root: &Path) -> Result<HashMap<String, String>> {
    #[derive(serde::Deserialize)]
    struct Registry {
        defaults: HashMap<String, usize>,
    }
    #[derive(serde::Deserialize)]
    struct Gameplay {
        states: Vec<State>,
    }
    #[derive(serde::Deserialize)]
    struct State {
        item: Option<String>,
        /// A mod-content row that repeats an earlier state's (`horizon_world::json_file::LIKE`).
        like: Option<usize>,
    }
    let read = |name: &str| match fs::read(root.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    };
    let Some(registry) = read("facts.json")? else {
        return Ok(HashMap::new());
    };
    // One file after the other: the 56 MB read is gone before the next is read. Parsing from the
    // bytes is several times faster than from a `BufReader<File>`, which serde_json reads byte by
    // byte.
    let registry: Registry = serde_json::from_slice(&registry)?;
    let Some(gameplay) = read("gameplay-facts.json")? else {
        return Ok(HashMap::new());
    };
    let gameplay: Gameplay = serde_json::from_slice(&gameplay)?;
    registry
        .defaults
        .into_iter()
        .map(|(block, state)| {
            let row = gameplay
                .states
                .get(state)
                .ok_or("block default state is missing gameplay facts")?;
            let row = match row.like {
                Some(like) => gameplay
                    .states
                    .get(like)
                    .ok_or("a gameplay row repeats a missing row")?,
                None => row,
            };
            let item = row.item.as_deref().unwrap_or("minecraft:air");
            Ok((block, item.to_owned()))
        })
        .collect()
}

/// Registry metadata used by ingredient component codecs at the load boundary.
pub(super) fn component_registry(
    root: &Path,
    enchantments: &crate::enchant::Enchantments,
    entity_tags: &HashMap<String, HashSet<String>>,
) -> Result<Arc<horizon_client_core::registries::Registries>> {
    let mut registry = horizon_client_core::registries::Registries::default();
    let path = root.join("command-registries.json");
    if path.exists() {
        registry.fill_from_export(&serde_json::from_slice(&fs::read(path)?)?);
    }
    let path = root.join("registries.json");
    if path.exists() {
        let json: Value = serde_json::from_slice(&fs::read(path)?)?;
        if let Some(entries) = json["minecraft:data_component_type"]["entries"].as_object() {
            registry
                .by_registry
                .entry("minecraft:data_component_type".into())
                .or_default()
                .ids = entries.keys().cloned().collect();
        }
    }
    registry.set_enchantment_ids(
        enchantments
            .list
            .iter()
            .map(|entry| entry.id.to_string())
            .collect(),
    );
    // The prepared entity table includes content-mod types, unlike a vanilla-only
    // command export. Re-read it for each catalog/load, including pack reload.
    let path = root.join("entity-types.json");
    let entity_ids = match fs::read(&path) {
        Ok(bytes) => {
            let rows: serde_json::Map<String, Value> = serde_json::from_slice(&bytes)?;
            Some(
                rows.keys()
                    .map(|name| {
                        horizon_core::identifier::Identifier::parse(name).map(|id| id.to_string())
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()?,
            )
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(error.into()),
    };
    let entity_ids = entity_ids.unwrap_or_else(|| registry.ids("minecraft:entity_type").to_vec());
    let entities = registry
        .by_registry
        .entry("minecraft:entity_type".into())
        .or_default();
    entities.ids = entity_ids;
    entities.ids.sort();
    entities.ids.dedup();
    // These are the current merged pack tags, not the export's stale tag names.
    entities.tags = entity_tags.keys().cloned().collect();
    entities.tags.sort();
    // The command export is vanilla-only. World recipe loads bind their active
    // frozen catalog; standalone catalogs load the full pack/mod catalog above.
    registry.damage_types.clear();
    registry.by_registry.insert(
        "minecraft:damage_type".into(),
        horizon_client_core::registries::RegistryIds::default(),
    );
    Ok(Arc::new(registry))
}

#[cfg(test)]
mod block_items_tests {
    use super::*;

    fn write(root: &Path, item: &str) {
        fs::write(
            root.join("facts.json"),
            r#"{"defaults":{"test:a":0,"test:b":1}}"#,
        )
        .unwrap();
        fs::write(
            root.join("gameplay-facts.json"),
            format!(r#"{{"states":[{{"item":"{item}"}},{{"like":0}}]}}"#),
        )
        .unwrap();
    }

    /// The default states' items are read once for the same files, and again when a file changes;
    /// a row that repeats an earlier one has its item, a state with none is air.
    #[test]
    fn the_table_is_kept_for_the_files_it_was_read_from() {
        let root = std::env::temp_dir().join(format!("horizon-block-items-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        write(&root, "test:one");
        let first = block_items(&root).unwrap();
        assert_eq!(first["test:a"], "test:one");
        assert_eq!(first["test:b"], "test:one");
        let again = block_items(&root).unwrap();
        assert!(Arc::ptr_eq(&first, &again), "the same files give the table kept");
        // A different size is a different file.
        write(&root, "test:other_item");
        let changed = block_items(&root).unwrap();
        assert_eq!(changed["test:a"], "test:other_item");
        fs::write(root.join("gameplay-facts.json"), r#"{"states":[{},{}]}"#).unwrap();
        assert_eq!(block_items(&root).unwrap()["test:a"], "minecraft:air");
        // Missing files: no table, and no error.
        fs::remove_file(root.join("facts.json")).unwrap();
        assert!(block_items(&root).unwrap().is_empty());
        let _ = fs::remove_dir_all(&root);
    }
}
