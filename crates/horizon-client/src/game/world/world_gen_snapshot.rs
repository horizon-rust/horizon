use super::*;

/// Resolve one validated generator-settings snapshot after migration and install it on `level`.
/// Valid saved settings (including seed 0) are preserved; missing or unusable settings get a
/// fresh seed and resolve the enabled data packs' dimensions.
pub(super) fn resolve_world_gen_snapshot(
    save_root: &std::path::Path,
    level: &mut Level,
    created: bool,
    fallback_seed: impl FnOnce() -> i64,
    res: &Resources,
    pack: &PackResources,
    options: &Options,
) {
    let gen_settings = match horizon_client::save::world_gen_settings(save_root) {
        Some(settings) => {
            if let Some(saved_seed) = horizon_client::save::world_gen_seed(&settings) {
                level.seed = saved_seed;
            }
            settings
        }
        None => {
            if !created {
                level.seed = fallback_seed();
            }
            let saved_packs = level
                .data_packs
                .clone()
                .or_else(|| horizon_client::save::data_pack_selection(save_root));
            let (overrides, _) = worldgen_overrides_with_selection(
                save_root,
                &options.resources,
                res.biomes(),
                &level.enabled_features,
                saved_packs.as_ref(),
                &pack.additional_data,
            );
            horizon_client::save::fallback_world_gen_settings(level.seed, &overrides)
        }
    };
    level.world_gen_settings = Some(gen_settings);
}

/// The worldgen entries of the world's enabled data packs using an explicit pack selection.
pub(super) fn worldgen_overrides_with_selection(
    world_root: &std::path::Path,
    resources: &std::path::Path,
    biomes: &horizon_client::biome::Biomes,
    enabled_features: &[String],
    saved: Option<&horizon_client::datapack::Selection>,
    additional: &[Arc<horizon_client::datapack::DataPack>],
) -> (
    horizon_world::worldgen::overrides::WorldgenOverrides,
    Vec<String>,
) {
    let packs = super::pack_finders::data_repository(world_root, resources, additional);
    let enabled = horizon_client::datapack::enabled_ids(saved, &packs, enabled_features);
    let enabled: Vec<_> = enabled
        .iter()
        .filter_map(|id| packs.iter().find(|p| &p.id == id))
        .collect();
    horizon_client::datapack::worldgen_overrides(&enabled, |b| biomes.contains(b))
}

pub(super) fn level_shapes_with(
    world_root: &std::path::Path,
    resources: &std::path::Path,
    biomes: &horizon_client::biome::Biomes,
    additional: &[Arc<horizon_client::datapack::DataPack>],
    gen_settings: Option<&horizon_core::nbt::Tag>,
) -> horizon_client::chunk::LevelShapes {
    let packs = super::pack_finders::data_repository(world_root, resources, additional);
    let enabled_features = horizon_client::save::Level::read(world_root)
        .map(|l| l.enabled_features)
        .unwrap_or_default();
    let saved = horizon_client::save::data_pack_selection(world_root);
    let enabled = horizon_client::datapack::enabled_ids(saved.as_ref(), &packs, &enabled_features);
    let enabled: Vec<_> = enabled
        .iter()
        .filter_map(|id| packs.iter().find(|p| &p.id == id))
        .collect();
    // What the packs leave out is logged when the generator reads them.
    let (mut overrides, _) =
        horizon_client::datapack::worldgen_overrides(&enabled, |b| biomes.contains(b));
    horizon_client::save::merge_saved_world_gen_dimensions_from(gen_settings, &mut overrides);
    let shapes = super::world_loading::shapes_of(&overrides);
    super::world_loading::set_level_sea_levels(
        &overrides,
        horizon_world::worldgen::overrides::mod_dimensions(),
        resources,
    );
    shapes
}
