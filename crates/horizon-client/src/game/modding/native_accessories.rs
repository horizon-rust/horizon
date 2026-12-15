//! Accessory slots (Trinkets' `group/slot`): extra player equipment slots that mods' items go in,
//! such as a ring (`hand/ring`) or a hat worn over the helmet (`head/hat`). A slot exists when
//! an item tag `trinkets:<group>/<slot>` is loaded (the tag lists what may go there, as Trinkets'
//! data does), one stack per slot. The stacks are kept in the player's file as Trinkets keeps
//! them, `cardinal_components."trinkets:trinkets".<group>.<slot>.Items` (a list, one compound per
//! index, `{}` for an empty one), so a 1.20 Fabric player carries over and a save stays readable
//! there. Worn stacks drop on death unless `keep_inventory` is on (`DropRule.DEFAULT`).
use super::{Game, native_server::PlayerRead};
use horizon_client::items::{ItemStack, Items};
use horizon_core::nbt::{Compound, Tag};
use horizon_items::item_nbt::{item_from_nbt, item_to_nbt};
use mod_api::{Hand, PlayerDataRefusal, PlayerRef};

/// Cardinal Components' compound in the player's file.
const COMPONENTS: &str = "cardinal_components";
/// Trinkets' component in it.
const TRINKETS: &str = "trinkets:trinkets";
/// The tag namespace that names slots.
const TAG_NAMESPACE: &str = "trinkets:";
/// The most stacks one slot keeps (Trinkets' `amount` is a small number; this bounds a mod's index).
pub(in crate::game) const MAX_PER_SLOT: u32 = 16;

/// `group/slot` with both parts non-empty and nothing else.
fn well_formed(slot: &str) -> bool {
    matches!(slot.split_once('/'), Some((g, s)) if !g.is_empty() && !s.is_empty() && !s.contains('/'))
}

/// The slots the loaded item tags declare (`trinkets:<group>/<slot>`), sorted by name.
pub(in crate::game) fn declared_slots(items: &Items) -> Vec<String> {
    let mut slots: Vec<String> = items
        .item_tags
        .keys()
        .filter_map(|tag| tag.strip_prefix(TAG_NAMESPACE))
        .filter(|slot| well_formed(slot))
        .map(str::to_string)
        .collect();
    slots.sort();
    slots
}

/// The declared slots `item` may go in (`TrinketSlots.canInsert`'s tag test), in [`declared_slots`] order.
pub(in crate::game) fn slots_for(items: &Items, item: &str) -> Vec<String> {
    declared_slots(items)
        .into_iter()
        .filter(|slot| items.item_in_tag(&format!("{TAG_NAMESPACE}{slot}"), item))
        .collect()
}

/// The Trinkets compound in a player's saved data.
fn trinkets(saved: Option<&Tag>) -> Option<&Tag> {
    saved?.get(COMPONENTS)?.get(TRINKETS)
}

/// Slot `slot`'s stacks by index; empty entries are `None`.
fn slot_stacks(saved: Option<&Tag>, slot: &str) -> Vec<Option<ItemStack>> {
    let Some((group, name)) = slot.split_once('/') else {
        return Vec::new();
    };
    match trinkets(saved).and_then(|t| t.get(group)).and_then(|g| g.get(name)).and_then(|s| s.get("Items")) {
        Some(Tag::List(items)) => items.iter().map(|it| item_from_nbt(it).filter(|s| s.count > 0)).collect(),
        _ => Vec::new(),
    }
}

/// Every saved slot name (`group/slot`), whatever is in it.
fn saved_slots(saved: Option<&Tag>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Tag::Compound(groups)) = trinkets(saved) {
        for (group, slots) in groups.iter() {
            if let Tag::Compound(slots) = slots {
                for name in slots.keys() {
                    let slot = format!("{}/{}", group.to_string_lossy(), name.to_string_lossy());
                    if well_formed(&slot) {
                        out.push(slot);
                    }
                }
            }
        }
    }
    out.sort();
    out
}

/// Every non-empty stack worn: slot, index, stack; by slot name, then index.
pub(in crate::game) fn worn(saved: Option<&Tag>) -> Vec<(String, u32, ItemStack)> {
    let mut out = Vec::new();
    for slot in saved_slots(saved) {
        for (i, stack) in slot_stacks(saved, &slot).into_iter().enumerate() {
            if let Some(stack) = stack {
                out.push((slot.clone(), i as u32, stack));
            }
        }
    }
    out
}

/// [`worn`] grouped by slot, in the same order.
fn by_slot(worn: Vec<(String, u32, ItemStack)>) -> Vec<(String, Vec<(u32, ItemStack)>)> {
    let mut out: Vec<(String, Vec<(u32, ItemStack)>)> = Vec::new();
    for (slot, index, stack) in worn {
        match out.last_mut() {
            Some((last, stacks)) if *last == slot => stacks.push((index, stack)),
            _ => out.push((slot, vec![(index, stack)])),
        }
    }
    out
}

/// The compound at `key` in `map`, made (or replacing a non-compound) when missing.
fn child<'a>(map: &'a mut Compound, key: &str) -> &'a mut Compound {
    let entry = map.entry(key.into()).or_insert_with(|| Tag::Compound(Compound::new()));
    if !matches!(entry, Tag::Compound(_)) {
        *entry = Tag::Compound(Compound::new());
    }
    let Tag::Compound(c) = entry else { unreachable!() };
    c
}

/// Puts `stack` (None empties it) at `index` of `slot` and gives back what was there. The list
/// grows with empty entries up to `index`; Trinkets' `Metadata` is kept, or written empty.
pub(in crate::game) fn put(saved: &mut Option<Tag>, slot: &str, index: u32, stack: Option<ItemStack>) -> Option<ItemStack> {
    let (group, name) = slot.split_once('/')?;
    let before = slot_stacks(saved.as_ref(), slot).get(index as usize).cloned().flatten();
    if before.is_none() && stack.is_none() {
        return None;
    }
    if !matches!(saved, Some(Tag::Compound(_))) {
        *saved = Some(Tag::Compound(Compound::new()));
    }
    let Some(Tag::Compound(root)) = saved else { return before };
    let entry = child(child(child(child(root, COMPONENTS), TRINKETS), group), name);
    if !matches!(entry.get(&"Items".into()), Some(Tag::List(_))) {
        entry.insert("Items".into(), Tag::List(Vec::new()));
    }
    if entry.get(&"Metadata".into()).is_none() {
        entry.insert("Metadata".into(), Tag::Compound(Compound::new()));
    }
    if let Some(Tag::List(items)) = entry.get_mut(&"Items".into()) {
        while items.len() <= index as usize {
            items.push(Tag::Compound(Compound::new()));
        }
        items[index as usize] = match stack {
            Some(stack) => item_to_nbt(&stack),
            None => Tag::Compound(Compound::new()),
        };
    }
    before
}

/// Takes every worn stack out (a death's drop), leaving the slots empty.
fn take_all(saved: &mut Option<Tag>) -> Vec<ItemStack> {
    let worn = worn(saved.as_ref());
    for (slot, index, _) in &worn {
        put(saved, slot, *index, None);
    }
    worn.into_iter().map(|(_, _, stack)| stack).collect()
}

/// Each slot open to a player: the declared ones and any their file still holds, with how many
/// stacks it takes (one, or as many as the file holds).
fn open_slots(items: &Items, saved: Option<&Tag>) -> Vec<(String, u32)> {
    let mut slots = declared_slots(items);
    for slot in saved_slots(saved) {
        if !slots.contains(&slot) {
            slots.push(slot);
        }
    }
    slots.sort();
    slots
        .into_iter()
        .map(|slot| {
            let n = slot_stacks(saved, &slot).len().clamp(1, MAX_PER_SLOT as usize) as u32;
            (slot, n)
        })
        .collect()
}

impl Game<'_> {
    /// The acting (dying) player's worn accessories, taken out for `Player.dropEquipment`.
    pub(in crate::game) fn take_worn_accessories(&mut self) -> Vec<ItemStack> {
        take_all(&mut self.level.player_extra)
    }

    /// The player's saved compound: the level's in their turn, else their record's.
    fn accessory_saved(&self, player: PlayerRef) -> Option<Option<&Tag>> {
        if self.remote.is_some() {
            return None;
        }
        Some(match self.player_handle_read(player)? {
            PlayerRead::Acting { .. } => self.level.player_extra.as_ref(),
            PlayerRead::Guest(g) => g.saved.as_ref(),
        })
    }

    /// `TrinketComponent.getInventory`: the player's accessory slots and their sizes.
    pub(super) fn player_accessory_slots(&self, player: PlayerRef) -> Option<Vec<(String, u32)>> {
        let saved = self.accessory_saved(player)?;
        Some(open_slots(self.items(), saved))
    }

    /// `TrinketComponent.getAllEquipped`: every stack the player wears, by slot, then index.
    pub(super) fn player_accessories(&self, player: PlayerRef) -> Option<Vec<(String, Vec<(u32, ItemStack)>)>> {
        Some(by_slot(worn(self.accessory_saved(player)?)))
    }

    /// `TrinketInventory.setStack`, in the player's turn: `stack` (None empties it) at `index` of
    /// `slot`; what was there comes back.
    pub(super) fn player_set_accessory(
        &mut self,
        player: PlayerRef,
        slot: String,
        index: u32,
        stack: Option<ItemStack>,
    ) -> Result<Option<ItemStack>, PlayerDataRefusal> {
        self.player_write_gate(player)?;
        if !well_formed(&slot) || index >= MAX_PER_SLOT {
            return Err(PlayerDataRefusal::SlotOutOfRange { slot: index, last: MAX_PER_SLOT - 1 });
        }
        let stack = stack.filter(|s| s.count > 0 && &*s.item != "minecraft:air");
        let mut before = None;
        let ran = self.native_as_player_handle(player, |game| {
            game.journal_player(player.uuid());
            before = put(&mut game.level.player_extra, &slot, index, stack);
        });
        if ran { Ok(before) } else { Err(PlayerDataRefusal::Stale) }
    }

    /// `TrinketItem.equipItem`: the stack in `hand` goes whole into the first empty slot that
    /// takes its item (by the `trinkets:<group>/<slot>` tags, in slot name order) and the hand is
    /// emptied. The slot it went to, or None when no slot takes it or all are full.
    pub(super) fn player_equip_accessory(
        &mut self,
        player: PlayerRef,
        hand: Hand,
    ) -> Result<Option<String>, PlayerDataRefusal> {
        self.player_write_gate(player)?;
        let mut done = None;
        let ran = self.native_as_player_handle(player, |game| {
            let held = match hand {
                Hand::Off => game.offhand.clone(),
                _ => game.inventory.get(game.selected).cloned().flatten(),
            };
            let Some(stack) = held.filter(|s| s.count > 0) else { return };
            let slots = slots_for(game.items(), &stack.item);
            let saved = game.level.player_extra.as_ref();
            let Some(slot) = slots
                .into_iter()
                .find(|slot| slot_stacks(saved, slot).first().is_none_or(Option::is_none))
            else {
                return;
            };
            game.journal_player(player.uuid());
            put(&mut game.level.player_extra, &slot, 0, Some(stack));
            match hand {
                Hand::Off => game.offhand = None,
                _ => {
                    let i = game.selected;
                    if let Some(cell) = game.inventory.get_mut(i) {
                        *cell = None;
                    }
                }
            }
            game.after_commit(super::transactions::After::ProvenanceModWrite(player.uuid()));
            done = Some(slot);
        });
        if ran { Ok(done) } else { Err(PlayerDataRefusal::Stale) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    fn stack(id: &str) -> ItemStack {
        ItemStack::new(id, 1)
    }

    fn items() -> Items {
        let mut tags: HashMap<String, HashSet<String>> = HashMap::new();
        tags.insert("trinkets:hand/ring".into(), ["candlelight:gold_ring".to_string()].into());
        tags.insert("trinkets:head/hat".into(), ["beachparty:sunglasses".to_string()].into());
        tags.insert("trinkets:head/face".into(), ["beachparty:sunglasses".to_string()].into());
        tags.insert("trinkets:bad".into(), HashSet::new());
        tags.insert("minecraft:logs".into(), HashSet::new());
        Items::for_tests(tags)
    }

    #[test]
    fn slots_come_from_trinkets_tags() {
        let items = items();
        assert_eq!(declared_slots(&items), ["hand/ring", "head/face", "head/hat"]);
        assert_eq!(slots_for(&items, "beachparty:sunglasses"), ["head/face", "head/hat"]);
        assert!(slots_for(&items, "minecraft:stone").is_empty());
    }

    #[test]
    fn put_read_and_take_in_trinkets_layout() {
        let mut saved = Some(Tag::Compound(Compound::new()));
        assert_eq!(put(&mut saved, "hand/ring", 0, Some(stack("candlelight:gold_ring"))), None);
        let items = saved.as_ref().unwrap().get(COMPONENTS).unwrap().get(TRINKETS).unwrap().get("hand").unwrap().get("ring").unwrap();
        assert!(matches!(items.get("Items"), Some(Tag::List(l)) if l.len() == 1));
        assert!(matches!(items.get("Metadata"), Some(Tag::Compound(_))));
        let worn = worn(saved.as_ref());
        assert_eq!(worn.len(), 1);
        assert_eq!((worn[0].0.as_str(), worn[0].1, &*worn[0].2.item), ("hand/ring", 0, "candlelight:gold_ring"));
        // replacing gives the old one back
        let old = put(&mut saved, "hand/ring", 0, Some(stack("minecraft:diamond")));
        assert_eq!(old.map(|s| s.item.to_string()).as_deref(), Some("candlelight:gold_ring"));
        // a later index pads with empty entries
        put(&mut saved, "head/hat", 2, Some(stack("beachparty:sunglasses")));
        assert_eq!(slot_stacks(saved.as_ref(), "head/hat").len(), 3);
        let grouped = by_slot(super::worn(saved.as_ref()));
        assert_eq!(grouped.iter().map(|(s, v)| (s.as_str(), v.len())).collect::<Vec<_>>(), [("hand/ring", 1), ("head/hat", 1)]);
        let dropped = take_all(&mut saved);
        assert_eq!(dropped.len(), 2);
        assert!(super::worn(saved.as_ref()).is_empty());
    }

    #[test]
    fn a_1_20_trinkets_compound_reads() {
        // 1.20.1 Fabric: `Count` and `tag`, air for an empty slot, `Metadata` beside `Items`.
        let entry = |id: &str, count: i8| Tag::compound(vec![("id", Tag::String(id.into())), ("Count", Tag::Byte(count))]);
        let ring = Tag::compound(vec![("Items", Tag::List(vec![entry("candlelight:gold_ring", 1)])), ("Metadata", Tag::Compound(Compound::new()))]);
        let glove = Tag::compound(vec![("Items", Tag::List(vec![entry("minecraft:air", 0)])), ("Metadata", Tag::Compound(Compound::new()))]);
        let hand = Tag::compound(vec![("ring", ring), ("glove", glove)]);
        let saved = Some(Tag::compound(vec![(COMPONENTS, Tag::compound(vec![(TRINKETS, Tag::compound(vec![("hand", hand)]))]))]));
        let worn = worn(saved.as_ref());
        assert_eq!(worn.len(), 1);
        assert_eq!(&*worn[0].2.item, "candlelight:gold_ring");
        let open = open_slots(&items(), saved.as_ref());
        assert!(open.contains(&("hand/glove".to_string(), 1)));
        assert!(open.contains(&("head/hat".to_string(), 1)));
    }

    #[test]
    fn emptying_an_empty_slot_writes_nothing() {
        let mut saved = None;
        assert_eq!(put(&mut saved, "hand/ring", 0, None), None);
        assert!(saved.is_none());
        assert!(!well_formed("ring"));
        assert!(!well_formed("a/b/c"));
        assert!(well_formed("legs/belt"));
    }
}
