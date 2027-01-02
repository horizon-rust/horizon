//! A client that never says it has loaded (`ServerboundPlayerLoadedPacket`): `hasClientLoaded` is false for its first
//! 60 ticks (`ServerGamePacketListenerImpl.tickClientLoadTimeout`), in which nothing hurts it (`ServerPlayer.isInvulnerableTo`).
//! After them everything reaches it as any other player. Needs prepared resources (`HORIZON_TEST_RESOURCES`).
use crate::game::creatures::SpawnSite;
use crate::game::lan_mobs::view_tests::{game_of, rec};
use crate::game::*;
use horizon_client::first_person::Hand;
use horizon_client::items::ItemStack;
use horizon_client::mobs::Who;
use horizon_client::projectiles::{Projectile, ProjectileKind};
use horizon_core::geometry::Vec3;

const FIGHTER: u32 = 2;
const SILENT: u32 = 3;
/// `SILENT`'s feet.
const AT: Vec3 = Vec3 {
    x: 6.5,
    y: 100.0,
    z: 8.5,
};

/// `then` in a game whose guest `SILENT` joined `ticks` ago and hasn't said it loaded.
fn silent_for<R>(ticks: u32, then: impl FnOnce(&mut Game<'_>) -> R) -> R {
    let mut resources = None;
    let guests = [(FIGHTER, "Fighter", 4.5), (SILENT, "Silent", AT.x)];
    let (mut game, _received) = game_of(&mut resources, &guests);
    rec(&mut game, SILENT, |g| {
        (g.loaded, g.load_timeout) = (false, 60);
    });
    for _ in 0..ticks {
        game.level_pass.packets_drained = false;
        game.tick_lan_packets();
        game.tick_guests();
    }
    rec(&mut game, FIGHTER, |g| g.on_ground = true);
    then(&mut game)
}

fn health(game: &Game<'_>) -> f32 {
    let g = game.lan.as_ref().unwrap().hub.guest(SILENT).unwrap();
    g.motion.as_ref().unwrap().health.health()
}

/// `hit` hurts the silent player once the 60 ticks are over, and not before.
fn hurts_from_tick_60(hit: impl Fn(&mut Game<'_>)) {
    for (ticks, hurt) in [(59, false), (60, true)] {
        let (before, after) = silent_for(ticks, |game| {
            let before = health(game);
            hit(game);
            (before, health(game))
        });
        assert_eq!(after < before, hurt, "{ticks} ticks: {before} to {after}");
    }
}

/// The fighter's projectile, a tick away from the silent player.
fn shoot(game: &mut Game<'_>, kind: ProjectileKind) {
    let from = Vec3::new(AT.x - 1.0, AT.y + 1.0, AT.z);
    let mut shot = Projectile::new(kind, from, Some(Who::Player));
    shot.id = 900;
    shot.guest = Some(FIGHTER);
    shot.velocity = Vec3::new(1.5, 0.0, 0.0);
    game.tickets.add_ender_pearl((0, 0));
    game.update_chunk_tickets();
    game.creatures.projectiles.push(shot);
    game.tick_projectiles_now().unwrap();
}

#[test]
#[ignore = "daily"]
fn an_arrow_hurts_a_player_who_never_says_they_loaded() {
    hurts_from_tick_60(|game| {
        let arrow = ProjectileKind::Arrow {
            base_damage: 2.0,
            critical: false,
            effect: None,
        };
        shoot(game, arrow);
    });
}

#[test]
#[ignore = "daily"]
fn a_wind_charge_hurts_a_player_who_never_says_they_loaded() {
    hurts_from_tick_60(|game| shoot(game, ProjectileKind::WindCharge));
}

#[test]
#[ignore = "daily"]
fn a_wind_burst_pushes_a_player_who_never_says_they_loaded() {
    silent_for(60, |game| {
        let center = [AT.x - 0.5, AT.y + 0.2, AT.z];
        assert!(game.wind_reach_guests(center, 1.2).contains(&SILENT));
    });
}

#[test]
#[ignore = "daily"]
fn a_sweep_hurts_a_player_who_never_says_they_loaded() {
    hurts_from_tick_60(|game| {
        let beside = [AT.x, AT.y, AT.z - 1.0];
        let cow = game
            .spawn_mob("minecraft:cow", beside, true, SpawnSite::Raw)
            .unwrap();
        rec(game, FIGHTER, |g| {
            g.inventory[g.selected] = Some(ItemStack::new("minecraft:iron_sword", 1));
        });
        game.as_guest(FIGHTER, |g| g.attack_ticks = 40).unwrap();
        let fighter = game.guest_index(FIGHTER).unwrap();
        assert!(game.guest_attack(FIGHTER, fighter, cow as i32).unwrap());
        game.flush_sweeps();
    });
}

#[test]
#[ignore = "daily"]
fn a_spear_hurts_a_player_who_never_says_they_loaded() {
    hurts_from_tick_60(|game| {
        let targets = game.stab_players_for(FIGHTER);
        game.as_guest(FIGHTER, |g| {
            g.stab_players = targets;
            g.attack_ticks = 40;
            *g.held_mut() = Some(ItemStack::new("minecraft:iron_spear", 1));
            let stabs = (0..g.stab_players.len())
                .filter_map(|i| g.queue_player_stab(i, 4.0, true, false, false, Hand::Main))
                .collect();
            let kinetic = horizon_client::spear::Kinetic::of("minecraft:iron_spear").unwrap();
            g.keep_player_stabs(kinetic, false, true, stabs);
        })
        .unwrap();
        game.land_player_stabs();
    });
}

#[test]
#[ignore = "daily"]
fn a_splash_potion_hurts_a_player_who_never_says_they_loaded() {
    hurts_from_tick_60(|game| {
        let mut potion = ItemStack::new("minecraft:splash_potion", 1);
        potion.data_mut().potion = Some("minecraft:harming".into());
        let thrower = game.potion_owner(Some(Who::Player), Some(FIGHTER));
        game.splash(&potion, AT, None, None, 3, &thrower, true, Vec3::ZERO);
    });
}

#[test]
#[ignore = "daily"]
fn a_hook_can_catch_a_player_who_never_says_they_loaded() {
    silent_for(60, |game| {
        game.refresh_hook_targets();
        let caught = game.creatures.hook_targets.iter();
        assert!(caught.into_iter().any(|t| t.conn == Some(SILENT)));
    });
}

/// ServerPlayer.teleport and handleAcceptTeleportPacket use a separate damage gate,
/// independent of the load timeout and ordinary teleports within the level.
#[test]
#[ignore = "daily"]
fn level_change_protects_until_the_matching_confirmation_except_for_pearls() {
    use horizon_client::lan::guest::InboxItem;
    use horizon_protocol::packets::play::{AcceptTeleportation, Serverbound};

    for (cross_level, confirmation, source, expected) in [
        (true, None, "minecraft:generic", 20.0),
        (true, Some(-1), "minecraft:generic", 20.0),
        (true, Some(0), "minecraft:generic", 16.0),
        (true, None, "minecraft:ender_pearl", 16.0),
        (false, None, "minecraft:generic", 16.0),
    ] {
        silent_for(1, |game| {
            rec(game, SILENT, |g| {
                (g.loaded, g.loading, g.load_timeout) = (true, false, 0);
                if cross_level {
                    g.dimension = "minecraft:the_nether".into();
                }
            });
            let i = game.guest_index(SILENT).unwrap();
            let mut host = game.lan.take().unwrap();
            let at = AT.components();
            if cross_level {
                host.hub
                    .change_level(i, at, 0.0, None, false, 0, &game.server_ctx());
            } else {
                host.hub.teleport(i, Some(at));
            }
            let (id, _) = host.hub.guests[i].awaiting_teleport.unwrap();
            game.lan = Some(host);
            if let Some(offset) = confirmation {
                let packet = Serverbound::AcceptTeleportation(AcceptTeleportation {
                    id: id + offset,
                    x: AT.x,
                    y: AT.y,
                    z: AT.z,
                    yaw: 0.0,
                    pitch: 0.0,
                });
                rec(game, SILENT, |g| {
                    g.inbox.push_back(InboxItem::Packet(packet, None))
                });
                game.level_pass.packets_drained = false;
                game.tick_lan_packets();
            }
            game.as_guest(SILENT, |g| g.hurt_player_by(source, 4.0))
                .unwrap();
            assert_eq!(
                health(game),
                expected,
                "cross level {cross_level}, confirmation {confirmation:?}, {source}"
            );
        });
    }
}
