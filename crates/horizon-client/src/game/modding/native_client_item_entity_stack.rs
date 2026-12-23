//! The stack of a dropped item a client sees (`ClientHost::client_item_entity_stack`): read from
//! the entity data the server sent this client, the same data the item is drawn from.
use super::{Game, api_values::TryIntoApi};
use horizon_protocol::{entity_data::Value, item::Stack};
use mod_api::{EntityRef, ItemStack};

/// `ItemEntity.DATA_ITEM`.
const DATA_ITEM: u8 = 8;

/// The wire stack a dropped item's entity data holds; `None` for another kind of entity, or
/// before the server sent one (the default, an empty stack, is left out).
fn dropped_item_stack(kind: &str, data: Option<&[(u8, i32, Value)]>) -> Option<Option<Stack>> {
    if kind != "minecraft:item" {
        return None;
    }
    data.into_iter()
        .flatten()
        .find_map(|(index, _, value)| match value {
            Value::Item(stack) if *index == DATA_ITEM => Some(stack.clone()),
            _ => None,
        })
}

impl Game<'_> {
    /// `ItemEntity.getItem` as this client holds it; `None` for a stale handle, an entity this
    /// client is not shown, another kind of entity, an empty stack, or one it cannot read.
    pub(super) fn client_item_entity_stack(&self, entity: EntityRef) -> Option<ItemStack> {
        let (kind, _) = self.native_client_tracked(entity)?;
        let id = super::entity_id_to_wire(entity.id());
        let data = self.remote.as_ref()?.entity_mirror.data(id);
        let stack = dropped_item_stack(kind, data)?;
        self.to_stack(&stack)?.try_into_api().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dropped_item_reads_the_stack_the_server_sent() {
        let data = [
            (0, 0, Value::Byte(0)),
            (8, 7, Value::Item(Some(Stack::new(1, 5)))),
        ];
        let stack = dropped_item_stack("minecraft:item", Some(&data)).unwrap();
        assert_eq!(stack.map(|s| s.count), Some(5));
    }

    #[test]
    fn no_item_data_sent_reads_nothing() {
        let data = [(0, 0, Value::Byte(0))];
        assert!(dropped_item_stack("minecraft:item", Some(&data)).is_none());
        assert!(dropped_item_stack("minecraft:item", None).is_none());
    }

    #[test]
    fn another_kind_of_entity_has_no_item_stack() {
        let data = [(8, 7, Value::Item(Some(Stack::new(1, 5))))];
        assert!(dropped_item_stack("minecraft:snowball", Some(&data)).is_none());
    }
}
