//! Leash interactions and resolution of saved holders.
use horizon_client::mobs::leash::{self, Holder, Pending};
use horizon_core::nbt::Tag;

/// The item context of a leash success (`InteractionResult.Success`): tying
/// held mobs to this one and the holder's detach are `withoutItem`, so item
/// criteria see an empty hand; shears and a new lead keep the used item.
pub enum LeashInteraction {
    WithItem,
    WithoutItem,
}

/// Whether a mob's lead is held by `acting` (`getLeashHolder() == player`).
pub fn held_by_acting_player(
    leash: Option<Holder>,
    leash_player: Option<[i32; 4]>,
    acting: [i32; 4],
) -> bool {
    leash == Some(Holder::Player) && leash_player.is_none_or(|p| p == acting)
}

/// Resolve a `Pending` leash holder loaded from NBT.
pub fn resolve_pending_leash(
    pending: Pending,
    player_uuid: [i32; 4],
    owner_uuid: Option<[i32; 4]>,
    is_guest: impl FnOnce([i32; 4]) -> bool,
    mob_by_uuid: impl FnOnce([i32; 4]) -> Option<u32>,
    boat_by_uuid: impl FnOnce([i32; 4]) -> Option<u32>,
    knot_by_uuid: impl FnOnce([i32; 4]) -> Option<[i32; 3]>,
) -> Option<(Holder, Option<[i32; 4]>)> {
    match pending {
        Pending::Knot(p) => Some((Holder::Knot(p), None)),
        Pending::Uuid(u) if is_guest(u) || owner_uuid == Some(u) => Some((Holder::Player, Some(u))),
        // Old integrated worlds wrote offline_uuid("Player") for every holder.
        // Only that known sentinel can be mapped to the integrated owner; a
        // different level player UUID may belong to somebody else. Old guest
        // leashes lost their real UUID, so this owner recovery is best effort.
        Pending::Uuid(u)
            if u == player_uuid
                && u == horizon_client::lan::playerdata::uuid_ints(
                    horizon_protocol::crypto::offline_uuid("Player"),
                )
                && owner_uuid.is_some() =>
        {
            Some((Holder::Player, owner_uuid))
        }
        // `Leashable.restoreLeashFromSave`: `ServerLevel.getEntity(uuid)`, a
        // leash knot included.
        Pending::Uuid(u) => mob_by_uuid(u)
            .map(|id| (Holder::Mob(id), None))
            .or_else(|| boat_by_uuid(u).map(|id| (Holder::Boat(id), None)))
            .or_else(|| knot_by_uuid(u).map(|p| (Holder::Knot(p), None))),
    }
}

/// Write a mob's `leash` NBT entry into `tag`.
pub fn write_mob_leash_tag(
    tag: &mut Tag,
    holder: Option<Holder>,
    pending: Option<Pending>,
    leash_player: Option<[i32; 4]>,
    level_player_uuid: Option<[i32; 4]>,
    mob_uuid: impl FnOnce(u32) -> [i32; 4],
) {
    let Tag::Compound(map) = tag else { return };
    map.remove(&"leash".into());
    let uuid = match (holder, pending) {
        (Some(Holder::Player), _) => leash_player.or(level_player_uuid).or(Some([0, 0, 0, 1])),
        (Some(Holder::Mob(id) | Holder::Boat(id)), _) => Some(mob_uuid(id)),
        (_, Some(Pending::Uuid(u))) => Some(u),
        _ => None,
    };
    let value = match (holder, pending) {
        (Some(h), _) => leash::to_nbt(h, uuid),
        (None, Some(Pending::Knot(p))) => leash::to_nbt(Holder::Knot(p), None),
        (None, Some(Pending::Uuid(u))) => leash::to_nbt(Holder::Player, Some(u)),
        _ => None,
    };
    if let Some(v) = value {
        map.insert("leash".into(), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use horizon_client::lan::playerdata::uuid_ints;
    use horizon_protocol::crypto::offline_uuid;

    #[test]
    fn player_leash_survives_save_and_reopen_for_owner_and_guest() {
        // Integrated servers initialize `level.player_uuid` to `offline_uuid("Player")`,
        // while the single-player owner joins `hub.guests` under their actual profile UUID.
        let level_player_uuid = uuid_ints(offline_uuid("Player"));
        let owner_uuid = uuid_ints(offline_uuid("Player46606"));
        let guest_uuid = uuid_ints(offline_uuid("Alex"));

        for acting in [owner_uuid, guest_uuid] {
            let mut tag = Tag::Compound(Default::default());
            write_mob_leash_tag(
                &mut tag,
                Some(Holder::Player),
                None,
                Some(acting),
                Some(level_player_uuid),
                |_| [0; 4],
            );
            let pending = leash::pending_from_nbt(tag.get("leash")).expect("saved leash tag");
            assert_eq!(pending, Pending::Uuid(acting));

            let (holder, restored_player) = resolve_pending_leash(
                pending,
                level_player_uuid,
                Some(owner_uuid),
                |u| u == owner_uuid || u == guest_uuid,
                |_| None,
                |_| None,
                |_| None,
            )
            .expect("restored player leash");
            assert_eq!(holder, Holder::Player);
            assert_eq!(restored_player, Some(acting));
            assert!(held_by_acting_player(Some(holder), restored_player, acting));
            let other = if acting == owner_uuid {
                guest_uuid
            } else {
                owner_uuid
            };
            assert!(!held_by_acting_player(Some(holder), restored_player, other));
        }
    }

    #[test]
    fn legacy_singleplayer_uuid_leash_restores_to_integrated_owner() {
        let level_player_uuid = uuid_ints(offline_uuid("Player"));
        let owner_uuid = uuid_ints(offline_uuid("Player46606"));

        let (holder, restored_player) = resolve_pending_leash(
            Pending::Uuid(level_player_uuid),
            level_player_uuid,
            Some(owner_uuid),
            |_| false,
            |_| None,
            |_| None,
            |_| None,
        )
        .expect("restored legacy singleplayer leash");
        assert_eq!(holder, Holder::Player);
        assert_eq!(restored_player, Some(owner_uuid));
        assert!(held_by_acting_player(
            Some(holder),
            restored_player,
            owner_uuid
        ));
    }

    #[test]
    fn an_absent_players_uuid_is_not_reassigned_to_the_owner() {
        let owner = uuid_ints(offline_uuid("LeashOwner"));
        let absent = uuid_ints(offline_uuid("Alex"));
        // Even an imported world's player UUID is not evidence of ownership.
        for level in [uuid_ints(offline_uuid("Player")), absent] {
            assert!(
                resolve_pending_leash(
                    Pending::Uuid(absent),
                    level,
                    Some(owner),
                    |_| false,
                    |_| None,
                    |_| None,
                    |_| None,
                )
                .is_none()
            );
        }
        // An entity with that UUID still resolves as an entity, not the owner.
        assert_eq!(
            resolve_pending_leash(
                Pending::Uuid(absent),
                absent,
                Some(owner),
                |_| false,
                |u| (u == absent).then_some(17),
                |_| None,
                |_| None,
            ),
            Some((Holder::Mob(17), None))
        );
    }

    /// #13113: a leash knot's UUID resolves to the knot's fence post, as
    /// `ServerLevel.getEntity` finds the knot like any entity.
    #[test]
    fn a_leash_knots_uuid_resolves_to_its_post() {
        let knot = [7193, 0, 0, 1];
        let post = [4, 64, 6];
        let player = uuid_ints(offline_uuid("Player"));
        assert_eq!(
            resolve_pending_leash(
                Pending::Uuid(knot),
                player,
                None,
                |_| false,
                |_| None,
                |_| None,
                |u| (u == knot).then_some(post),
            ),
            Some((Holder::Knot(post), None))
        );
        // An entity that holds the UUID wins, as nothing else can share it.
        assert_eq!(
            resolve_pending_leash(
                Pending::Uuid(knot),
                player,
                None,
                |_| false,
                |u| (u == knot).then_some(17),
                |_| None,
                |_| Some(post),
            ),
            Some((Holder::Mob(17), None))
        );
    }

    #[test]
    fn legacy_player_uuid_without_an_integrated_owner_stays_pending() {
        let legacy = uuid_ints(offline_uuid("Player"));
        assert!(
            resolve_pending_leash(
                Pending::Uuid(legacy),
                legacy,
                None,
                |_| false,
                |_| None,
                |_| None,
                |_| None,
            )
            .is_none()
        );
    }
}
