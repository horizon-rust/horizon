// Included in modding/mods/mod.rs to preserve its existing module scope.

/// `root` with the content mods that are on layered over it
/// (docs/modpacks.md): their blocks, items, data and assets. Read once at
/// start, before the resources load; a mod whose content is refused is left
/// out here and its row on the Mods page says why.
/// The merged content root and the accepted content mods behind it, before
/// any process-wide registration. A caller that only reads the overlay (the
/// reload tests) must not freeze the mod registries for the rest of the
/// process.
pub(super) struct ContentOverlay {
    /// The root with the mods' content merged in.
    pub(super) root: horizon_assets::resource_source::ResourceRoot,
    /// The accepted content mods, in overlay order.
    pub(super) mods: Vec<horizon_client::mod_content::ContentMod>,
    /// The protocol entries of the accepted mods.
    pub(super) announced: Vec<horizon_protocol::mod_list::Entry>,
    /// Whether the protocol's local mod list is still unset.
    pub(super) announce: bool,
    /// The accepted content-only mods, each with its version, for the worlds saved to record.
    pub(super) content_mods: Vec<horizon_client::save::level_mods::ModRecord>,
}

/// Builds the content overlay: every enabled or dev content mod's files
/// merged over `root`. Registration of what the mods declare is
/// [`content_root`]'s step.
pub(super) fn content_overlay(
    root: &std::path::Path,
    sources: &ModsState,
    jar_store: &std::path::Path,
) -> horizon_client::Result<ContentOverlay> {
    use horizon_client::mod_content::{self, ContentMod};
    let here = std::env::current_dir().unwrap_or_default();
    let original_base = root.to_owned();

    let requirements = jar_requirements_for(
        sources.jar_side,
        sources
            .native
            .packages()
            .iter()
            .map(|p| &p.manifest)
            .chain(sources.selected.iter().map(|p| &p.package.manifest))
            .map(|m| (m.id.as_str(), m.jar.as_slice())),
    )?;
    let refused = missing_jars(jar_store, &requirements)?;
    *sources.refused.lock().unwrap() = refused.clone();
    if let Some(missing) = refused.iter().find(|missing| {
        missing
            .owners
            .iter()
            .any(|id| sources.native.built().iter().any(|built| built.id == id))
    }) {
        return Err(missing.clone().into());
    }

    let mut known = None;
    let mut mods: Vec<ContentMod> = Vec::new();
    let mut content_mods = Vec::new();
    let announce = !horizon_protocol::mod_list::is_set();
    let mut announced: Vec<_> = if announce {
        sources
            .native
            .built()
            .iter()
            .map(|m| announced_entry(m.id, m.version, m.side))
            .collect()
    } else {
        Vec::new()
    };
    struct PackageSource<'a> {
        path: &'a std::path::Path,
        manifest: &'a horizon_mod_package::Manifest,
        content_only: bool,
    }
    let native = sources.native.packages().iter().map(|p| PackageSource {
        path: &p.path,
        manifest: &p.manifest,
        content_only: false,
    });
    let content = sources.selected.iter().map(|p| PackageSource {
        path: &p.path,
        manifest: &p.package.manifest,
        content_only: true,
    });
    let mut seen = std::collections::HashSet::new();
    let packages: Vec<_> = native
        .chain(content)
        .filter(|source| {
            !refused
                .iter()
                .any(|missing| missing.owners.contains(&source.manifest.id))
        })
        .filter(|source| {
            !(sources.content_refused.lock().unwrap().iter())
                .any(|(id, _)| *id == source.manifest.id)
        })
        .filter(|source| {
            let code = source.manifest.native.is_some() || source.manifest.wasm.is_some();
            !code || seen.insert(source.manifest.id.as_str())
        })
        .collect();
    let manifests: Vec<_> = packages.iter().map(|source| source.manifest).collect();
    let overrides = horizon_mod_package::dependencies::Overrides::read(&sources.overrides_dir)?;
    let resolution = horizon_mod_package::dependencies::resolve_manifests(
        &manifests,
        sources.installation_side,
        &overrides,
    )
    .map_err(|error| error.to_string())?;
    let order = resolution.order;
    // Hooks are queried on the calling thread, never from a content reader.
    let native = native_declared();
    let requests: Vec<_> = order
        .iter()
        .map(|&index| {
            let source = &packages[index];
            let mut declared =
                super::native_content_items::owned_item_ids(source.manifest, &native.items);
            declared.extend(native.fluids.iter().filter_map(|fluid| {
                let (ns, _) = fluid.id.split_once(':')?;
                source
                    .manifest
                    .owned_namespaces()
                    .any(|owned| owned == ns)
                    .then(|| fluid.bucket_id())?
            }));
            (source.path, source.manifest, declared)
        })
        .collect();
    let read = read_contents(&requests);
    for (index, content) in order.into_iter().zip(read) {
        let source = &packages[index];
        let m = source.manifest;
        let content = match content {
            Ok(content) => content,
            Err(e) => {
                log::warn!("Horizon: mod {} content not loaded: {e}", m.id);
                continue;
            }
        };
        // What every client must have refuses a server package outright, code or content alone.
        if let Some(e) = content.server_only_refusal(m) {
            return Err(e.into());
        }
        let known = match &mut known {
            Some(types) => types,
            None => match mod_content::known_components(root) {
                Ok(types) => known.insert(types),
                Err(e) => {
                    log::warn!("Horizon: content mods not loaded: {e}");
                    return Err(e);
                }
            },
        };
        let candidate = ContentMod {
            id: m.id.clone(),
            content,
            jars: (m.jar.iter())
                .filter(|jar| jar.needed_on(sources.jar_side))
                .cloned()
                .collect(),
        };
        match mod_content::accept_mod(&mut mods, candidate, known) {
            Ok(_) if source.content_only => {
                content_mods.push(horizon_client::save::level_mods::ModRecord {
                    id: m.id.clone(),
                    version: m.version.clone(),
                });
                if announce {
                    announced.push(announced_entry(&m.id, &m.version, m.side));
                }
            }
            Ok(_) => {}
            Err(e) => log::warn!("Horizon: mod {} content not loaded: {e}", m.id),
        }
    }
    let NativeDeclared {
        errors,
        blocks,
        items,
        types,
        fluids,
        vanilla_shapes,
    } = &*native;
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    let mut items = std::borrow::Cow::Borrowed(items);
    for fluid in fluids {
        if let Some(bucket) = mod_content::native_world_bucket(&mods, fluid)? {
            items.to_mut().push(bucket);
        }
    }
    let declared_ids = (blocks.iter().map(|b| ("block", b.id.as_str())))
        .chain(items.iter().map(|i| ("item", i.id.as_str())))
        .chain(types.iter().map(|t| ("block entity type", t.id.as_str())))
        .chain(fluids.iter().map(|f| ("fluid", f.id.as_str())));
    for m in packages.iter().map(|s| s.manifest) {
        if m.side != horizon_mod_package::manifest::Side::Both {
            for (hook, name) in [
                (mod_api::HookId::PowderSnowWalkable, "powder_snow_walkable"),
                (mod_api::HookId::EntityGravity, "entity_gravity"),
            ] {
                if mod_api::__private::subscribes_to(&m.id, hook) {
                    return Err(format!(
                        "{}: {name} changes predicted movement and requires side = \"both\"",
                        m.id
                    )
                    .into());
                }
            }
        }
        if let Some(e) = m.server_only_declaration(declared_ids.clone()) {
            return Err(e.into());
        }
        let side_label = match m.side {
            horizon_mod_package::manifest::Side::Server => Some("server"),
            horizon_mod_package::manifest::Side::BothOptional => Some("both_optional"),
            _ => None,
        };
        if let Some(label) = side_label
            && vanilla_shapes.iter().any(|(id, _)| *id == m.id)
        {
            return Err(format!(
                "{}: a side = \"{label}\" mod declares vanilla block shapes, which every client                  must have; declare side = \"both\"",
                m.id
            )
            .into());
        }
        if m.side == horizon_mod_package::manifest::Side::Server
            && let Some(requirement) = mod_api::__private::client_requirement(&m.id)
        {
            return Err(format!(
                "{}: a side = \"server\" mod {requirement}; declare side = \"both\"",
                m.id
            )
            .into());
        }
        if m.side == horizon_mod_package::manifest::Side::BothOptional
            && let Some(requirement) = mod_api::__private::required_payload(&m.id)
        {
            return Err(format!(
                "{}: a side = \"both_optional\" mod {requirement}; make the payload optional",
                m.id
            )
            .into());
        }
    }
    if !blocks.is_empty() || !items.is_empty() || !types.is_empty() {
        let known = match &mut known {
            Some(types) => types,
            None => known.insert(mod_content::known_components(root)?),
        };
        let errors = mod_content::accept_declared(&mut mods, blocks, &items, types, known);
        if !errors.is_empty() {
            return Err(errors.join("\n").into());
        }
        mod_content::accept_world_fluids(&mut mods, fluids);
        // A file item's remainder named a code-declared item that was refused: that mod
        // alone is left out, not every content mod through the overlay's check.
        for e in mod_content::drop_dangling_remainders(&mut mods) {
            log::warn!("Horizon: {e}");
        }
    }
    if !vanilla_shapes.is_empty() {
        let errors = mod_content::accept_vanilla_shapes(&mut mods, vanilla_shapes);
        if !errors.is_empty() {
            return Err(errors.join("\n").into());
        }
    }
    // Content validation may refuse a package. Revalidate against what really
    // loaded so dependents cannot start with a missing required content mod.
    let loaded: Vec<_> = manifests
        .into_iter()
        .filter(|package| {
            mods.iter().any(|content| content.id == package.id)
                || sources
                    .native
                    .built()
                    .iter()
                    .any(|native| native.id == package.id)
        })
        .collect();
    let resolved = horizon_mod_package::dependencies::resolve_manifests(
        &loaded,
        sources.installation_side,
        &overrides,
    )
    .map_err(|error| error.to_string())?;
    let cache = here.join(".horizon-cache");
    // Content admission and the live code-dispatch boundary jointly determine
    // what loaded. Namespaces and raw startup metadata cannot answer this.
    let inventory = sources.enabled_inventory(|id| mods.iter().any(|loaded| loaded.id == id));
    let prepared = super::load_conditions::content_root_with_conditions(
        root, jar_store, &mods, &cache, &inventory, sources,
    )?;
    let root = mod_content::resolved_resources(root, prepared, jar_store, &mods, cache)?;
    let _ = sources.content_base.set(original_base);
    *sources.load_notices.lock().unwrap() = resolved.warnings;
    Ok(ContentOverlay {
        root,
        mods,
        announced,
        announce,
        content_mods,
    })
}

/// [`content_overlay`] without the content-only mods whose declarations it refuses
/// (an unknown template or sound block, ...): each is left out and the overlay built
/// again, so one bad mod doesn't stop the game; its row on the Mods page says why.
fn admitted_overlay(
    root: &std::path::Path,
    sources: &ModsState,
    jar_store: &std::path::Path,
) -> horizon_client::Result<ContentOverlay> {
    loop {
        let error = match content_overlay(root, sources, jar_store) {
            Ok(overlay) => return Ok(overlay),
            Err(error) => error,
        };
        match error.downcast_ref::<horizon_client::mod_content::ContentModRefused>() {
            Some(refused) if sources.refuse_content(refused) => {
                log::warn!("Horizon: mod {} not loaded: {refused}", refused.id);
            }
            _ => return Err(error),
        }
    }
}

pub(in crate::game) fn resolve_particle_providers(
    source: &horizon_assets::resource_source::ResourceSource,
) -> Result<(), String> {
    if mod_api::__private::particles_resolved() {
        return Ok(());
    }
    // Resolve all particle providers once, alongside the other load-owned registries.
    let mut particles: Vec<String> = horizon_client::particles::ParticleType::ALL
        .iter()
        .map(|ty| format!("minecraft:{}", ty.name()))
        .collect();
    particles.extend(
        source
            .list_under("assets", &["particles"])
            .into_iter()
            .filter_map(|path| {
                let path = path.strip_prefix("assets/")?;
                let (namespace, path) = path.split_once("/particles/")?;
                let path = path.strip_suffix(".json")?;
                let id = format!("{namespace}:{path}");
                mod_api::Identifier::parse_namespaced(&id)?;
                // A vanilla-namespace file the game has no particle for is a leftover of an
                // older resource extraction, not a mod's declaration: skip it, never refuse startup.
                if namespace == "minecraft"
                    && horizon_client::particles::ParticleType::from_name(&id).is_none()
                {
                    log::warn!("Horizon: ignoring {id}: no such vanilla particle in this version");
                    return None;
                }
                Some(id)
            }),
    );
    mod_api::__private::resolve_particles(particles.iter().map(String::as_str), |id| {
        horizon_client::particles::ParticleType::from_name(id)
            .map(|ty| mod_api::__private::ParticleKind::Vanilla(ty as u32))
            .or_else(|| {
                (!id.starts_with("minecraft:")).then_some(mod_api::__private::ParticleKind::Custom)
            })
    })
    .map_err(|errors| errors.join("\n"))?;
    Ok(())
}

/// What the mods' `without_mod` fields name, as declared: the resources' load keeps the ones
/// whose vanilla id exists (`level_mods::Replacements::resolve`). A block's own item follows
/// its block.
fn declared_replacements(
    mods: &[horizon_client::mod_content::ContentMod],
) -> horizon_client::save::level_mods::Replacements {
    let mut declared = horizon_client::save::level_mods::Replacements::default();
    for content in mods.iter().map(|m| &m.content) {
        declared.blocks.extend(content.blocks_without_mod.clone());
        declared.items.extend(content.items_without_mod.clone());
        declared.items.extend(
            (content.blocks.iter())
                .filter(|block| block.item)
                .filter_map(|block| {
                    let to = content.blocks_without_mod.get(&block.id)?;
                    Some((block.id.clone(), to.clone()))
                }),
        );
    }
    declared
}

/// The content root with everything the mods declare registered against the
/// process: block entities, mob effects, entity and menu types, fluid looks,
/// and the protocol's local mod list, each set once.
pub(super) fn content_root(
    root: &std::path::Path,
    sources: &ModsState,
) -> horizon_client::Result<horizon_assets::resource_source::ResourceRoot> {
    let _step = horizon_client::spans::startup::step("mods.content_root");
    let jar_store = horizon_client::logging::game_home().join("jars");
    let overlay = {
        let _step = horizon_client::spans::startup::step("mods.overlay");
        admitted_overlay(root, sources, &jar_store)?
    };
    let jarless = sources.refused.lock().unwrap().clone();
    let refused = sources.content_refused.lock().unwrap().clone();
    horizon_client::save::level_mods::leave_out(
        (jarless.into_iter().flat_map(|missing| missing.owners))
            .chain(refused.into_iter().map(|(id, _)| id)),
    );
    // A cached file only a parser finds damaged: the cache goes, to be built again.
    let prepared = overlay.root.prepared().to_path_buf();
    register_content(root, overlay).map_err(|error| {
        horizon_client::mod_content::discard_if_named(&prepared, &error.to_string())
            .map_or(error, Into::into)
    })
}
