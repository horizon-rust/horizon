//! A new world's data packs from server.properties (`initial-enabled-packs`,
//! `initial-disabled-packs`): `Main.loadOrCreateConfig` builds the first selection from them when
//! the world has no level.dat, and `MinecraftServer.configurePackRepository` in init mode turns
//! it into the world's packs and feature flags.
use super::{Game, Result, log_from};
use crate::game::pack_finders;
use horizon_client::server::properties::ServerProperties;
use std::path::Path;

impl Game<'_> {
    /// Write the new world's selection (`datapacks.json`, which the pack stack reads) and return
    /// its feature flags and its whole selection (enabled including `vanilla`, disabled the packs
    /// left out), which level.dat's `enabled_features` and `DataPacks` keep from then on, as
    /// `configureRepositoryWithSelection` saves them.
    pub(super) fn write_initial_packs(
        &self,
        world: &Path,
        props: &ServerProperties,
    ) -> Result<(Vec<String>, horizon_client::datapack::Selection)> {
        let additional = pack_finders::data_packs(&self.mods);
        let packs = pack_finders::data_repository(world, &self.options.resources, &additional);
        let (enabled, disabled, features, warnings) = horizon_client::datapack::initial_selection(
            &packs,
            &props.initial_enabled_packs,
            &props.initial_disabled_packs,
        );
        for warning in warnings {
            log_from("main", "WARN", &warning);
        }
        let selection = (enabled.clone(), disabled.clone());
        // Horizon's file never names `vanilla`: the built-in pack stays on.
        let enabled: Vec<&String> = enabled.iter().filter(|id| *id != "vanilla").collect();
        let disabled: Vec<&String> = disabled.iter().filter(|id| *id != "vanilla").collect();
        std::fs::create_dir_all(world)?;
        std::fs::write(
            world.join("datapacks.json"),
            serde_json::json!({ "enabled": enabled, "disabled": disabled }).to_string(),
        )?;
        Ok((features, selection))
    }
}
