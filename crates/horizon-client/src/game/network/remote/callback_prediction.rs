//! What a client mod's interaction callback predicts (`ClientHost::predict_block`,
//! `predict_block_entity_data`, `predict_inventory_slot`), and how the server's word settles it.
//! Blocks go through the click's own prediction (`predict_blocks`); this file keeps what vanilla's
//! `BlockStatePredictionHandler` does not: block entity data and inventory slots.
use super::*;
use horizon_core::position::BlockPos;
use horizon_mod_runtime::attachments::Attachments;
use horizon_protocol::{attachment_sync::Message, packets::play::BlockEntityData};
use mod_api::PredictionError;
use std::result::Result;

/// The off hand's slot, the last one a prediction names (`Inventory.SLOT_OFFHAND`).
const LAST_SLOT: u32 = 40;
/// The ticks past a round trip a use over time waits for the server's stack.
const TICK_USE_GRACE: u64 = 10;
/// The server's updates of one block entity kept while a prediction stands. Past it the two
/// oldest become one.
const HELD_UPDATES: usize = 64;

/// The callback running now: what it may predict.
#[derive(Clone, Copy, Debug)]
struct Scope {
    /// The click's sequence, `None` in a use over time.
    sequence: Option<i32>,
}

/// When a slot stops waiting for the server's stack.
#[derive(Clone, Copy, Debug)]
enum Settles {
    /// With the acknowledgement of this sequence.
    Ack(i32),
    /// At this client tick.
    Tick(u64),
}

#[derive(Debug)]
struct SlotPrediction {
    settles: Settles,
    /// The stack the server has there, as far as this client was told.
    verified: Option<ItemStack>,
    predicted: Option<ItemStack>,
}

/// A block entity at a position a callback changed.
#[derive(Debug)]
pub(super) struct DataPrediction {
    sequence: i32,
    /// The block as it was.
    state: BlockStateId,
    /// Its block entity and that one's identity, `None` for a position without one.
    before: Option<(BlockEntity, Option<u64>)>,
    /// The entity's synced attachments, with what the server sent since: another block's
    /// prediction takes them from the client's copy.
    attachments: Option<Attachments>,
    /// Whether another block was predicted here, which made a new entity or none.
    swapped: bool,
    /// Whether data was predicted, not the block alone.
    edited: bool,
    /// The server's updates since, in order.
    held: std::collections::VecDeque<BlockEntityData>,
}

#[derive(Default)]
pub(in crate::game) struct CallbackPredictions {
    scope: Option<Scope>,
    pub(super) data: HashMap<[i32; 3], DataPrediction>,
    slots: std::collections::BTreeMap<u32, SlotPrediction>,
}

impl CallbackPredictions {
    /// The columns whose block entities the server sent anew or took away: their copies are the
    /// server's own now.
    pub(in crate::game) fn forget_columns(&mut self, gone: impl Fn((i32, i32)) -> bool) {
        self.data.retain(|&[x, _, z], _| !gone((x >> 4, z >> 4)));
    }
}

/// The player inventory slot a menu's screen slot `internal` is (`Inventory`'s numbers).
pub(super) fn player_slot(internal: usize) -> Option<u32> {
    Some(match internal {
        0..36 => internal as u32,
        // Head first.
        560..564 => 39 - (internal as u32 - 560),
        564 => LAST_SLOT,
        _ => return None,
    })
}

impl Game<'_> {
    /// Runs `callback`, a client interaction hook of the local player's, with predictions allowed
    /// under the click's `sequence` (`None`: a use over time, inventory slots alone).
    pub(in crate::game) fn predicting<R>(
        &mut self,
        sequence: Option<i32>,
        callback: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.in_prediction_scope(Some(Scope { sequence }), callback)
    }

    fn in_prediction_scope<R>(
        &mut self,
        scope: Option<Scope>,
        run: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let Some(r) = self.remote.as_mut() else {
            return run(self);
        };
        let outer = std::mem::replace(&mut r.callback_predictions.scope, scope);
        let out = run(self);
        // Disconnected meanwhile: the predictions went with the connection.
        if let Some(r) = self.remote.as_mut() {
            r.callback_predictions.scope = outer;
        }
        out
    }

    fn prediction_scope(&self) -> Result<Scope, PredictionError> {
        self.remote
            .as_ref()
            .filter(|_| self.player.is_some())
            .and_then(|r| r.callback_predictions.scope)
            .ok_or(PredictionError::OutsideUse)
    }

    /// The sequence of the click asked about, where the client has a block at `pos`.
    fn block_prediction_scope(&self, pos: [i32; 3]) -> Result<i32, PredictionError> {
        let sequence = self
            .prediction_scope()?
            .sequence
            .ok_or(PredictionError::NoSequence)?;
        if !self.world.is_loaded_at(pos[0], pos[1], pos[2]) {
            return Err(PredictionError::Unloaded { pos });
        }
        Ok(sequence)
    }

    /// `ClientHost::predict_block`: `Level.setBlock(pos, state, UPDATE_ALL)` on this client's
    /// level inside the click's `startPrediction`.
    pub(in crate::game) fn predict_block(
        &mut self,
        pos: [i32; 3],
        state: BlockStateId,
    ) -> Result<(), PredictionError> {
        let sequence = self.block_prediction_scope(pos)?;
        if !horizon_client::chunk::known_block_state(state.0) {
            return Err(PredictionError::UnknownState);
        }
        let changes = self.with_level(|b, level, live| {
            let mut preview = DryLevel::new(level);
            b.set_block_dry(
                &mut preview,
                live,
                &mut horizon_world::level::Ticks::default(),
                BlockPos::new(pos[0], pos[1], pos[2]),
                state,
                horizon_world::level::flags::UPDATE_ALL,
            );
            preview.into_changes()
        });
        // A block already so changes nothing, yet what an earlier click predicted there waits for
        // this one's answer now.
        if let Some(r) = self.remote.as_mut()
            && let Some(earlier) = r.predictions.get_mut(&pos)
        {
            earlier.sequence = sequence;
            if let Some(kept) = r.callback_predictions.data.get_mut(&pos) {
                kept.sequence = sequence;
            }
        }
        for &(at, state) in &changes {
            let at = [at.x, at.y, at.z];
            self.keep_block_entity(at, sequence);
            let other = self.res.facts().get(state).name != self.block_name(at);
            if let Some(kept) = self.data_prediction(at) {
                kept.swapped |= other;
            }
        }
        // A block change's listeners are no part of the use.
        self.in_prediction_scope(None, |g| g.predict_blocks(&changes, sequence));
        Ok(())
    }

    /// `ClientHost::predict_block_entity_data`.
    pub(in crate::game) fn predict_block_entity_data(
        &mut self,
        pos: [i32; 3],
        data: mod_api::Compound,
    ) -> Result<(), PredictionError> {
        let sequence = self.block_prediction_scope(pos)?;
        let key = (pos[0], pos[1], pos[2]);
        if !matches!(
            self.world.block_entities.get(&key),
            Some(BlockEntity::Mod(_))
        ) {
            return Err(PredictionError::NoBlockEntity { pos });
        }
        self.keep_block_entity(pos, sequence);
        if let Some(kept) = self.data_prediction(pos) {
            kept.edited = true;
        }
        if let Some(BlockEntity::Mod(entity)) = self.world.block_entities.get_mut(&key) {
            entity.merge_update_tag(&data);
        }
        self.world.mark_block_dirty(pos[0], pos[1], pos[2]);
        Ok(())
    }

    fn data_prediction(&mut self, pos: [i32; 3]) -> Option<&mut DataPrediction> {
        self.remote
            .as_mut()?
            .callback_predictions
            .data
            .get_mut(&pos)
    }

    /// Remembers the block entity at `pos` before its first prediction; a later one only moves
    /// the acknowledgement it waits for, as `retainKnownServerState` does.
    fn keep_block_entity(&mut self, pos: [i32; 3], sequence: i32) {
        if let Some(kept) = self.data_prediction(pos) {
            kept.sequence = sequence;
            return;
        }
        let key = (pos[0], pos[1], pos[2]);
        let state = self.world.block(pos[0], pos[1], pos[2]);
        let entities = &self.world.block_entities;
        let before = (entities.get(&key).cloned()).map(|e| (e, entities.generation(&key)));
        if let Some(r) = self.remote.as_mut() {
            let attachments = r.attachments.get(&Holder::BlockEntity(pos));
            let kept = DataPrediction {
                sequence,
                state,
                before,
                attachments: attachments.map(|map| Attachments::clone(map)),
                swapped: false,
                edited: false,
                held: Default::default(),
            };
            r.callback_predictions.data.insert(pos, kept);
        }
    }

    /// The server's `message` for the attachments of a block entity a prediction may bring back.
    pub(in crate::game) fn keep_attachment_sync(&mut self, message: &Message) {
        let Holder::BlockEntity(pos) = message.holder else {
            return;
        };
        let Some(kept) = self.data_prediction(pos) else {
            return;
        };
        let map = kept.attachments.get_or_insert_default();
        if message.replace {
            *map = Attachments::default();
        }
        for change in &message.changes {
            map.apply_sync(change.clone());
        }
    }

    /// The server's `packet` for a block entity, kept while a prediction there waits. Gives it
    /// back when none does.
    pub(super) fn hold_block_entity_data(
        &mut self,
        packet: BlockEntityData,
    ) -> Option<BlockEntityData> {
        let types = self
            .remote
            .as_ref()?
            .builtin
            .get("minecraft:block_entity_type");
        let of_mod = (types.and_then(|t| t.name(packet.kind)))
            .is_some_and(|name| !name.starts_with("minecraft:"));
        let Some(kept) = self.data_prediction(packet.pos) else {
            return Some(packet);
        };
        kept.held.push_back(packet);
        if kept.held.len() > HELD_UPDATES
            && let Some(oldest) = kept.held.pop_front()
            && let Some(next) = kept.held.front_mut()
            // A vanilla update carries all of its entity's fields, a mod's the changed ones.
            && of_mod
            && next.kind == oldest.kind
            && let Tag::Compound(older) = oldest.tag
        {
            match &mut next.tag {
                Tag::Compound(fields) => {
                    for (name, value) in older {
                        if fields.get(&name).is_none() {
                            fields.insert(name, value);
                        }
                    }
                }
                none => *none = Tag::Compound(older),
            }
        }
        None
    }

    /// The server put `state` at `pos`: another block's entity is a new one, so nothing of the old
    /// one comes back when the prediction there ends.
    pub(super) fn server_replaced_block_entity(&mut self, pos: [i32; 3], state: BlockStateId) {
        let Some(old) = self.data_prediction(pos).map(|kept| kept.state) else {
            return;
        };
        let name = |game: &Self, state| game.res.facts().get(state).name.clone();
        let new = name(self, state);
        if name(self, old) == new {
            return;
        }
        // With no block predicted, the server's shows at once with its own entity.
        let waits = (self.remote.as_ref()).is_some_and(|r| r.predictions.contains_key(&pos));
        if !waits {
            if let Some(r) = self.remote.as_mut() {
                r.callback_predictions.data.remove(&pos);
            }
            return;
        }
        let shown = self.block_name(pos) == new;
        let generation = self
            .world
            .block_entities
            .generation(&(pos[0], pos[1], pos[2]));
        let before = self
            .new_block_entity_for_state(state)
            .map(|entity| (entity, generation));
        if let Some(kept) = self.data_prediction(pos) {
            kept.state = state;
            kept.before = before;
            kept.attachments = Some(Attachments::default());
            kept.swapped = !shown;
            kept.held.clear();
        }
    }

    /// The player drops from `slot`, one or `all`: the server takes as much from its own stack, so
    /// a prediction there goes on from both.
    pub(super) fn drop_from_predicted_slot(&mut self, slot: usize, all: bool) {
        let Some(live) = self.inventory.get(slot).cloned() else {
            return;
        };
        if let Some(r) = self.remote.as_mut()
            && let Some(kept) = r.callback_predictions.slots.get_mut(&(slot as u32))
            && kept.predicted == live
        {
            for stack in [&mut kept.verified, &mut kept.predicted] {
                horizon_client::items::take_held_drop(stack, all, false);
            }
        }
    }

    /// `BlockStatePredictionHandler.endPredictionsUpTo` for what callbacks predicted, once the
    /// blocks are the server's.
    pub(super) fn end_callback_predictions(&mut self, sequence: i32) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let settled: Vec<_> = r
            .callback_predictions
            .data
            .extract_if(|_, kept| kept.sequence <= sequence)
            .collect();
        for (pos, kept) in settled {
            self.settle_block_entity(pos, kept);
        }
        self.settle_slots(|settles| matches!(settles, Settles::Ack(at) if at <= sequence));
    }

    /// Puts the server's blocks and block entities back where a callback predicted them and
    /// `leaves` says so, their updates in order, before the server's word takes or replaces
    /// them. Gives the positions; clicks still wait there for their answers.
    pub(in crate::game) fn settle_callback_blocks(
        &mut self,
        leaves: impl Fn([i32; 3]) -> bool,
    ) -> Vec<[i32; 3]> {
        let Some(r) = self.remote.as_mut() else {
            return Vec::new();
        };
        let settled: Vec<_> = r
            .callback_predictions
            .data
            .extract_if(|&pos, _| leaves(pos))
            .map(|(pos, kept)| (pos, kept, r.predictions.get(&pos).map(|p| p.state)))
            .collect();
        for &(pos, _, state) in &settled {
            if let Some(state) = state
                && self.world.block(pos[0], pos[1], pos[2]).0 as i32 != state
            {
                self.set_block(pos, state, false);
            }
        }
        let at = settled.iter().map(|&(pos, ..)| pos).collect();
        for (pos, kept, _) in settled {
            self.settle_block_entity(pos, kept);
        }
        at
    }

    /// The server sent the column of `blocks` anew: clicks waiting there go back to its blocks.
    pub(in crate::game) fn predictions_follow_column(&mut self, blocks: &[[i32; 3]]) {
        for &pos in blocks {
            let state = self.world.block(pos[0], pos[1], pos[2]);
            if let Some(waiting) = (self.remote.as_mut()).and_then(|r| r.predictions.get_mut(&pos))
            {
                waiting.state = state.0 as i32;
            }
        }
    }

    fn settle_block_entity(&mut self, pos: [i32; 3], kept: DataPrediction) {
        let key = (pos[0], pos[1], pos[2]);
        let state = self.world.block(pos[0], pos[1], pos[2]);
        // The entity of another block now is that block's own.
        let same_block = self.res.facts().get(kept.state).name == self.block_name(pos);
        let entities = &mut self.world.block_entities;
        let changed = match kept.before {
            // Its own block came back with a new entity, or with none.
            Some((entity, _)) if same_block && kept.swapped => {
                entities.replace(key, entity);
                if let (Some(map), Some(r)) = (kept.attachments, self.remote.as_mut()) {
                    let holder = Holder::BlockEntity(pos);
                    let live = r.attachments.entry(holder).or_default();
                    // One bound to the entity of the prediction, which is gone.
                    live.unbind_index();
                    live.replace_contents(map);
                    self.bind_remote_attachment(holder);
                }
                true
            }
            // The same entity all along, unless the server put another there.
            Some((entity, identity)) if same_block => {
                let own = kept.edited && entities.generation(&key) == identity;
                if own {
                    entities.insert(key, entity);
                }
                own
            }
            // The prediction made it for a state the server refused.
            None if state == kept.state => {
                self.forget_block_entity_attachments(key);
                self.world.block_entities.remove(&key).is_some()
            }
            // Placed by this prediction and kept by the server: what the mod guessed of its data
            // goes, and the server's follows.
            _ if kept.edited => {
                match self.new_block_entity_for_state(state) {
                    Some(entity) => self.world.block_entities.insert(key, entity),
                    None => self.world.block_entities.remove(&key),
                };
                true
            }
            _ => false,
        };
        if changed {
            self.world.mark_block_dirty(pos[0], pos[1], pos[2]);
        }
        for packet in kept.held {
            self.remote_block_entity_packet(packet);
        }
    }

    /// `ClientHost::predict_inventory_slot`.
    pub(in crate::game) fn predict_inventory_slot(
        &mut self,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PredictionError> {
        let scope = self.prediction_scope()?;
        if slot > LAST_SLOT {
            return Err(PredictionError::SlotOutOfRange {
                slot,
                last: LAST_SLOT,
            });
        }
        let stack = stack.filter(|s| s.count > 0);
        let settles = match scope.sequence {
            Some(sequence) => Settles::Ack(sequence),
            None => {
                let round_trip = self.own_latency().unwrap_or(0).max(0) as u64;
                Settles::Tick(self.ticks + TICK_USE_GRACE + round_trip.div_ceil(50))
            }
        };
        let live = self.player_slot_stack(slot).clone();
        if let Some(r) = self.remote.as_mut() {
            let slots = &mut r.callback_predictions.slots;
            let verified = match slots.remove(&slot) {
                Some(kept) if kept.predicted == live => kept.verified,
                _ => live,
            };
            slots.insert(
                slot,
                SlotPrediction {
                    settles,
                    verified,
                    predicted: stack.clone(),
                },
            );
        }
        self.write_player_slot(slot, stack);
        Ok(())
    }

    fn player_slot_stack(&mut self, slot: u32) -> &mut Option<ItemStack> {
        match slot {
            0..36 => &mut self.inventory[slot as usize],
            36..40 => &mut self.armor[(39 - slot) as usize],
            _ => &mut self.offhand,
        }
    }

    /// Writes a slot as the server's word is written: creative mode does not send it back.
    fn write_player_slot(&mut self, slot: u32, stack: Option<ItemStack>) {
        let before = self.creative_stacks();
        *self.player_slot_stack(slot) = stack;
        self.remote_synced_since(&before);
    }

    /// The server's `stack` for `slot`: true when a prediction there still stands and keeps it.
    /// A change the player made since ends the prediction. So does the stack predicted in a use over
    /// time; a click's waits for its acknowledgement, as an earlier click's update can match too.
    pub(super) fn hold_slot(&mut self, slot: u32, stack: &Option<ItemStack>) -> bool {
        let live = self.player_slot_stack(slot).clone();
        let Some(r) = self.remote.as_mut() else {
            return false;
        };
        let slots = &mut r.callback_predictions.slots;
        let Some(kept) = slots.get_mut(&slot) else {
            return false;
        };
        let caught_up = matches!(kept.settles, Settles::Tick(_)) && kept.predicted == *stack;
        if kept.predicted != live || caught_up {
            slots.remove(&slot);
            return false;
        }
        kept.verified = stack.clone();
        // The update still answers the hand's swap or use, whose stack the mod already showed.
        match slot {
            0..36 => self.remote_hand_slot_set(slot as usize, false),
            LAST_SLOT => self.remote_hand_slot_set(super::super::shield::OFFHAND_SLOT, false),
            _ => {}
        }
        true
    }

    /// The uses over time whose wait ran out.
    pub(super) fn tick_callback_predictions(&mut self) {
        let now = self.ticks;
        self.settle_slots(|settles| matches!(settles, Settles::Tick(at) if at <= now));
    }

    /// Puts the server's stack in each slot whose wait `ends`, unless something else changed it.
    fn settle_slots(&mut self, ends: impl Fn(Settles) -> bool) {
        let Some(r) = self.remote.as_mut() else {
            return;
        };
        let settled: Vec<_> = r
            .callback_predictions
            .slots
            .extract_if(.., |_, kept| ends(kept.settles))
            .collect();
        for (slot, kept) in settled {
            if *self.player_slot_stack(slot) != kept.predicted || kept.predicted == kept.verified {
                continue;
            }
            self.write_player_slot(slot, kept.verified);
        }
    }

    /// Another level or a new player: no acknowledgement of the old one's clicks counts.
    pub(super) fn drop_callback_predictions(&mut self) {
        self.settle_slots(|_| true);
        if let Some(r) = self.remote.as_mut() {
            r.callback_predictions.data.clear();
        }
    }
}
