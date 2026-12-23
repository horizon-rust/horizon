//! Admit a complete candidate before changing the live functions, tables or pack selection.
use super::{DataStore, Game, PackStack, registry_graph};
use horizon_client::{
    crafting::mod_recipes::{SkippedRecipes, check_file},
    items::Items,
};
use horizon_items::recipe_sources::{collect_sources, source_path};
use horizon_world::{conditions::LoadConditions, loot::PackOverlay, pack_filter::PackFilter};
use mod_api::__private::reload::ReloadStageError;

/// The lines vanilla logs for a refused registry: an error when a reference does not bind, a
/// warning for the validation problems after it.
fn report_failure(error: &registry_graph::Error) {
    for line in &error.lines {
        if error.binding {
            log::error!("{line}");
        } else {
            log::warn!("{line}");
        }
    }
}

impl PackStack {
    /// `ReloadableServerRegistries.reload`: bind the selected resources before
    /// publishing the library or running any listener's apply step.
    pub(in crate::game) fn validate(
        &self,
        game: &Game<'_>,
        store: &DataStore,
        conditions: &LoadConditions,
        root: &std::path::Path,
    ) -> Result<(), ReloadStageError> {
        let packs = self.selected_packs();
        let (registries, mut errors) = game.check_slot_sources(store);
        match registry_graph::check(&packs, registries, conditions) {
            Ok(tags) => {
                self.tags.get_or_init(|| tags);
            }
            Err(error) => {
                report_failure(&error);
                errors.extend(error.lines);
            }
        }

        // Validate selected recipe files alongside registry binding, without
        // firing mod recipe hooks, so a recipe-only failure is refused before
        // native server-reload listener apply callbacks run on the candidate.
        errors.extend(self.check_recipes(root, conditions, &store.filters, game.res.items()));
        if errors.is_empty() {
            Ok(())
        } else {
            Err(ReloadStageError::DataSource(errors.join("\n")))
        }
    }

    /// Why the selected recipe files refuse the load. A content mod's invalid file does not: it is
    /// skipped, here and in every table built from this stack. A file a pack above the mods
    /// supplies counts as that pack's.
    pub(super) fn check_recipes(
        &self,
        root: &std::path::Path,
        conditions: &LoadConditions,
        hidden: &[PackFilter],
        items: &Items,
    ) -> Vec<String> {
        let mut files = super::content_overlay(self);
        let content = self.content.source();
        let (_, above) = self.overlay_layers();
        let from_mod = |id: &str| {
            let path = source_path(id);
            content.contains(&path) && !above.iter().any(|pack| pack.source().contains(&path))
        };
        let overlay = PackOverlay {
            files: &files,
            hidden,
            conditions,
        };
        let skipped = match SkippedRecipes::find(root, &overlay, items, content, from_mod) {
            Ok(skipped) => self.skipped_recipes.get_or_init(|| skipped),
            Err(error) => return vec![error.to_string()],
        };
        // What is left to check: the mods' other recipes just passed.
        files.retain_mut(|(key, versions)| {
            if skipped.contains(key) {
                return skipped.retain(key, versions);
            }
            !key.strip_prefix("recipe/").is_some_and(from_mod)
        });
        let overlay = PackOverlay {
            files: &files,
            hidden,
            conditions,
        };
        let mut errors = Vec::new();
        match collect_sources(root, &overlay, &mut errors) {
            Ok(files) => errors.extend(
                files
                    .iter()
                    .filter_map(|(name, file)| check_file(name, file, items).err()),
            ),
            Err(error) => errors.push(error.to_string()),
        }
        errors
    }
}
