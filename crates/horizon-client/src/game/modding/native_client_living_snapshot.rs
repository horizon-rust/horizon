//! The client living snapshot for native client mods
//! (`ClientHost::client_living_snapshot`, #27043): a read-only value for the
//! local player or a tracked living entity, filled only from the state this
//! client already holds for rendering. It is deliberately not a `LivingRef`:
//! that handle carries writes, so on a client it still resolves only the
//! local player, and this read hands out no handle at all.
use super::Game;
use super::api_values::TryIntoApi;
use super::commands::Target;
use super::native_living_effects::{active_effect, mob_effect};
use mod_api::{ClientLivingSnapshot, EntityRef, EquipmentSlot, ItemStack, LivingRef};

/// The eight equipment slots as the API's stacks, in `EquipmentSlot` order.
/// `None` for the whole array when a held stack cannot be converted, rather
/// than reporting that slot empty.
fn snapshot_equipment(
    stacks: [Option<horizon_client::items::ItemStack>; 8],
) -> Option<[Option<ItemStack>; 8]> {
    let mut out: [Option<ItemStack>; 8] = Default::default();
    for (slot, stack) in stacks.into_iter().enumerate() {
        out[slot] = match stack {
            Some(stack) => Some(stack.try_into_api().ok()?),
            None => None,
        };
    }
    Some(out)
}

impl Game<'_> {
    /// A read-only snapshot of the living entity `entity` as this client
    /// holds it: the local player, or an entity the server tracks to this
    /// window. `None` for a stale handle, an untracked or non-living entity
    /// (a dragon part included), or outside a client world. Each field is
    /// filled only from client-held state; unknown or not applicable reads
    /// `None` in the snapshot, never a seeded default.
    pub(super) fn client_living_snapshot(
        &self,
        entity: EntityRef,
    ) -> Option<ClientLivingSnapshot> {
        if !self.native_window() {
            return None;
        }
        let kind = self.entity_kind(entity);
        let mut snapshot = ClientLivingSnapshot::new(entity, kind);
        match self.native_client_entity_target(entity)? {
            Target::Player => {
                let living = LivingRef::new(entity);
                snapshot.health = Some(self.player.as_ref()?.health.health());
                snapshot.max_health = self.living_max_health(living);
                snapshot.absorption = Some(self.player.as_ref()?.health.absorption());
                snapshot.alive = snapshot.health.map(|health| health > 0.0);
                snapshot.baby = Some(false);
                snapshot.equipment = snapshot_equipment(std::array::from_fn(|slot| {
                    self.living_equipment(living, EquipmentSlot::ALL[slot])
                }));
                // The local player's list is the client's own copy of what
                // the server sent it, so an empty list is known-none.
                snapshot.effects = Some(
                    self.potions
                        .effects
                        .list
                        .iter()
                        .map(active_effect)
                        .collect(),
                );
            }
            Target::Mob(id) => {
                let mob = self.mobs.iter().find(|m| m.id == id && !m.removed)?;
                // Absorption is never synced for tracked mobs (seeded 0.0, no update path), so it stays unknown.
                if mob.health_synced {
                    snapshot.health = Some(mob.health);
                    snapshot.alive = Some(mob.health > 0.0);
                }
                if !mob.data_synced {
                    return Some(snapshot);
                }
                // The server leaves out what is at its default, so from here
                // on a value it did not send is that default.
                snapshot.max_health = Some(mob.attrs.max_health);
                snapshot.baby = if &*mob.kind.id == "minecraft:player" {
                    Some(false)
                } else if horizon_client::mobs::species::can_be_a_baby(mob.species()) {
                    Some(mob.is_baby())
                } else {
                    None
                };
                if mob.is_tamable() {
                    snapshot.tamed = Some(mob.extra.tame);
                }
                if mob.is_tamable_animal() {
                    snapshot.sitting = Some(mob.extra.sitting_pose);
                }
                let equipment = mob.equipment_stacks();
                snapshot.equipment =
                    snapshot_equipment(std::array::from_fn(|slot| equipment[slot].clone()));
                // A tracked entity's effects reach this client only in some
                // cases (the server sends them to its riders), so a held
                // list is reported and an empty one is unknown, not none.
                if !mob.extra.effects.is_empty() {
                    snapshot.effects = Some(
                        mob.extra
                            .effects
                            .iter()
                            .map(|effect| mob_effect(mob, effect))
                            .collect(),
                    );
                }
            }
            Target::Stand(id) => {
                let stand = self.armor_stands.iter().find(|a| a.id == id)?;
                // An armor stand's health is a seeded field the client is
                // not sent, so health, maximum and absorption stay unknown;
                // its equipment is synced and its presence is its life.
                snapshot.alive = Some(true);
                snapshot.equipment = snapshot_equipment(std::array::from_fn(|slot| {
                    stand.equipment.get(slot).cloned()
                }));
            }
            Target::Dragon(id) => {
                let dragon = self.dragon.as_ref().filter(|d| d.id == id)?;
                // The dragon's health and equipment are not client-held
                // living state here; only that it lives is known.
                snapshot.alive = Some(dragon.alive());
            }
            _ => return None,
        }
        Some(snapshot)
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_entity_refs::tests::with_client_game;
    use horizon_client::motion::PlayerMotion;
    use horizon_core::geometry::Vec3;
    use horizon_protocol::{
        connection::Pipe,
        entity_data::Value,
        packets::play::{self, AddEntity, Clientbound as C},
    };
    use mod_api::{ClientLivingSnapshot, EntityRef, WorldEpoch};

    #[test]
    #[ignore = "daily"]
    fn a_client_reads_a_tracked_living_snapshot_without_widening_living() {
        with_client_game(|game| {
            let (client, _server) = Pipe::pair();
            game.connect_local(client, "LivingSnapshotTest").unwrap();
            let remote = game.remote.as_mut().unwrap();
            remote.logged_in = true;
            remote.entity_id = 7;
            let registries = remote.builtin.clone();
            let kinds = registries.get("minecraft:entity_type").unwrap();
            let speed = registries
                .get("minecraft:mob_effect")
                .unwrap()
                .id("minecraft:speed")
                .unwrap();
            game.title = None;
            game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
            let add = |game: &mut super::super::Game<'_>, id: i32, kind: &str| {
                game.handle_packet(C::AddEntity(AddEntity {
                    id,
                    uuid: id as u128,
                    kind: kinds.id(kind).unwrap(),
                    position: [0.0, 64.0, 0.0],
                    velocity: [0.0; 3],
                    pitch: 0,
                    yaw: 0,
                    head_yaw: 0,
                    data: 0,
                }))
                .unwrap();
            };

            let sync_health = |game: &mut super::super::Game<'_>, id: i32, health: f32| {
                game.handle_packet(C::SetEntityData(play::SetEntityData {
                    id,
                    values: vec![(9, 3, Value::Float(health))],
                }))
                .unwrap();
            };

            // Before the server's entity data arrives nothing is known: the
            // type's defaults are not reported as the wolf's own.
            add(game, 31, "minecraft:wolf");
            let wolf = game.entity(31).unwrap();
            assert_eq!(
                game.client_living_snapshot(wolf),
                Some(ClientLivingSnapshot::new(wolf, game.entity_kind(wolf)))
            );

            // A tracked wolf with synced state: every field the client holds
            // is Some, effects are unknown until sent, and LivingRef still
            // does not resolve for it on a client.
            sync_health(game, 31, 12.5);
            {
                let mob = game.mobs.iter_mut().find(|m| m.id == 31).unwrap();
                mob.absorption = 2.0;
                mob.attrs.max_health = 24.0;
                mob.extra.tame = true;
                mob.extra.sitting_pose = true;
                mob.extra.age = -100;
                assert!(mob.set_equipment_stack(
                    0,
                    Some(horizon_client::items::ItemStack::new("minecraft:bone", 1)),
                ));
            }
            assert!(game.living(wolf).is_none(), "no LivingRef widening");
            let snapshot = game.client_living_snapshot(wolf).unwrap();
            assert_eq!(snapshot.entity, wolf);
            assert_eq!(snapshot.kind.unwrap().id(game), "minecraft:wolf");
            assert_eq!(snapshot.health, Some(12.5));
            assert_eq!(snapshot.max_health, Some(24.0));
            assert_eq!(snapshot.absorption, None); // absorption is never synced for tracked mobs
            assert_eq!(snapshot.alive, Some(true));
            assert_eq!(snapshot.baby, Some(true));
            assert_eq!(snapshot.tamed, Some(true));
            assert_eq!(snapshot.sitting, Some(true));
            let equipment = snapshot.equipment.unwrap();
            assert!(equipment[0].is_some(), "the held bone is read");
            assert!(equipment[1].is_none(), "a known empty slot stays None inside Some");
            assert_eq!(snapshot.effects, None, "never sent is unknown, not none");

            // Once the server sends effect state, the held list is reported.
            game.handle_packet(C::UpdateMobEffect(play::UpdateMobEffect {
                id: 31,
                effect: speed,
                amplifier: 1,
                duration: 600,
                flags: 2,
            }))
            .unwrap();
            let effects = game.client_living_snapshot(wolf).unwrap().effects.unwrap();
            assert_eq!(effects.len(), 1);
            assert_eq!((effects[0].duration, effects[0].amplifier), (600, 1));

            // A dying creeper: synced zero health is Some, and the questions
            // that do not apply to its kind are None.
            add(game, 32, "minecraft:creeper");
            sync_health(game, 32, 0.0);
            let creeper = game.entity(32).unwrap();
            let snapshot = game.client_living_snapshot(creeper).unwrap();
            assert_eq!(snapshot.health, Some(0.0));
            assert_eq!(snapshot.alive, Some(false));
            assert_eq!(snapshot.baby, None);
            assert_eq!(snapshot.tamed, None);
            assert_eq!(snapshot.sitting, None);
            assert_eq!(snapshot.effects, None);
            assert!(snapshot.equipment.unwrap().iter().all(Option::is_none));

            // An armor stand: equipment and life are known, health is not
            // seeded into the snapshot.
            add(game, 33, "minecraft:armor_stand");
            let stand = game.entity(33).unwrap();
            let snapshot = game.client_living_snapshot(stand).unwrap();
            assert_eq!(snapshot.alive, Some(true));
            assert_eq!(snapshot.health, None);
            assert_eq!(snapshot.max_health, None);
            assert_eq!(snapshot.absorption, None);
            assert_eq!(snapshot.baby, None);
            assert_eq!(snapshot.effects, None);
            assert!(snapshot.equipment.is_some());

            // Non-living, stale and untracked handles answer None.
            add(game, 34, "minecraft:text_display");
            let display = game.entity(34).unwrap();
            assert_eq!(game.client_living_snapshot(display), None);
            let stale = EntityRef::new(WorldEpoch::new(wolf.epoch().get() + 1), 31);
            assert_eq!(game.client_living_snapshot(stale), None);
            let untracked = EntityRef::new(wolf.epoch(), 99);
            assert_eq!(game.client_living_snapshot(untracked), None);

            // The local player resolves through the same read, with a known
            // empty effect list, and keeps its LivingRef.
            let me = game.entity(7).unwrap();
            assert!(game.living(me).is_some());
            let snapshot = game.client_living_snapshot(me).unwrap();
            assert_eq!(snapshot.kind.unwrap().id(game), "minecraft:player");
            assert_eq!(snapshot.baby, Some(false));
            assert_eq!(snapshot.tamed, None);
            assert_eq!(snapshot.sitting, None);
            assert_eq!(snapshot.effects, Some(Vec::new()));
            assert!(snapshot.equipment.is_some());
            assert!(snapshot.health.is_some());
        });
    }
}
