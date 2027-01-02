//! Which files of a data pack the game reads, by folder. The loaders walk these lists, and the
//! launcher reads a pack's file names against them to say how much of it runs.
use crate::worldgen::overrides;

/// The mob variant registries a world's packs add entries to
/// (`RegistryDataLoader.WORLDGEN_REGISTRIES`), which `SpawnRegistries` reads.
pub const MOB_VARIANT_KINDS: [&str; 12] = [
    "pig_variant",
    "cow_variant",
    "chicken_variant",
    "cat_variant",
    "wolf_variant",
    "frog_variant",
    "zombie_nautilus_variant",
    "pig_sound_variant",
    "cow_sound_variant",
    "chicken_sound_variant",
    "cat_sound_variant",
    "wolf_sound_variant",
];
/// The folders the content tables read (`DataStore::load`).
pub const CONTENT_KINDS: &[&str] = &[
    "advancement",
    "banner_pattern",
    "block_transformer",
    "chat_type",
    "context_float_provider",
    "context_int_provider",
    "damage_type",
    "data_maps",
    "decorated_pot_pattern",
    "dialog",
    "dimension_type",
    "dispense_behavior",
    "enchantment",
    "enchantment_provider",
    "instrument",
    "item_modifier",
    "jukebox_song",
    "loot_modifiers",
    "loot_table",
    "painting_variant",
    "predicate",
    "recipe",
    "recipe_filter",
    "sulfur_cube_archetype",
    "test_environment",
    "test_instance",
    "timeline",
    "trade_set",
    "trial_spawner",
    "trim_material",
    "trim_pattern",
    "villager_trade",
    "world_clock",
];

/// Folders `DataStore::load` and the structure templates read beside [`CONTENT_KINDS`].
const OTHER_KINDS: [&str; 3] = ["function", "slot_source", "structure"];

/// The registries whose tags the game uses, beside the chunk generator's
/// ([`overrides::reads_folder`]). The loaders take in every tag file, so this names the
/// registries something looks tags up in.
const TAG_KINDS: [&str; 27] = [
    "attribute",
    "banner_pattern",
    "block",
    "block_entity_type",
    "damage_type",
    "dialog",
    "enchantment",
    "entity_type",
    "fluid",
    "function",
    "game_event",
    "instrument",
    "item",
    "item_modifier",
    "jukebox_song",
    "loot_table",
    "mob_effect",
    "painting_variant",
    "point_of_interest_type",
    "potion",
    "predicate",
    "slot_source",
    "timeline",
    "trim_material",
    "trim_pattern",
    "villager_trade",
    "villager_type",
];

/// The registry folder of a data pack file: `tags/worldgen/biome` for
/// `data/<namespace>/tags/worldgen/biome/<path>.json`. None for a file vanilla's loaders
/// would pass over: outside a registry folder, or not of the kind the folder holds.
pub fn folder(file: &str) -> Option<&str> {
    let (_, rest) = file.strip_prefix("data/")?.split_once('/')?;
    let depth = match rest.split('/').next()? {
        "tags" if rest.starts_with("tags/worldgen/") => 3,
        "tags" | "worldgen" => 2,
        _ => 1,
    };
    let (end, _) = rest.match_indices('/').nth(depth - 1)?;
    let folder = &rest[..end];
    // The plural names are the ones before 1.21.
    let extension = match folder {
        "function" | "functions" => ".mcfunction",
        "structure" | "structures" => ".nbt",
        _ => ".json",
    };
    rest.ends_with(extension).then_some(folder)
}

/// Whether the game reads the files of `folder` (as [`folder`] names it).
pub fn reads(folder: &str) -> bool {
    CONTENT_KINDS.contains(&folder)
        || MOB_VARIANT_KINDS.contains(&folder)
        || OTHER_KINDS.contains(&folder)
        || overrides::reads_folder(folder)
        // Structure tags are for loot, `/locate` and maps, not the generator.
        || folder == "tags/worldgen/structure"
        || folder
            .strip_prefix("tags/")
            .is_some_and(|registry| TAG_KINDS.contains(&registry))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_by_its_registry_folder() {
        for (file, want) in [
            ("data/a/function/sub/x.mcfunction", Some(("function", true))),
            ("data/a/enchantment/x.json", Some(("enchantment", true))),
            ("data/a/wolf_variant/x.json", Some(("wolf_variant", true))),
            ("data/a/structure/house/x.nbt", Some(("structure", true))),
            (
                "data/a/worldgen/world_preset/x.json",
                Some(("worldgen/world_preset", true)),
            ),
            (
                "data/a/tags/worldgen/structure/x.json",
                Some(("tags/worldgen/structure", true)),
            ),
            (
                "data/a/tags/worldgen/feature/sub/x.json",
                Some(("tags/worldgen/feature", true)),
            ),
            (
                "data/a/tags/worldgen/noise/x.json",
                Some(("tags/worldgen/noise", false)),
            ),
            (
                "data/a/tags/mob_effect/x.json",
                Some(("tags/mob_effect", true)),
            ),
            ("data/a/tags/blocks/x.json", Some(("tags/blocks", false))),
            ("data/a/functions/x.mcfunction", Some(("functions", false))),
            // In no registry folder, or not a file the folder's loader lists.
            ("data/a/worldgen/structure_icons.json", None),
            ("data/a/function/notes.txt", None),
            ("data/a/x.json", None),
            ("pack.mcmeta", None),
            ("assets/a/lang/en_us.json", None),
        ] {
            let got = folder(file).map(|folder| (folder, reads(folder)));
            assert_eq!(got, want, "{file}");
        }
    }
}
