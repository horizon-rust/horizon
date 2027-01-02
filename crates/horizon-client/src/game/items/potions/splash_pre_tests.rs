use super::*;
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::{chunk::Chunk, projectiles::Hit};
use mod_api::{Flow, Hooks, ModEntry, PotionSplashEvent, PotionSplashPreEvent, ServerHost};
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
struct Lobby(Arc<Mutex<Vec<(i32, bool)>>>);

#[mod_api::__subscriptions]
impl Hooks for Lobby {
    fn potion_splash_pre(
        &self,
        _: &mut dyn ServerHost,
        event: &mut PotionSplashPreEvent<'_>,
    ) -> Flow {
        let x = event.pos[0].floor() as i32;
        self.0.lock().unwrap().push((x, false));
        if x < 8 { Flow::Cancel } else { Flow::Continue }
    }

    fn potion_splash(&self, _: &mut dyn ServerHost, event: &mut PotionSplashEvent<'_>) {
        self.0
            .lock()
            .unwrap()
            .push((event.pos[0].floor() as i32, true));
    }
}

#[test]
#[ignore = "daily"]
fn a_protected_splash_is_consumed_without_dousing_fire_or_leaving_a_cloud() {
    let lobby = Lobby::default();
    let entry = ModEntry::new("lobby", Box::new(lobby.clone()));
    mod_platform::testing::with_mods(vec![entry].into(), || {
        with_game(|game| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let fire = registry.default_state("minecraft:fire").unwrap();
            let air = registry.default_state("minecraft:air").unwrap();
            for x in [2, 12] {
                game.world.set(x, 64, 5, stone).unwrap();
                game.world.set(x, 65, 5, fire).unwrap();
                game.potions.add_remote_thrown(
                    77,
                    "minecraft:splash_potion",
                    Vec3::new(f64::from(x) + 0.5, 66.5, 5.5),
                    Vec3::new(0.0, -2.0, 0.0),
                );
                game.potions.remote_thrown_item(
                    77,
                    ItemStack::new("minecraft:splash_potion", 1).with_potion("minecraft:water"),
                );
                game.tick_thrown_potions();
                assert!(game.potions.thrown_entities().is_empty());
            }
            assert_eq!(game.world.block(2, 65, 5), fire);
            assert_eq!(game.world.block(12, 65, 5), air);

            // The other projectile path also honors the veto, excluding XP bottles.
            for (x, kind) in [
                (2, ProjectileKind::ExperienceBottle),
                (2, lingering()),
                (12, lingering()),
            ] {
                let at = Vec3::new(f64::from(x) + 0.5, 65.0, 5.5);
                let bottle = Projectile::new(kind, at, None);
                game.projectile_hit(
                    &bottle,
                    Hit::Block {
                        pos: [x, 64, 5],
                        face: [0, 1, 0],
                        at,
                    },
                )
                .unwrap();
            }
            assert!(!game.orbs.is_empty());
            assert_eq!(game.breath_clouds.len(), 1);
            assert_eq!(game.breath_clouds[0].at[0], 12.5);
            let burst = [(2, false), (12, false), (12, true)];
            assert_eq!(*lobby.0.lock().unwrap(), burst.repeat(2));
        });
    });
}

fn lingering() -> ProjectileKind {
    let stack = ItemStack::new("minecraft:lingering_potion", 1).with_potion("minecraft:poison");
    ProjectileKind::Potion(Box::new(stack), true)
}
