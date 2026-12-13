use super::*;
use mod_api::Spawner;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// `BaseSpawner.isNearPlayer`: whether a monster spawner (`Spawner::Block` or
    /// `Spawner::Minecart`) is active this tick in `dimension`. `active` starts as
    /// vanilla's proximity answer; a mod may flip it on both server and client.
    pub(in crate::game) fn native_spawner_active(
        &self,
        dimension: &str,
        spawner: Spawner,
        active: &mut bool,
    ) {
        self.fire_spawner_active(dimension, spawner, active);
    }

    /// Asks `spawner_active` for the monster spawner at `key` (or spawner minecart
    /// `cart`), starting from vanilla's `near` answer. Cheap early-out when no
    /// listener is registered.
    pub(in crate::game) fn spawner_active(&self, key: Pos, cart: Option<u32>, near: bool) -> bool {
        if !mod_api::__private::listened(mod_api::HookId::SpawnerActive) {
            return near;
        }
        let spawner = match cart {
            Some(id) => {
                let Some(epoch) = self.native_lifecycle.epoch() else {
                    return near;
                };
                Spawner::Minecart {
                    entity: EntityRef::new(epoch, id),
                }
            }
            None => Spawner::Block {
                pos: mod_api::BlockPos::new(key.0, key.1, key.2),
            },
        };
        let mut active = near;
        self.native_spawner_active(self.dim.id(), spawner, &mut active);
        active
    }
}
