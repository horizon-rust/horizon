//! The converted equipment of one guest. A slot keeps the stack it was converted from; the
//! stack is converted again only when the slot holds a different one, compared in full.

use crate::items::ItemStack;
use horizon_protocol::item::Stack;

/// Equipment slots: hands, armor feet..head, body and saddle.
pub const SLOTS: usize = 8;

/// EquipmentSlot ordinal is its wire slot.
const WIRE_SLOTS: [u8; SLOTS] = [0, 1, 2, 3, 4, 5, 6, 7];

#[derive(Default)]
struct Slot {
    source: Option<ItemStack>,
    converted: Option<Stack>,
}

#[derive(Default)]
pub struct EquipmentCache {
    slots: [Slot; SLOTS],
}

impl EquipmentCache {
    /// Whether `source` differs from the stack slot `index` was last converted from.
    pub fn is_stale(&self, index: usize, source: Option<&ItemStack>) -> bool {
        self.slots[index].source.as_ref() != source
    }

    /// Records the stack slot `index` was converted from, and the conversion.
    pub fn store(&mut self, index: usize, source: Option<ItemStack>, converted: Option<Stack>) {
        self.slots[index] = Slot { source, converted };
    }

    /// `(wire slot, stack)` for each equipment slot that holds an item.
    pub fn equipment(&self) -> Vec<(u8, Option<Stack>)> {
        let mut out = Vec::new();
        self.equipment_into(&mut out);
        out
    }

    /// The equipment slots that hold an item, written over `out` while keeping its allocation.
    pub fn equipment_into(&self, out: &mut Vec<(u8, Option<Stack>)>) {
        let held = self
            .slots
            .iter()
            .filter(|slot| slot.source.is_some())
            .count();
        out.reserve(held.saturating_sub(out.len()));
        let mut len = 0;
        for (&wire, slot) in WIRE_SLOTS.iter().zip(&self.slots) {
            if slot.source.is_none() {
                continue;
            }
            if let Some((old_wire, old_stack)) = out.get_mut(len) {
                *old_wire = wire;
                match (&mut *old_stack, &slot.converted) {
                    (Some(old), Some(new)) => stack_clone_from(old, new),
                    (old, new) => old.clone_from(new),
                }
            } else {
                out.push((wire, slot.converted.clone()));
            }
            len += 1;
        }
        out.truncate(len);
    }
}

fn stack_clone_from(old: &mut Stack, new: &Stack) {
    old.item = new.item;
    old.count = new.count;
    old.wire.clone_from(&new.wire);

    old.added.truncate(new.added.len());
    for (index, (kind, component)) in new.added.iter().enumerate() {
        if let Some((old_kind, old_component)) = old.added.get_mut(index) {
            *old_kind = *kind;
            old_component.clone_from(component);
        } else {
            old.added.push((*kind, component.clone()));
        }
    }

    old.removed.clone_from(&new.removed);
}
