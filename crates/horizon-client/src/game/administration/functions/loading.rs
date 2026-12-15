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
        let packs = self
            .builtin
            .iter()
            .chain(self.enabled_packs())
            .collect::<Vec<_>>();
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
        if errors.is_empty() {
            return Ok(());
        }

        // Recipes normally bind while staging the world tables, after native
        // listeners have applied. Here the load is already refused: diagnose
        // the selected files too, without firing any of the mod recipe hooks.
        let files = super::content_overlay(self);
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
                                Ingredient::validate_recipe(&value, game.res.items(), &name)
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
