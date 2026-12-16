//! Whole stacks for server mods: one given to a player as `/give` gives it
//! (`player_give_stack`), and one read from SNBT as a saved item is (`item_from_snbt`) or
//! written back to it (`item_to_snbt`).
use super::Game;
use horizon_client::{items::ItemStack, lan::playerdata};
use horizon_core::nbt::Tag;
use mod_api::{PlayerDataRefusal, PlayerRef};

/// The most SNBT text `item_from_snbt` reads: `NbtAccounter`'s default quota, 2 MiB.
const MAX_SNBT_BYTES: usize = 2 * 1024 * 1024;

impl Game<'_> {
    /// `GiveCommand.giveItem` for one stack: `Inventory.add`, the rest thrown for the player
    /// alone to pick up, in the player's turn.
    pub(super) fn player_give_stack(
        &mut self,
        player: PlayerRef,
        stack: ItemStack,
    ) -> Result<(), PlayerDataRefusal> {
        self.player_write_gate(player)?;
        let owner = Some(playerdata::uuid_ints(player.uuid()));
        let mut fits = true;
        let ran = self.native_as_player_handle(player, |game| {
            if stack.has_provenance() && game.inventory.iter().take(36).all(Option::is_some) {
                fits = false;
                return;
            }
            game.give_acting_stack(stack, owner, Some(horizon_core::provenance::Actor::Mod));
            game.after_commit(super::transactions::After::ProvenanceModWrite(
                player.uuid(),
            ));
            // containerMenu.broadcastChanges: InventoryChangeTrigger.
            if game.player.is_some() {
                game.after_commit(super::transactions::After::InventoryTrigger(player.uuid()));
            }
        });
        if !ran {
            return Err(PlayerDataRefusal::Stale);
        }
        if !fits {
            // A tracked stack needs one empty slot. Keep it with the caller
            // if the inventory cannot accept it intact.
            return Err(mod_api::StackWriteError::Unavailable.into());
        }
        Ok(())
    }

    /// `ItemStack.CODEC` reading the compound `snbt` stands for (`TagParser`): only that
    /// compound and whitespace. At most 2 MiB and 512 levels: vanilla's SNBT parser has
    /// neither limit (deep text ends in a stack overflow); they are this API's bound so
    /// mod-supplied text cannot overflow the parser.
    pub(super) fn item_from_snbt(&self, snbt: &str) -> Option<ItemStack> {
        self.item_from_saved(&read_snbt(snbt)?)
    }

    /// The stack `tag` saves, of an item this world has.
    fn item_from_saved(&self, tag: &Tag) -> Option<ItemStack> {
        // `ItemStack.CODEC`'s `count` is 1 to 99 and is refused outside it: a stack read here
        // is never a different count from the one written.
        if let Some(count) = tag.get("count")
            && horizon_client_core::nbt_value::number(Some(count))
                .is_none_or(|n| !(1..=99).contains(&n))
        {
            return None;
        }
        let stack = horizon_items::item_nbt::item_from_nbt(tag)?;
        self.items().get(&stack.item).is_some().then_some(stack)
    }

    /// `ItemStack.CODEC` writing `stack` as a saved item, as SNBT (`Tag.toString`): the
    /// compound `item_from_snbt` reads back to the same stack. None for what the codec does
    /// not write or this world cannot read back: air, an item this world does not have, a
    /// count outside 1 to 99, and components the text cannot carry: a number SNBT has no
    /// literal for (an infinity, NaN, negative zero), or more than `item_from_snbt`'s limits.
    pub(super) fn item_to_snbt(&self, stack: &ItemStack) -> Option<String> {
        if &*stack.item == "minecraft:air"
            || !(1..=99).contains(&stack.count)
            || self.items().get(&stack.item).is_none()
        {
            return None;
        }
        let tag = horizon_items::item_nbt::item_to_nbt_with_items(stack, self.items());
        let snbt = horizon_client::snbt::to_snbt(&tag);
        (read_snbt(&snbt)? == tag && self.item_from_saved(&tag).is_some()).then_some(snbt)
    }

    /// Encode an optional stack as vanilla `ItemStack.OPTIONAL_CODEC` JSON over `JsonOps`.
    pub(super) fn item_to_json(
        &self,
        stack: Option<&ItemStack>,
    ) -> Result<String, mod_api::ItemJsonError> {
        if self.player.is_none() && self.options.execution_role.is_client() {
            return Err(mod_api::ItemJsonError::Unavailable);
        }
        horizon_items::item_nbt::item_to_json_with(stack, Some(self.items()))
            .map_err(map_item_json_error)
    }

    /// Decode an optional stack from vanilla `ItemStack.OPTIONAL_CODEC` JSON over `JsonOps`,
    /// validating item and component registrations against the active registries.
    pub(super) fn item_from_json(
        &self,
        json: &str,
    ) -> Result<Option<ItemStack>, mod_api::ItemJsonError> {
        if self.player.is_none() && self.options.execution_role.is_client() {
            return Err(mod_api::ItemJsonError::Unavailable);
        }
        let items = self.items();
        let ui_persistent = &self.ui.registries.persistent_components;
        let item_persistent = &items.component_registry.persistent_components;
        let has_registry = !ui_persistent.is_empty() || !item_persistent.is_empty();
        horizon_items::item_nbt::item_from_json_with(json, Some(items), |id| {
            if !has_registry {
                return true;
            }
            ui_persistent.iter().any(|entry| entry == id)
                || item_persistent.iter().any(|entry| entry == id)
                || horizon_protocol::item::custom::entries().any(|(_, name)| name == id)
        })
        .map_err(map_item_json_error)
    }
}

/// The one tag `snbt` stands for, with only whitespace after it, within this API's limits.
fn read_snbt(snbt: &str) -> Option<Tag> {
    if snbt.len() > MAX_SNBT_BYTES {
        return None;
    }
    let (tag, end) = horizon_core::nbt::parse_snbt(snbt).ok()?;
    snbt.as_bytes()[end..]
        .iter()
        .all(u8::is_ascii_whitespace)
        .then_some(tag)
}

fn map_item_json_error(err: horizon_items::item_nbt::ItemJsonCodecError) -> mod_api::ItemJsonError {
    match err {
        horizon_items::item_nbt::ItemJsonCodecError::InvalidJson { reason } => {
            mod_api::ItemJsonError::InvalidJson { reason }
        }
        horizon_items::item_nbt::ItemJsonCodecError::InvalidField { field, reason } => {
            mod_api::ItemJsonError::InvalidField { field, reason }
        }
        horizon_items::item_nbt::ItemJsonCodecError::InvalidValue { reason } => {
            mod_api::ItemJsonError::InvalidValue { reason }
        }
    }
}
