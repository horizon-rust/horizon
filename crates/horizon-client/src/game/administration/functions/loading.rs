//! Admit a complete candidate before changing the live functions, tables or pack selection.
use super::{DataStore, Game, PackStack, registry_graph};
use horizon_client::crafting::{Ingredient, mod_kinds};
use horizon_world::{conditions::LoadConditions, loot::PackOverlay};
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

impl Game<'_> {
    /// `ReloadableServerRegistries.reload`: bind the selected resources before
    /// publishing the library or running any listener's apply step.
    pub(in crate::game) fn check_registries(
        &self,
        stack: &PackStack,
        store: &DataStore,
        conditions: &LoadConditions,
        root: &std::path::Path,
    ) -> Result<(), ReloadStageError> {
        let packs = stack
            .builtin
            .iter()
            .chain(stack.enabled_packs())
            .collect::<Vec<_>>();
        let mut errors = Vec::new();
        match registry_graph::check(&packs, &self.ui.registries, conditions) {
            Ok(tags) => {
                stack.tags.get_or_init(|| tags);
            }
            Err(error) => {
                report_failure(&error);
                errors.extend(error.lines);
            }
        }
        if let Err(error) = self.candidate_slot_source_registries(store) {
            log::error!("{error}");
            errors.push(error);
        }
        if errors.is_empty() {
            return Ok(());
        }

        // Recipes normally bind while staging the world tables, after native
        // listeners have applied. Here the load is already refused: diagnose
        // the selected files too, without firing any of the mod recipe hooks.
        let files = super::content_overlay(stack);
        let overlay = PackOverlay {
            files: &files,
            hidden: &store.filters,
            conditions,
        };
        match horizon_items::recipe_sources::collect_sources(root, &overlay, &mut errors) {
            Ok(files) => {
                for (name, value) in files {
                    let Some(kind) = value["type"].as_str() else {
                        errors.push(format!(
                            "recipe {}: missing serializer type",
                            horizon_items::recipe_sources::source_path(&name)
                        ));
                        continue;
                    };
                    match mod_kinds::recipe_type(&name, kind) {
                        Err(error) => errors.push(error),
                        Ok(_) if kind.starts_with("minecraft:") => {
                            if let Err(error) =
                                Ingredient::validate_recipe(&value, self.res.items(), &name)
                            {
                                errors.push(error);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Err(error) => errors.push(error.to_string()),
        }
        Err(ReloadStageError::DataSource(errors.join("\n")))
    }
}
