// Included in modding/mods/mod.rs to preserve its existing module scope.

/// [`content_root`]'s registrations from the overlay it built.
fn register_content(
    root: &std::path::Path,
    overlay: ContentOverlay,
) -> horizon_client::Result<horizon_assets::resource_source::ResourceRoot> {
    let world_fluids = horizon_client::mod_content::register_world_fluids(&overlay.mods)?;
    register_block_entity_types(overlay.root.prepared(), &overlay.mods)?;
    if overlay.announce {
        horizon_protocol::mod_list::set_local(overlay.announced);
    }
    // What every level.dat saved from here on records, and what a world is checked against
    // before it opens (`level_mods`).
    horizon_client::save::level_mods::set_content_mods(Some(overlay.content_mods));
    horizon_client::save::level_mods::set_replacements(Some(declared_replacements(&overlay.mods)));
    if overlay.root.prepared() != root {
        log::info!(
            "Horizon: content from {} mod(s) in {}",
            overlay.mods.len(),
            overlay.root.prepared().display()
        );
    }
    // Only the mods' own HUD textures may lose resolution to fit the atlas.
    horizon_client::hud::set_mod_namespaces(
        overlay
            .mods
            .iter()
            .flat_map(|m| m.content.namespaces.iter().cloned())
            .collect(),
    );
    super::code_block_owners::stage(
        overlay.root.prepared(),
        overlay
            .mods
            .iter()
            .map(|m| (m.id.as_str(), &m.content.namespaces[..])),
    );
    register_mob_effects(overlay.root.prepared(), &overlay.mods)?;
    register_potions(&overlay.mods)?;
    resolve_particle_providers(overlay.root.source())?;
    mod_api::__private::resolve_effects(
        horizon_client_core::potions::all_effects()
            .map(|def| horizon_client_core::potions::namespaced(def.id)),
        |id| horizon_client_core::potions::effect(id).map(|def| def.index),
    )
    .map_err(|errors| errors.join("\n"))?;
    for def in horizon_client_core::potions::mod_effects() {
        if let Some(owner) = def.owner
            && let Some(key) = mod_api::__private::effect_key_by_index(def.index)
        {
            mod_api::__private::set_effect_owner(key, owner);
        }
    }
    // Borrow the large block and state tables without building their JSON trees.
    // A map keeps the last occurrence of a repeated key, as the full JSON read did.
    let registry: serde_json::Value = {
        let path = overlay.root.prepared().join("block-behaviours.json");
        let bytes = horizon_world::json_file::read_bytes(&path)?;
        let fields: BTreeMap<String, &serde_json::value::RawValue> =
            horizon_world::json_file::parse(&path, &bytes)?;
        let raw = fields.get("fluids").ok_or("missing fluid registry")?;
        horizon_world::json_file::parse(&path, raw.get().as_bytes())?
    };
    let fluids = registry.as_array().ok_or("missing fluid registry")?;
    let mut fluids = fluids
        .iter()
        .map(|value| value.as_str().ok_or("invalid fluid registry entry"))
        .collect::<Result<Vec<_>, _>>()?;
    fluids.extend(world_fluids.iter().map(String::as_str));
    mod_api::__private::resolve_fluids(
        &fluids,
        &horizon_world::fluid::FluidKind::ALL.map(|kind| kind.name()),
    )
    .map_err(|errors| {
        errors
            .into_iter()
            .map(|error| error.to_string())
            .collect::<Vec<_>>()
            .join("\n")
    })?;
    register_entity_types(&overlay.mods);
    register_menu_types(&overlay.mods)?;
    register_iterated_registries(overlay.root.prepared())?;
    horizon_client::mod_content::set_fluid_looks(&overlay.mods);
    Ok(overlay.root)
}

/// Publish the built-in registry orders mods iterate. The report already
/// includes the types and menus the content overlay registered, in registration
/// order (`BuiltInRegistries` protocol ids).
pub(in crate::game) fn register_iterated_registries(
    root: &std::path::Path,
) -> horizon_client::Result<()> {
    use horizon_protocol::registry::Builtin;
    let path = Builtin::require(root)?;
    let builtin = Builtin::load(&path)?;
    if let Some(ids) = builtin.get("minecraft:entity_type") {
        let general = mod_api::__private::general_entity_type_declarations();
        let general_ids = general
            .iter()
            .map(|decl| decl.id.as_str())
            .filter(|id| !ids.names.iter().any(|existing| existing == id));
        mod_api::__private::resolve_entity_types(
            ids.names.iter().map(String::as_str).chain(general_ids),
        )
        .map_err(|errors| errors.join("\n"))?;
    }
    if let Some(ids) = builtin.get("minecraft:game_event") {
        mod_api::__private::resolve_game_events(ids.names.iter().map(String::as_str))
            .map_err(|errors| errors.join("\n"))?;
    }
    if let Some(ids) = builtin.get("minecraft:menu") {
        mod_api::__private::resolve_menus(ids.names.iter().map(String::as_str))
            .map_err(|errors| errors.join("\n"))?;
    }
    Ok(())
}

fn register_block_entity_types(
    root: &std::path::Path,
    mods: &[horizon_client::mod_content::ContentMod],
) -> horizon_client::Result<()> {
    use horizon_client::block_entity_types::{self, BlockEntityTypes};
    use horizon_protocol::registry::Builtin;
    let path = Builtin::require(root)?;
    let builtin = Builtin::load(&path)?;
    let names = &builtin
        .get("minecraft:block_entity_type")
        .ok_or("missing block entity type registry")?
        .names;
    let membership = mods
        .iter()
        .flat_map(|m| &m.content.block_entity_types)
        .flat_map(|kind| {
            kind.blocks
                .iter()
                .map(|block| (block.clone(), kind.id.clone()))
        })
        .collect();
    let mut types = BlockEntityTypes::new(membership, names.clone());
    let blocks = builtin.get("minecraft:block");
    for block in blocks
        .into_iter()
        .flat_map(|ids| &ids.names)
        .filter(|name| name.starts_with("minecraft:"))
    {
        if let Some(kind) = horizon_client::lan::chunks::block_entity_type(block) {
            types.template(block.clone(), block.clone(), kind.to_owned());
        }
    }
    for block in mods.iter().flat_map(|m| &m.content.blocks) {
        // A copper chest template has no `block_entity_type` arm of its own
        // (its entity is the chest kind), so fall back to the stock item
        // container type: without a registered template the stock container
        // resolver cannot see what this block was templated on.
        if let Some(kind) =
            horizon_client::lan::chunks::block_entity_type(&block.template).or_else(|| {
                horizon_client::containers::BlockEntity::builtin_item_container_type(
                    &block.template,
                )
            })
        {
            types.template(block.id.clone(), block.template.clone(), kind.to_owned());
            // A template whose vanilla block holds items holds them here too, so a
            // content mod's chest opens as a chest.
            if horizon_client::containers::BlockEntity::has_builtin_item_container(&block.template)
            {
                types.add_valid(&block.id, kind)?;
            }
        }
    }
    mod_api::__private::resolve_block_entity_types(types.names(), |id| types.key(id))
        .map_err(|errors| errors.join("\n"))?;
    let additions: Vec<(String, String)> = if let Some(current) = block_entity_types::current() {
        current
            .memberships()
            .map(|(block, kind)| (kind.to_owned(), block.to_owned()))
            .collect()
    } else {
        let keys: Vec<_> = types
            .names()
            .filter_map(mod_api::__private::block_entity_type_key)
            .collect();
        let mut additions = Vec::new();
        Game::native_block_entity_type_add_blocks(
            &RegistrationContext::new(),
            &keys,
            &mut additions,
        );
        additions
            .into_iter()
            .map(|(kind, block)| {
                Ok((
                    mod_api::__private::block_entity_type_name(kind)
                        .ok_or("unknown block entity type key")?
                        .to_owned(),
                    mod_api::__private::block_key_id(block)
                        .ok_or("unknown block key")?
                        .to_owned(),
                ))
            })
            .collect::<horizon_client::Result<_>>()?
    };
    if additions.is_empty() {
        block_entity_types::install(types)?;
        return Ok(());
    }
    // Empty registration needs no block IDs or class data; requested additions do.
    let blocks = blocks.ok_or("missing block registry")?;
    let behavior: serde_json::Value =
        horizon_world::json_file::read(&root.join("block-behaviours.json"))?;
    let classes: std::collections::BTreeMap<&str, Vec<&str>> = behavior["blocks"]
        .as_array()
        .ok_or("missing block behaviors")?
        .iter()
        .filter_map(|entry| {
            Some((
                entry["name"].as_str()?,
                entry["class"]
                    .as_array()?
                    .iter()
                    .filter_map(|v| v.as_str())
                    .collect(),
            ))
        })
        .collect();
    // Use the original valid sets for every addition; listener order cannot relax the constraint.
    let bases: std::collections::BTreeMap<String, String> = types
        .names()
        .filter_map(|kind| {
            let mut valid = types
                .memberships()
                .filter(|(_, k)| *k == kind)
                .filter_map(|(b, _)| classes.get(b));
            let first = valid.next()?;
            let rest: Vec<_> = valid.collect();
            first
                .iter()
                .find(|class| rest.iter().all(|chain| chain.contains(class)))
                .map(|class| (kind.to_owned(), (*class).to_owned()))
        })
        .collect();
    for (kind, block) in additions {
        let (kind, block) = (kind.as_str(), block.as_str());
        if blocks.id(block).is_none() {
            return Err(format!("unknown block {block}").into());
        }
        if block == block_entity_types::WATER_CAULDRON
            && let Some(owner) = types.type_for(block)
            && owner != kind
        {
            return Err(
                format!("block {block} is already owned by block entity type {owner}").into(),
            );
        }
        if let Some(base) = bases.get(kind)
            && !classes
                .get(block)
                .is_some_and(|chain| chain.contains(&base.as_str()))
        {
            return Err(format!("block {block} must inherit {base} to be valid for {kind}").into());
        }
        types.add_valid(block, kind)?;
    }
    block_entity_types::install(types)?;
    Ok(())
}

/// Manifest identity for the configuration-phase mod check.
fn announced_entry(
    id: &str,
    version: &str,
    side: mod_api::Side,
) -> horizon_protocol::mod_list::Entry {
    use horizon_protocol::mod_list;
    use mod_api::Side;
    mod_list::Entry {
        id: id.to_owned(),
        version: version.to_owned(),
        side: match side {
            Side::Both => mod_list::Side::Both,
            Side::Server => mod_list::Side::Server,
            // `Side` is open to new kinds; until the list carries one, such a mod stays local.
            _ => mod_list::Side::Client,
        },
    }
}

/// Reads the known attribute ids from `attributes.json` under `prepared`, plus
/// any code-mod attributes already declared in `mod_api`.
fn known_attribute_ids(
    prepared: &std::path::Path,
) -> horizon_client::Result<std::collections::HashSet<String>> {
    let json: serde_json::Value =
        horizon_world::json_file::read(&prepared.join("attributes.json"))?;
    let mut ids: std::collections::HashSet<String> = json["attributes"]
        .as_array()
        .ok_or("attributes.json: missing attributes array")?
        .iter()
        .filter_map(|entry| entry["id"].as_str().map(str::to_owned))
        .collect();
    for declared in mod_api::__private::attribute_declarations().iter() {
        ids.insert(declared.id.clone());
    }
    Ok(ids)
}

/// Validates every declared attribute modifier on the mods' mob effects against
/// `known_attributes`, valid operations, finite amounts, and per-effect
/// modifier id uniqueness.
fn validate_mob_effect_modifiers(
    effects: &[(&str, &horizon_mod_package::content::MobEffect)],
    known_attributes: &std::collections::HashSet<String>,
) -> horizon_client::Result<()> {
    use horizon_mod_package::content::{ATTRIBUTE_MODIFIER_OPERATIONS, namespaced_id};
    for (_, e) in effects {
        let mut seen_ids = std::collections::HashSet::new();
        for m in &e.attribute_modifiers {
            if !known_attributes.contains(&m.attribute) {
                return Err(
                    format!("mob effect {}: unknown attribute {}", e.id, m.attribute).into(),
                );
            }
            if !namespaced_id(&m.id) {
                return Err(format!(
                    "mob effect {}: invalid attribute modifier id {}",
                    e.id, m.id
                )
                .into());
            }
            if !m.amount.is_finite() {
                return Err(format!(
                    "mob effect {}: attribute modifier {} amount must be finite",
                    e.id, m.id
                )
                .into());
            }
            if !ATTRIBUTE_MODIFIER_OPERATIONS.contains(&m.operation.as_str()) {
                return Err(format!(
                    "mob effect {}: unknown attribute modifier operation {}",
                    e.id, m.operation
                )
                .into());
            }
            if !seen_ids.insert(m.id.as_str()) {
                return Err(format!(
                    "mob effect {}: duplicate attribute modifier id {}",
                    e.id, m.id
                )
                .into());
            }
        }
    }
    Ok(())
}

/// The mods' mob effects join vanilla's (`brewing::effect`), once the root
/// holding their network ids is built. The first root that declares effects
/// sets them, until restart: a pack reload after a Mods switch builds a root
/// with others. A root declaring none freezes nothing, and a game without
/// mob effects reads the same empty list either way.
fn register_mob_effects(
    prepared: &std::path::Path,
    mods: &[horizon_client::mod_content::ContentMod],
) -> horizon_client::Result<()> {
    use horizon_client::brewing::{self, Category, ModEffectModifier, ModEffectRegistration};
    use horizon_mod_package::content::EffectCategory;
    let effects = horizon_client::mod_content::mob_effects_with_owners(mods);
    if effects.is_empty() {
        return Ok(());
    }
    if effects
        .iter()
        .any(|(_, e)| !e.attribute_modifiers.is_empty())
    {
        let known = known_attribute_ids(prepared)?;
        validate_mob_effect_modifiers(&effects, &known)?;
    }
    let set = brewing::register_mod_effects_full(effects.iter().copied().map(|(owner, e)| {
        let category = match e.category {
            EffectCategory::Beneficial => Category::Beneficial,
            EffectCategory::Harmful => Category::Harmful,
            EffectCategory::Neutral => Category::Neutral,
        };
        ModEffectRegistration {
            owner: Some(owner.to_owned()),
            id: e.id.clone(),
            color: e.color,
            category,
            sort_order: e.sort_order,
            attribute_modifiers: e
                .attribute_modifiers
                .iter()
                .map(|m| ModEffectModifier {
                    attribute: m.attribute.clone(),
                    id: m.id.clone(),
                    amount: m.amount,
                    operation: m.operation.clone(),
                })
                .collect(),
        }
    }));
    if !set
        && brewing::mod_effects()
            .iter()
            .map(|e| e.id)
            .ne(effects.iter().map(|(_, e)| e.id.as_str()))
    {
        log::warn!("Horizon: the mods' mob effects changed; restart the game to use them");
    }
    Ok(())
}

/// The mods' potions, set once from the startup root as their mob effects are,
/// after them: a potion gives vanilla's effects or a mod's.
fn register_potions(
    mods: &[horizon_client::mod_content::ContentMod],
) -> horizon_client::Result<()> {
    use horizon_client::brewing::{self, ModPotionRegistration};
    let potions = horizon_client::mod_content::potions(mods);
    if potions.is_empty() {
        return Ok(());
    }
    for potion in &potions {
        if let Some(e) = potion
            .effects
            .iter()
            .find(|e| brewing::effect(&e.id).is_none())
        {
            return Err(format!("{}: unknown mob effect {:?}", potion.id, e.id).into());
        }
    }
    let set = brewing::register_mod_potions(potions.iter().map(|p| {
        ModPotionRegistration {
            id: p.id.clone(),
            name: p.name.clone(),
            effects: p
                .effects
                .iter()
                .map(|e| (e.id.clone(), e.duration, i32::from(e.amplifier)))
                .collect(),
        }
    }));
    if !set
        && brewing::mod_potions()
            .iter()
            .map(|p| p.id)
            .ne(potions.iter().map(|p| p.id.as_str()))
    {
        log::warn!("Horizon: the mods' potions changed; restart the game to use them");
    }
    Ok(())
}

/// the mods' entity types' templates, which the tracker reads their settings
/// from, and their thrown types, as their mob effects: set once, from the
/// startup root. Living types are mobs, loaded with vanilla's from the
/// content root's `entity-types.json`.
fn register_entity_types(mods: &[horizon_client::mod_content::ContentMod]) {
    use horizon_client::{lan::tracking, projectiles};
    let mut types = horizon_client::mod_content::entity_types(mods);
    let templates = types.iter().map(|t| (t.id.clone(), t.template.clone()));
    let templates_set = tracking::register_templates(templates);
    let templates_changed = !templates_set
        && tracking::templates()
            .iter()
            .copied()
            .ne(types.iter().map(|t| (t.id.as_str(), t.template.as_str())));
    types.retain(|t| t.item.is_some());
    let set = projectiles::register_thrown_types(
        types
            .iter()
            .filter_map(|t| Some((t.id.clone(), t.item.clone()?, t.damage))),
    );
    let thrown_changed = !set
        && projectiles::thrown_types()
            .iter()
            .map(|t| t.id)
            .ne(types.iter().map(|t| t.id.as_str()));
    if templates_changed || thrown_changed {
        log::warn!("Horizon: the mods' entity types changed; restart the game to use them");
    }
}

/// the mods' menu types, as their entity types: set once, from the startup
/// root.
fn register_menu_types(
    mods: &[horizon_client::mod_content::ContentMod],
) -> horizon_client::Result<()> {
    use horizon_client::containers;
    let menus = horizon_client::mod_content::menu_types(mods);
    menu_books::validate_registered(&menus)?;
    let set = containers::register_mod_menu_types(menus.iter().map(|m| {
        let results = m.results.iter().map(|&r| usize::from(r)).collect();
        let inputs = m.inputs.iter().map(|&i| usize::from(i)).collect();
        let crafting = m.crafting.map(|c| containers::ModCrafting {
            grid: c.grid.into(),
            size: c.size.into(),
            result: c.result.into(),
        });
        let links = m.links.map(|l| containers::ModLinks {
            from: l.from.into(),
            count: l.count.into(),
        });
        containers::ModMenuType {
            id: Box::leak(m.id.clone().into_boxed_str()),
            slots: m.slots.into(),
            data_slots: m.data_slots.into(),
            results,
            inputs,
            crafting,
            links,
            player_equipment: m.player_equipment,
        }
    }));
    if !set
        && containers::mod_menu_types()
            .iter()
            .map(|m| m.id)
            .ne(menus.iter().map(|m| m.id.as_str()))
    {
        log::warn!("Horizon: the mods' menu types changed; restart the game to use them");
    }
    containers::register_mod_block_menus(horizon_client::mod_content::block_menus(mods));
    Ok(())
}

/// The block states native mods add to vanilla POI types (`native_extend_poi_types`),
/// resolved against `registry` once its block definitions are published and before any
/// world's POI tables are built; collected again when the resources reload. Each refusal
/// is logged once.
pub(super) fn extend_poi_types(registry: &horizon_world::registry::BlockRegistry) {
    let (additions, refusals) = collect_poi_extensions(registry);
    for refusal in refusals
        .into_iter()
        .chain(horizon_world::poi::extend(additions))
    {
        log::warn!("Horizon: POI type extension refused: {refusal}");
    }
}

/// Ask the mods, then turn each predicate into the complete states of `registry` it
/// selects, in registration order. A tag predicate is refused here: additions name blocks.
pub(in crate::game) fn collect_poi_extensions(
    registry: &horizon_world::registry::BlockRegistry,
) -> (Vec<horizon_world::poi::PoiExtension>, Vec<String>) {
    let Some(metadata) = mod_api::__private::block_definitions() else {
        return (Vec::new(), Vec::new());
    };
    let mut extensions = mod_api::PoiTypeExtensionRegistry::new(metadata.as_ref());
    Game::native_extend_poi_types(&RegistrationContext::new(), &mut extensions);
    let mut additions = Vec::new();
    let mut refusals = Vec::new();
    for (poi, predicate) in extensions.into_entries() {
        let record = mod_api::StatePredicateRecord::from(&predicate);
        let block = match record.target {
            mod_api::StatePredicateTarget::Block(block) => block,
            mod_api::StatePredicateTarget::Tag(_) => {
                refusals.push(format!(
                    "{poi} asked for a block tag's states; an addition names a block"
                ));
                continue;
            }
        };
        // The predicate was built on this metadata, so its block is known.
        let Ok(name) = mod_api::BlockMetadata::name(metadata.as_ref(), block) else {
            continue;
        };
        for index in 0..registry.len() {
            let state = registry
                .state(horizon_world::registry::BlockStateId(index as u32))
                .expect("registry index is in bounds");
            if state.name == name
                && record.constraints.iter().all(|constraint| {
                    state.properties.get(constraint.name.as_str()) == Some(&constraint.value)
                })
            {
                additions.push(horizon_world::poi::PoiExtension {
                    state: state.clone(),
                    poi: poi.to_string(),
                });
            }
        }
    }
    (additions, refusals)
}

/// The fluid contents native mods give their cauldron blocks
/// (`native_register_cauldron_fluid_content`), resolved against `registry` once its block
/// definitions are published, in one table with vanilla's water and lava, which the fluid
/// capability reads; collected again when the resources reload. Each refusal is logged once.
pub(super) fn register_cauldron_fluid_contents(registry: &horizon_world::registry::BlockRegistry) {
    let (contents, refusals) = collect_cauldron_fluid_contents(registry);
    for refusal in refusals {
        log::warn!("Horizon: cauldron fluid content refused: {refusal}");
    }
    crate::game::machines::cauldron_contents::install(contents);
}

/// Ask the mods, then resolve each registration against `registry` into the table after
/// vanilla's contents, in registration order: a block or fluid already in the table, an
/// unknown block or fluid, a level property the block lacks or that isn't an integer, and a
/// total of 0 or one the levels don't divide evenly are refused, with their reasons.
pub(in crate::game) fn collect_cauldron_fluid_contents(
    registry: &horizon_world::registry::BlockRegistry,
) -> (
    crate::game::machines::cauldron_contents::CauldronContents,
    Vec<String>,
) {
    use crate::game::machines::cauldron_contents::{CauldronContent, CauldronContents};
    let mut registrations = mod_api::CauldronFluidContentRegistry::default();
    Game::native_register_cauldron_fluid_content(&RegistrationContext::new(), &mut registrations);
    let mut contents = CauldronContents::vanilla();
    let mut refusals = Vec::new();
    for registration in registrations.into_entries() {
        let resolved = match (
            mod_api::__private::block_key_id(registration.block),
            mod_api::__private::fluid_id(registration.fluid),
        ) {
            (None, _) => Err("an unknown block was given a cauldron fluid content".to_owned()),
            (Some(block), None) => Err(format!("{block} was given an unknown fluid")),
            (Some(block), Some(fluid)) => CauldronContent::resolve(
                registry,
                block,
                fluid,
                registration.total,
                registration.level.as_deref(),
            ),
        };
        if let Err(refusal) = resolved.and_then(|content| contents.add(content)) {
            refusals.push(refusal);
        }
    }
    (contents, refusals)
}

/// Registered callbacks indexed directly by the slots resolved in enchantment content.
pub(in crate::game) static ENCHANTMENT_DAMAGE_EFFECTS: std::sync::OnceLock<
    Vec<std::sync::Arc<dyn mod_api::EnchantmentDamageEffect>>,
> = std::sync::OnceLock::new();

pub(super) fn register_enchantment_damage_effects() {
    let mut effects = mod_api::EnchantmentDamageRegistry::default();
    Game::native_register_enchantment_damage_effects(
        &mod_api::RegistrationContext::new(),
        &mut effects,
    );
    let (ids, callbacks): (Vec<_>, Vec<_>) = effects
        .into_entries()
        .into_iter()
        .map(|(id, effect)| (id.to_string(), effect))
        .unzip();
    horizon_items::enchant::register_damage_effects(ids);
    assert!(
        ENCHANTMENT_DAMAGE_EFFECTS.set(callbacks).is_ok(),
        "damage effects already registered"
    );
}
