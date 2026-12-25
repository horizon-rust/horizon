use crate::game::native_guest_turn_tests::with_guests;
use horizon_client::{
    command::args::GameMode,
    mobs::Who,
    motion::PlayerMotion,
    projectiles::{Projectile, ProjectileKind},
};
use horizon_core::geometry::Vec3;

#[test]
#[ignore = "daily"]
fn a_guest_pearl_landing_on_a_teammate_takes_only_its_thrower() {
    use mod_api::{EnderPearlTeleportEvent, Flow, Hooks, ModEntry, ServerHost};
    use std::sync::{Arc, Mutex};
    struct Impact(Arc<Mutex<Option<u32>>>);
    #[mod_api::__subscriptions]
    impl Hooks for Impact {
        fn ender_pearl_teleport(
            &self,
            _: &mut dyn ServerHost,
            event: &mut EnderPearlTeleportEvent<'_>,
        ) -> Flow {
            *self.0.lock().unwrap() = event.hit_entity;
            Flow::Continue
        }
    }
    let struck = Arc::default();
    let mods: mod_api::Mods = vec![ModEntry::new(
        "impact",
        Box::new(Impact(Arc::clone(&struck))),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        with_guests(|game| {
            let host = game.acting_player_name().to_owned();
            game.score.board.add_team("red").allow_friendly_fire = false;
            assert!(game.score.board.add_to_team(&host, "red"));
            assert!(game.score.board.add_to_team("guest12", "red"));
            game.world.chunks.insert(
                (0, 0),
                std::sync::Arc::new(horizon_client::chunk::Chunk::empty(0, 0)),
            );
            game.tickets.add_ender_pearl((0, 0));
            game.update_chunk_tickets();
            let start = Vec3::new(8.0, 64.0, 5.0);
            let mut body = PlayerMotion::new(game.motion, start).unwrap();
            body.entity_id = 99;
            game.player = Some(body);
            game.level.player_uuid = Some([0, 0, 0, 99]);
            game.set_game_mode(GameMode::Creative);
            game.set_game_mode(GameMode::Survival);
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(12, |g| {
                    g.loaded = true;
                    g.load_timeout = 0;
                })
                .unwrap();
            game.as_guest(12, |g| {
                g.set_game_mode(GameMode::Creative);
                g.set_game_mode(GameMode::Survival);
            })
            .unwrap();
            let at = Vec3::new(7.0, 65.0, 5.0);
            let mut wind = Projectile::new(ProjectileKind::WindCharge, at, Some(Who::Player));
            wind.guest = Some(12);
            wind.id = 98;
            wind.left_owner = true;
            wind.velocity = Vec3::new(1.5, 0.0, 0.0);
            game.creatures.projectiles.push(wind);
            game.tick_projectiles_now().unwrap();
            assert!(game.creatures.projectiles.is_empty());
            assert_eq!(game.player.as_ref().unwrap().health.health(), 20.0);
            let mut pearl = Projectile::new(ProjectileKind::EnderPearl, at, Some(Who::Player));
            pearl.guest = Some(12);
            pearl.id = 100;
            pearl.left_owner = true;
            pearl.velocity = Vec3::new(1.5, 0.0, 0.0);
            game.creatures.projectiles.push(pearl);
            game.tick_projectiles_now().unwrap();
            assert!(game.creatures.projectiles.is_empty());
            let host = game.player.as_ref().unwrap();
            assert_eq!(host.position, start);
            assert_eq!(host.health.health(), 20.0);
            let guest = game.lan.as_ref().unwrap().hub.guest(12).unwrap();
            assert_eq!(guest.position, [at.x, at.y, at.z]);
            assert_eq!(guest.motion.as_ref().unwrap().health.health(), 15.0);
            assert_eq!(*struck.lock().unwrap(), Some(99));
        })
    });
}

#[test]
#[ignore = "daily"]
fn pearls_and_wind_charges_collide_with_guests() {
    with_guests(|game| {
        game.world.chunks.insert(
            (0, 0),
            std::sync::Arc::new(horizon_client::chunk::Chunk::empty(0, 0)),
        );
        game.tickets.add_ender_pearl((0, 0));
        game.update_chunk_tickets();
        for (conn, x) in [(12, 1.0), (13, 8.0)] {
            let at = Vec3::new(x, 64.0, 5.0);
            let mut body = PlayerMotion::new(game.motion, at).unwrap();
            body.entity_id = conn as i32;
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(conn, |g| {
                    g.position = [x, 64.0, 5.0];
                    g.motion = Some(Box::new(body));
                    g.loaded = true;
                    g.load_timeout = 0;
                })
                .unwrap();
            game.as_guest(conn, |g| {
                g.set_game_mode(GameMode::Creative);
                g.set_game_mode(GameMode::Survival);
            })
            .unwrap();
        }
        let at = Vec3::new(7.0, 65.0, 5.0);
        for (id, kind) in [
            (101, ProjectileKind::WindCharge),
            (102, ProjectileKind::EnderPearl),
        ] {
            let mut shot = Projectile::new(kind, at, Some(Who::Player));
            shot.guest = Some(12);
            shot.id = id;
            shot.left_owner = true;
            shot.velocity = Vec3::new(1.5, 0.0, 0.0);
            game.creatures.projectiles.push(shot);
            game.tick_projectiles_now().unwrap();
            assert!(
                game.creatures.projectiles.is_empty(),
                "projectile {id} missed"
            );
        }
        let hub = &game.lan.as_ref().unwrap().hub;
        assert_eq!(hub.guest(12).unwrap().position, [at.x, at.y, at.z]);
        let target = hub.guest(13).unwrap();
        assert_eq!(target.position, [8.0, 64.0, 5.0]);
        assert_eq!(target.motion.as_ref().unwrap().health.health(), 19.0);
    });
}
