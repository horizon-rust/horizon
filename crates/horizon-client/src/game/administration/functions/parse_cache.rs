//! A parse cache for the command lines functions run again and again.
//!
//! A datapack clock runs the same few hundred function lines every tick. `Dispatcher::parse`
//! walks the command tree and reads every argument again each time, so a pack that ticks a lot of
//! functions spent about a millisecond of each tick parsing text it had parsed the tick before.
//!
//! A parse is a function of the line, the command tree and what the tree's arguments check
//! against ([`Registries`]). The cache is keyed on all three:
//!
//! - the tree by identity: it holds the `Arc` of the tree it parsed with, and a different tree
//!   (mods registered a command, the rules changed) empties it;
//! - the permission level by one map per level (a requirement reads it);
//! - the registries by [`registry_shape`], a hash of the sizes of every list a parse validates an
//!   argument against, checked on each call, and by an explicit [`ParseCache::clear`] where the
//!   game rebuilds them (`/reload`, a world opening, the registry syncs): a reload that swaps an
//!   id for another of the same count is caught there.
//!
//! The lists a parse never reads (players, scoreboard objectives, teams, tracked holders, boss
//! bars, storages, schedules, selected entity, hit block: completions only) are not part of the
//! key; they change every tick and would empty the cache for nothing.
//!
//! Only a line that parses and ends on a command is stored. The map is bounded: macro lines are
//! different text per call, so it empties itself past [`MAX_ENTRIES`] lines per level.
use crate::fast_hash::FxHashMap;
use horizon_client::command::{Dispatcher, ParseResults};
use horizon_client_core::registries::Registries;
use std::hash::Hasher;
use std::sync::Arc;

/// Lines kept per permission level before the cache starts over.
const MAX_ENTRIES: usize = 16_384;
const LEVELS: usize = 5;

#[derive(Default)]
pub(in crate::game) struct ParseCache {
    tree: Option<Arc<Dispatcher>>,
    shape: u64,
    lines: [FxHashMap<Box<str>, Arc<ParseResults>>; LEVELS],
    /// Parses answered from the cache and parses made, for the tests.
    hits: u64,
    misses: u64,
}

impl ParseCache {
    /// Forget every line: the registries or the tree were rebuilt.
    pub(in crate::game) fn clear(&mut self) {
        self.tree = None;
        for lines in &mut self.lines {
            lines.clear();
        }
    }
    /// What `tree.parse(line, registries)` returns, from the cache when this exact parse was made
    /// before and nothing it reads has changed since.
    pub(in crate::game) fn parse(
        &mut self,
        tree: &Arc<Dispatcher>,
        line: &str,
        registries: &Registries,
    ) -> Arc<ParseResults> {
        let shape = registry_shape(registries);
        if shape != self.shape || !self.tree.as_ref().is_some_and(|t| Arc::ptr_eq(t, tree)) {
            self.clear();
            self.tree = Some(Arc::clone(tree));
            self.shape = shape;
        }
        let level = usize::from(registries.permission).min(LEVELS - 1);
        if let Some(found) = self.lines[level].get(line) {
            self.hits += 1;
            return Arc::clone(found);
        }
        self.misses += 1;
        let parsed = Arc::new(tree.parse(line, registries));
        if parsed.executable().is_ok() {
            let lines = &mut self.lines[level];
            if lines.len() >= MAX_ENTRIES {
                lines.clear();
            }
            lines.insert(line.into(), Arc::clone(&parsed));
        }
        parsed
    }
    #[cfg(test)]
    pub(in crate::game) fn counts(&self) -> (u64, u64) {
        (self.hits, self.misses)
    }
}

/// A hash of the sizes of everything a parse validates an argument against. A list that changes
/// content without changing size is the `/reload` and registry-sync paths' [`ParseCache::clear`].
fn registry_shape(r: &Registries) -> u64 {
    let mut h = crate::fast_hash::FxHasher::default();
    let mut n = |len: usize| h.write_usize(len);
    for list in [
        &r.items,
        &r.item_tags,
        &r.block_tags,
        &r.summonable,
        &r.entity_types,
        &r.effects,
        &r.enchantments,
        &r.structures,
        &r.biomes,
        &r.dimensions,
        &r.clocks,
        &r.timelines,
        &r.time_markers,
        &r.advancements,
        &r.functions,
        &r.function_tags,
        &r.predicates,
        &r.item_modifiers,
        &r.recipes,
        &r.sounds,
        &r.damage_types,
        &r.attributes,
        &r.loot_tables,
        &r.templates,
        &r.datapacks_enabled,
        &r.datapacks_disabled,
        &r.persistent_components,
        &r.learnable_recipes,
    ] {
        n(list.len());
    }
    n(r.game_rules.len());
    n(r.blocks.len());
    n(r.block_entities.len());
    n(r.block_tag_members.len());
    n(r.advancement_criteria.len());
    n(r.clock_time_markers.len());
    n(r.selector_tokens.len());
    n(usize::from(r.inline_feature.is_some()));
    n(r.by_registry.len());
    for ids in r.by_registry.values() {
        n(ids.ids.len());
        n(ids.tags.len());
    }
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> Arc<Dispatcher> {
        Arc::new(horizon_client::command::vanilla::game_dispatcher().clone())
    }
    fn registries() -> Registries {
        let mut r = Registries::default();
        r.permission = 4;
        r.items = vec!["minecraft:stone".into()];
        r
    }

    #[test]
    fn a_repeated_line_is_parsed_once_and_gives_the_same_parse() {
        let (tree, reg) = (tree(), registries());
        let mut cache = ParseCache::default();
        let line = "scoreboard players add #x obj 1";
        let first = cache.parse(&tree, line, &reg);
        let second = cache.parse(&tree, line, &reg);
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(cache.counts(), (1, 1));
        let fresh = tree.parse(line, &reg);
        assert_eq!(first.input, fresh.input);
        assert_eq!(first.cursor, fresh.cursor);
        assert_eq!(first.executable().unwrap().1, fresh.executable().unwrap().1);
        assert_eq!(
            format!("{:?}", first.context),
            format!("{:?}", fresh.context)
        );
    }

    #[test]
    fn a_line_that_does_not_parse_is_never_kept() {
        let (tree, reg) = (tree(), registries());
        let mut cache = ParseCache::default();
        for _ in 0..3 {
            assert!(cache.parse(&tree, "nosuchcommand 1", &reg).executable().is_err());
        }
        assert_eq!(cache.counts(), (0, 3));
    }

    #[test]
    fn a_registry_change_a_new_tree_or_a_clear_starts_over() {
        let (tree, mut reg) = (tree(), registries());
        let mut cache = ParseCache::default();
        let line = "say hi";
        cache.parse(&tree, line, &reg);
        cache.parse(&tree, line, &reg);
        assert_eq!(cache.counts(), (1, 1));
        // A list a parse validates against changed size: parse again.
        reg.items.push("minecraft:dirt".into());
        cache.parse(&tree, line, &reg);
        assert_eq!(cache.counts(), (1, 2));
        // The same size with other ids is the reload paths clear.
        reg.items[0] = "minecraft:sand".into();
        cache.clear();
        cache.parse(&tree, line, &reg);
        assert_eq!(cache.counts(), (1, 3));
        // A tree the mods rebuilt is another tree even when equal.
        let other = Arc::new((*tree).clone());
        cache.parse(&other, line, &reg);
        assert_eq!(cache.counts(), (1, 4));
        // Lists that only completions read do not empty it.
        reg.players.push("Alice".into());
        reg.objectives.push("obj".into());
        reg.bossbars.push("minecraft:b".into());
        cache.parse(&other, line, &reg);
        assert_eq!(cache.counts(), (2, 4));
    }

    #[test]
    fn each_permission_level_has_its_own_parse() {
        let (tree, mut reg) = (tree(), registries());
        let mut cache = ParseCache::default();
        let line = "gamemode creative";
        reg.permission = 4;
        assert!(cache.parse(&tree, line, &reg).executable().is_ok());
        reg.permission = 0;
        // A player without permission is refused, as an uncached parse refuses it.
        let refused = cache.parse(&tree, line, &reg);
        assert_eq!(
            refused.executable().is_ok(),
            tree.parse(line, &reg).executable().is_ok()
        );
        reg.permission = 4;
        assert!(cache.parse(&tree, line, &reg).executable().is_ok());
        assert_eq!(cache.counts().0, 1);
    }

    #[test]
    fn the_cache_is_bounded() {
        let (tree, reg) = (tree(), registries());
        let mut cache = ParseCache::default();
        for n in 0..(MAX_ENTRIES + 10) {
            cache.parse(&tree, &format!("say {n}"), &reg);
        }
        assert!(cache.lines.iter().all(|l| l.len() <= MAX_ENTRIES));
    }
}
