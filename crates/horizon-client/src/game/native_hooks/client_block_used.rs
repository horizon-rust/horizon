use super::*;

impl Game<'_> {
    /// A right click on a block was taken: `state` is the block's state from before the use.
    /// Client-side.
    pub(in crate::game) fn native_client_block_used(
        &mut self,
        pos: [i32; 3],
        state: BlockStateId,
        hand: Hand,
        item: &str,
    ) {
        self.fire_client_block_used(pos, state, hand, item);
    }
}

/// Level event 9100: a taken right click changed the block at `pos` (data: its state from before).
/// Sent to the other players, so every client can draw what `client_block_used` hears on the clicking
/// one.
pub(in crate::game) const BLOCK_USED_EVENT: i32 = 9100;
/// Level event 9101: a player fed an animal at `pos` (data: the item's place in the item registry).
pub(in crate::game) const ANIMAL_FED_EVENT: i32 = 9101;
/// The source of a level event the host's own player caused: no guest has this id, so none is left out,
/// and the host's game knows it already heard it.
const HOST_ACTOR: horizon_world::level::LevelEventPlayer =
    horizon_world::level::LevelEventPlayer(u128::MAX);

impl Game<'_> {
    /// A right click on a block was taken and the block now differs from `before`: tell the other
    /// players (and, when a guest clicked, this game's own player). Nothing when nobody is hosted.
    pub(in crate::game) fn share_block_use(&mut self, pos: [i32; 3], before: BlockStateId) {
        if self.lan.is_none() && self.lan_acting_uuid.is_none() {
            return;
        }
        if self.world.block(pos[0], pos[1], pos[2]) == before {
            return;
        }
        let Ok(data) = i32::try_from(before.0) else {
            return;
        };
        let source = self
            .lan_acting_uuid
            .map_or(HOST_ACTOR, horizon_world::level::LevelEventPlayer);
        self.level_event_from(Some(source), BLOCK_USED_EVENT, pos, data);
    }

    /// The animal `mob` entered love mode from the held item: tell every player. Nothing without a
    /// held item, or when no mod listens here and nobody is hosted.
    pub(in crate::game) fn share_animal_fed(&mut self, mob: u32) {
        if self.lan.is_none() && !mod_api::__private::listened(mod_api::HookId::ClientAnimalFed) {
            return;
        }
        let Some(item) = self.held().map(|s| s.item.to_string()) else {
            return;
        };
        let Some(index) = self
            .res
            .items()
            .registry_order
            .iter()
            .position(|i| **i == *item)
            .and_then(|i| i32::try_from(i).ok())
        else {
            return;
        };
        let Some(at) = self.mobs.iter().find(|m| m.id == mob).map(|m| {
            [
                m.position.x.floor() as i32,
                m.position.y.floor() as i32,
                m.position.z.floor() as i32,
            ]
        }) else {
            return;
        };
        self.level_event_from(None, ANIMAL_FED_EVENT, at, index);
    }

    /// A level event 9100 or 9101 reached this game: tell the mods.
    pub(in crate::game) fn hear_shared_event(
        &mut self,
        id: i32,
        pos: [i32; 3],
        data: i32,
        source: Option<horizon_world::level::LevelEventPlayer>,
    ) {
        match id {
            BLOCK_USED_EVENT => {
                // The host's own click told its mods itself.
                if source != Some(HOST_ACTOR)
                    && mod_api::__private::listened(mod_api::HookId::ClientBlockUsed)
                    && let Ok(state) = u32::try_from(data)
                {
                    self.native_client_block_used(pos, BlockStateId(state), Hand::Main, "");
                }
            }
            ANIMAL_FED_EVENT => {
                if !mod_api::__private::listened(mod_api::HookId::ClientAnimalFed) {
                    return;
                }
                let Some(item) = usize::try_from(data)
                    .ok()
                    .and_then(|i| self.res.items().registry_order.get(i))
                    .map(|i| i.to_string())
                else {
                    return;
                };
                let centre = [
                    f64::from(pos[0]) + 0.5,
                    f64::from(pos[1]) + 0.5,
                    f64::from(pos[2]) + 0.5,
                ];
                let mob = self
                    .mobs
                    .iter()
                    .filter(|m| m.alive() && !m.removed)
                    .map(|m| {
                        let d = [m.position.x - centre[0], m.position.y - centre[1], m.position.z - centre[2]];
                        (m.id, d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
                    })
                    .filter(|(_, d)| *d <= 4.0)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map_or(0, |(id, _)| id);
                self.native_client_animal_fed(mob, &item);
            }
            _ => {}
        }
    }
}
