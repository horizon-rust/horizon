use crate::game::{
    minecarts::{CartKind, Minecart},
    native_entity_refs::tests as fixture,
};
use horizon_client::{entities::ItemEntity, items::ItemStack, mobs::Mob};
use horizon_core::{geometry::Vec3, position::ChunkPos};
use mod_api::{
    EntityTickListenedEvent, EntityTickPostEvent, EntityTickPreEvent, Flow, Hooks, ModEntry, Mods,
    Registrar, RegistrationContext, ServerHost,
};
use std::sync::{Arc, Mutex};

const GOLD: u32 = 96;
const BUNDLE: u32 = 97;
const CHICKEN: u32 = 98;
const COAL: u32 = 99;
const ZOMBIE: u32 = 100;
const PIG: u32 = 101;
const APPLE: u32 = 102;
const CANCEL: u32 = 103;
const DISCARD: u32 = 104;
const SELF_DISCARD: u32 = 105;
const HOPPER: u32 = 106;
const DIAMOND: u32 = 107;
const RIDER: u32 = 108;
const STANDING: u32 = 109;
const CROSSING: u32 = 110;
const CHILD: u32 = 111;
const CARRIER: u32 = 112;
const EMERALD: u32 = 113;
const LAPIS: u32 = 114;
const CLOUD: u32 = 115;
const HEAL: u32 = 116;
const EARLY_HEAL: u32 = 117;
const LATE_HEAL: u32 = 118;
const QUARTZ: u32 = 120;

#[derive(Clone, Default)]
struct Turns(Arc<Mutex<Vec<(u32, &'static str)>>>);

#[mod_api::__subscriptions]
impl Hooks for Turns {
    fn register(&self, registrar: &mut dyn Registrar, _: &RegistrationContext) {
        registrar.entity_tick_each_entity();
    }
    fn entity_tick_listened(&self, _: &mut dyn ServerHost, event: &mut EntityTickListenedEvent) {
        // Opt out of new families after the standing pig. The carts
        // and the mobs have both started, including any waiting turns.
        event.listened = !self.0.lock().unwrap().contains(&(STANDING, "pre"));
    }
    fn item_spawn(&self, host: &mut dyn ServerHost, event: &mut mod_api::ItemSpawnEvent<'_>) {
        if event.item == "minecraft:egg" && host.entity(CHICKEN).is_some() {
            let mut turns = self.0.lock().unwrap();
            if !turns.contains(&(CHICKEN, "egg")) {
                turns.push((CHICKEN, "egg"));
                drop(turns);
                panic!("interrupted egg delivery");
            }
        }
    }
    fn entity_tick_pre(
        &self,
        host: &mut dyn ServerHost,
        event: &mut EntityTickPreEvent<'_>,
    ) -> Flow {
        if (COAL..=LAPIS).contains(&event.entity) {
            self.0.lock().unwrap().push((event.entity, "pre"));
        }
        if event.entity == DIAMOND && host.entity(CHICKEN).is_some() {
            assert!(host.entity(DIAMOND).unwrap().discard(host));
            panic!("interrupted item turn");
        }
        if event.entity == QUARTZ {
            assert!(host.entity(PIG).unwrap().discard(host));
            assert!(host.entity(PIG).is_none());
        }
        if event.entity == COAL {
            let id = host
                .summon(
                    "minecraft:overworld",
                    "minecraft:pig",
                    [5.5, 64., 8.5],
                    Default::default(),
                )
                .unwrap();
            let zombie = host.mob(host.entity(ZOMBIE).unwrap()).unwrap();
            let pig = host.living(host.entity(id).unwrap()).unwrap();
            assert!(zombie.attack(host, pig));
        }
        if event.entity == EMERALD {
            let cloud = host.entity(CLOUD).and_then(|c| c.position(host));
            let pig = host.living(host.entity(STANDING).unwrap()).unwrap();
            assert_eq!((cloud, pig.health(host)), (Some([3.5, 64., 8.5]), Some(7.)));
            assert!(host.entity(EARLY_HEAL).unwrap().discard(host));
        }
        if event.entity == LAPIS {
            let pig = host.living(host.entity(STANDING).unwrap()).unwrap();
            assert_eq!(pig.health(host), Some(7.), "the healing cloud goes later");
            assert!(host.entity(LATE_HEAL).unwrap().discard(host));
            assert!(
                host.entity(HEAL)
                    .unwrap()
                    .teleport_to(host, [4.5, 64., 8.5], None)
            );
        }
        if event.entity == APPLE {
            assert!(host.entity(DISCARD).unwrap().discard(host));
            assert!(host.entity(GOLD).unwrap().discard(host));
        }
        if event.entity == SELF_DISCARD {
            assert!(host.entity(event.entity).unwrap().discard(host));
        }
        if event.entity == CANCEL {
            return Flow::Cancel;
        }
        Flow::Continue
    }
    fn entity_entering_section(
        &self,
        _: mod_api::HostSide<'_>,
        event: &mut mod_api::EntityEnteringSectionEvent,
    ) {
        if event.entity.id() == CROSSING {
            assert_eq!(event.old_section, [0, 4, 0]);
            assert_eq!(event.new_section, [0, 4, 1]);
            assert!(event.chunk_changed);
            self.0.lock().unwrap().push((CROSSING, "section"));
        }
    }
    fn entity_tick_post(&self, _: &mut dyn ServerHost, event: &mut EntityTickPostEvent<'_>) {
        if (COAL..=LAPIS).contains(&event.entity) {
            self.0.lock().unwrap().push((event.entity, "post"));
        }
    }
}

fn with_turns(name: &str, test: impl FnOnce(&mut crate::game::Game<'_>, &Turns)) {
    if fixture::run_fresh_cases(name, "HORIZON_CART_ORDER_CHILD", &["cart_order"]) {
        return;
    }
    let turns = Turns::default();
    let mods: Mods = vec![ModEntry::new("cart_order", Box::new(turns.clone()))].into();
    mod_platform::testing::with_mods(mods, || {
        fixture::with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.world_root = game.save.root.clone();
            game.build_registries();
            fixture::prepare_entity_ticking_neighborhood(game, ChunkPos::new(0, 0));
            game.streaming.forced.insert((0, 0));
            game.next_entity = QUARTZ;
            test(game, &turns);
        });
    });
}

fn pig(game: &mut crate::game::Game<'_>, id: u32, x: f64) {
    let mut pig = Mob::new(
        id,
        game.res.mob_types()["minecraft:pig"].clone(),
        Vec3::new(x, 64., 8.5),
        0.,
    );
    pig.no_ai = true;
    game.mobs.push(pig);
}

/// The pig ticks before the apple expires. The hopper still sees the
/// diamond after an item hook removes gold and a cart, another cancels, and
/// the hopper directly above the same rail discards itself in Pre.
#[test]
#[ignore = "daily"]
fn a_standing_mob_precedes_the_item_and_the_cart_that_can_collect_it() {
    with_turns(
        "game::ordered_cart_tests::a_standing_mob_precedes_the_item_and_the_cart_that_can_collect_it",
        |game, turns| {
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            for x in [2, 4, 6, 8] {
                game.world.set(x, 63, 8, stone).unwrap();
            }
            game.world.set(8, 64, 8, rail).unwrap();
            pig(game, PIG, 2.5);
            let expiring = |id, name| {
                let mut item = ItemEntity::new(
                    id,
                    ItemStack::new(name, 1),
                    Vec3::new(8.5, 65., 8.5),
                    Vec3::ZERO,
                    0.,
                );
                item.age = 5999;
                item.no_gravity = true;
                item
            };
            game.dropped.push(expiring(APPLE, "minecraft:apple"));
            for (id, x) in [
                (CANCEL, 4.5),
                (DISCARD, 6.5),
                (SELF_DISCARD, 8.5),
                (HOPPER, 8.5),
            ] {
                let mut cart = Minecart::new(id, CartKind::Hopper, Vec3::new(x, 64.0625, 8.5));
                cart.enabled = true;
                game.carts.push(cart);
            }
            game.dropped.push(expiring(GOLD, "minecraft:gold_ingot"));
            game.dropped.push(expiring(DIAMOND, "minecraft:diamond"));
            game.tick_world(true).unwrap();
            let ticks: Vec<_> = game.carts.iter().map(|c| (c.id, c.tick_count)).collect();
            assert_eq!(ticks, [(CANCEL, 0), (HOPPER, 1)]);
            let cargo: Vec<_> = game.carts[1]
                .items
                .iter()
                .flatten()
                .map(|s| (&*s.item, s.count))
                .collect();
            assert_eq!(cargo, [("minecraft:diamond", 1)]);
            assert!(game.dropped.is_empty());
            assert_eq!(
                *turns.0.lock().unwrap(),
                [
                    (PIG, "pre"),
                    (PIG, "post"),
                    (APPLE, "pre"),
                    (APPLE, "post"),
                    (CANCEL, "pre"),
                    (SELF_DISCARD, "pre"),
                    (HOPPER, "pre"),
                    (HOPPER, "post")
                ]
            );
        },
    );
}

/// On the cloud's fifth tick the emerald sees the dose before the second
/// pig counts its hurt timer down. Lapis gets its turn after both mobs
/// but still before a second cloud can heal the standing pig.
#[test]
#[ignore = "daily"]
fn an_item_between_mobs_sees_the_earlier_cloud_and_its_dose() {
    with_turns(
        "game::ordered_cart_tests::an_item_between_mobs_sees_the_earlier_cloud_and_its_dose",
        |game, turns| {
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            for x in [2, 4, 8] {
                game.world.set(x, 63, 8, stone).unwrap();
            }
            game.world.set(8, 64, 8, rail).unwrap();
            pig(game, PIG, 2.5);
            let (tag, _) = horizon_core::nbt::parse_snbt(
                "{Pos:[3.5d,64.0d,8.5d],Age:4,WaitTime:0,Radius:1.5f,\
                 potion_contents:{custom_effects:[{id:\"minecraft:instant_damage\"}]}}",
            )
            .unwrap();
            let (_, mut cloud) = crate::game::potions::potion_cloud_from_nbt(&tag).unwrap();
            cloud.id = CLOUD;
            game.breath_clouds.push(cloud);
            game.dropped.push(ItemEntity::new(
                EMERALD,
                ItemStack::new("minecraft:emerald", 1),
                Vec3::new(8.5, 65., 8.5),
                Vec3::ZERO,
                0.,
            ));
            let mut cart = Minecart::new(HOPPER, CartKind::Hopper, Vec3::new(8.5, 64.0625, 8.5));
            cart.enabled = true;
            game.carts.push(cart);
            let healing = |id, x: f64| {
                let (tag, _) = horizon_core::nbt::parse_snbt(&format!(
                    "{{Pos:[{x}d,64.0d,8.5d],Age:4,WaitTime:0,Radius:1.5f,\
                     potion_contents:{{custom_effects:[{{id:\"minecraft:instant_health\",amplifier:1}}]}}}}"
                ))
                .unwrap();
                let (_, mut heal) = crate::game::potions::potion_cloud_from_nbt(&tag).unwrap();
                heal.id = id;
                heal
            };
            game.breath_clouds.push(healing(EARLY_HEAL, 2.5));
            pig(game, STANDING, 4.5);
            game.dropped.push(ItemEntity::new(
                LAPIS,
                ItemStack::new("minecraft:lapis_lazuli", 1),
                Vec3::new(6.5, 65., 8.5),
                Vec3::ZERO,
                0.,
            ));
            game.breath_clouds.push(healing(LATE_HEAL, 2.5));
            game.breath_clouds.push(healing(HEAL, 8.5));

            game.tick_world(true).unwrap();
            assert_eq!(
                *turns.0.lock().unwrap(),
                [
                    (PIG, "pre"),
                    (PIG, "post"),
                    (EMERALD, "pre"),
                    (EMERALD, "post"),
                    (HOPPER, "pre"),
                    (HOPPER, "post"),
                    (STANDING, "pre"),
                    (STANDING, "post"),
                    (LAPIS, "pre"),
                    (LAPIS, "post"),
                ]
            );
            let mob = |id| game.mobs.iter().find(|m| m.id == id).unwrap();
            assert_eq!((mob(PIG).hurt_time, mob(STANDING).hurt_time), (10, 9));
            assert_eq!((mob(PIG).health, mob(STANDING).health), (7., 10.));
        },
    );
}

/// Both pigs start within the cloud. The quartz hook discards the first
/// after its own turn. One use exhausts the cloud, so the second pig
/// can be hurt only if the discarded pig is skipped.
#[test]
#[ignore = "daily"]
fn a_discarded_mob_cannot_spend_the_last_cloud_dose() {
    with_turns(
        "game::ordered_cart_tests::a_discarded_mob_cannot_spend_the_last_cloud_dose",
        |game, _| {
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            for x in [2, 4, 8] {
                game.world.set(x, 63, 8, stone).unwrap();
            }
            game.world.set(8, 64, 8, rail).unwrap();

            pig(game, PIG, 2.5);
            game.dropped.push(ItemEntity::new(
                QUARTZ,
                ItemStack::new("minecraft:quartz", 1),
                Vec3::new(8.5, 65., 8.5),
                Vec3::ZERO,
                0.,
            ));
            let (tag, _) = horizon_core::nbt::parse_snbt(
                "{Pos:[3.5d,64.0d,8.5d],Age:4,WaitTime:0,Radius:1.5f,RadiusOnUse:-1.1f,\
                 potion_contents:{custom_effects:[{id:\"minecraft:instant_damage\"}]}}",
            )
            .unwrap();
            let (_, mut cloud) = crate::game::potions::potion_cloud_from_nbt(&tag).unwrap();
            cloud.id = CLOUD;
            game.breath_clouds.push(cloud);
            pig(game, STANDING, 4.5);
            game.carts.push(Minecart::new(
                HOPPER,
                CartKind::Hopper,
                Vec3::new(8.5, 64.0625, 8.5),
            ));

            game.tick_world(true).unwrap();
            assert!(!game.mobs.iter().any(|m| m.id == PIG && !m.removed));
            let standing = game.mobs.iter().find(|m| m.id == STANDING).unwrap();
            assert_eq!((standing.health, standing.hurt_time), (7., 9));
            assert!(!game.breath_clouds.iter().any(|c| c.id == CLOUD));
        },
    );
}

/// The item's Pre summons a pig and has the next mob attack it. The pig
/// is already a live target, but only joins the tick list next tick.
#[test]
#[ignore = "daily"]
fn a_resumed_mob_remembers_the_target_spawned_by_an_item_hook() {
    with_turns(
        "game::ordered_cart_tests::a_resumed_mob_remembers_the_target_spawned_by_an_item_hook",
        |game, turns| {
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            for x in [2, 4, 5, 8] {
                game.world.set(x, 63, 8, stone).unwrap();
            }
            game.world.set(8, 64, 8, rail).unwrap();
            pig(game, PIG, 2.5);
            game.dropped.push(ItemEntity::new(
                COAL,
                ItemStack::new("minecraft:coal", 1),
                Vec3::new(8.5, 65., 8.5),
                Vec3::ZERO,
                0.,
            ));
            let mut zombie = Mob::new(
                ZOMBIE,
                game.res.mob_types()["minecraft:zombie"].clone(),
                Vec3::new(4.5, 64., 8.5),
                0.,
            );
            zombie.no_ai = true;
            game.mobs.push(zombie);
            let mut cart = Minecart::new(HOPPER, CartKind::Hopper, Vec3::new(8.5, 64.0625, 8.5));
            cart.enabled = true;
            game.carts.push(cart);

            game.tick_world(true).unwrap();
            let zombie = game.mobs.iter().find(|m| m.id == ZOMBIE).unwrap();
            let (target, _) = zombie.last_hurt_mob.expect("the new pig is still alive");
            let pig = game.mobs.iter().find(|m| m.id == target).unwrap();
            assert_eq!((zombie.age, pig.age, pig.health), (1, 0, 7.));
            assert_eq!(
                *turns.0.lock().unwrap(),
                [
                    (PIG, "pre"),
                    (PIG, "post"),
                    (COAL, "pre"),
                    (COAL, "post"),
                    (ZOMBIE, "pre"),
                    (ZOMBIE, "post"),
                    (HOPPER, "pre"),
                    (HOPPER, "post"),
                ]
            );
        },
    );
}

/// A bundle burns between the pig and the chicken. Delivering the egg
/// interrupts the tick after removal, before the usual late item sweep.
#[test]
#[ignore = "daily"]
fn a_destroyed_bundle_spills_once_after_interrupted_mob_delivery() {
    interrupted_spill(
        "game::ordered_cart_tests::a_destroyed_bundle_spills_once_after_interrupted_mob_delivery",
        false,
    );
}

#[test]
#[ignore = "daily"]
fn a_later_item_callback_cannot_lose_a_completed_spill() {
    interrupted_spill(
        "game::ordered_cart_tests::a_later_item_callback_cannot_lose_a_completed_spill",
        true,
    );
}

fn interrupted_spill(name: &str, later_item: bool) {
    with_turns(name, |game, _| {
        game.load_server_loot();
        let registry = &game.pack.assets.registry;
        let stone = registry.default_state("minecraft:stone").unwrap();
        let rail = registry.default_state("minecraft:rail").unwrap();
        let lava = registry.default_state("minecraft:lava").unwrap();
        let air = registry.default_state("minecraft:air").unwrap();
        for x in [2, 4, 8, 12] {
            game.world.set(x, 63, 8, stone).unwrap();
        }
        game.world.set(8, 64, 8, lava).unwrap();
        game.world.set(12, 64, 8, rail).unwrap();
        pig(game, PIG, 2.5);
        let mut stack = ItemStack::new("minecraft:bundle", 1);
        stack.data_mut().bundle_contents = vec![ItemStack::new("minecraft:netherite_scrap", 3)];
        let mut bundle = ItemEntity::new(BUNDLE, stack, Vec3::new(8.5, 64., 8.5), Vec3::ZERO, 0.);
        bundle.health = 1;
        bundle.pickup_delay = 32767;
        game.dropped.push(bundle);
        let mut chicken = Mob::new(
            CHICKEN,
            game.res.mob_types()["minecraft:chicken"].clone(),
            Vec3::new(4.5, 64., 8.5),
            0.,
        );
        chicken.extra.egg_time = if later_item { 1000 } else { 1 };
        game.mobs.push(chicken);
        let reason = if later_item {
            game.dropped.push(ItemEntity::new(
                DIAMOND,
                ItemStack::new("minecraft:diamond", 1),
                Vec3::new(10.5, 65., 8.5),
                Vec3::ZERO,
                0.,
            ));
            "interrupted item turn"
        } else {
            "interrupted egg delivery"
        };
        game.carts.push(Minecart::new(
            HOPPER,
            CartKind::Hopper,
            Vec3::new(12.5, 64.0625, 8.5),
        ));

        let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            game.tick_world(true).unwrap();
        }));
        assert_eq!(
            interrupted.unwrap_err().downcast_ref::<&str>(),
            Some(&reason)
        );
        assert!(!game.dropped.iter().any(|item| item.id == BUNDLE));
        let scraps = |game: &crate::game::Game<'_>| {
            game.dropped
                .iter()
                .filter(|item| item.stack.item.as_ref() == "minecraft:netherite_scrap")
                .map(|item| item.stack.count)
                .sum::<u32>()
        };
        // Another dimension may run next. Spill in this level now.
        assert_eq!(scraps(game), 3);
        game.world.set(8, 64, 8, air).unwrap();
        for _ in 0..2 {
            game.tick_world(true).unwrap();
            assert_eq!(scraps(game), 3);
        }
    });
}

/// The rider and its own rider joined first. Even with no loose items
/// both wait for the moving cart, then tick in boarding order.
#[test]
#[ignore = "daily"]
fn a_rider_waits_for_its_later_cart_behind_a_standing_mob() {
    with_turns(
        "game::ordered_cart_tests::a_rider_waits_for_its_later_cart_behind_a_standing_mob",
        |game, turns| {
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            game.world.set(2, 63, 8, stone).unwrap();
            for z in 7..=9 {
                game.world.set(8, 63, z, stone).unwrap();
                game.world.set(8, 64, z, rail).unwrap();
            }
            pig(game, CHILD, 8.5);
            pig(game, RIDER, 8.5);
            pig(game, STANDING, 2.5);
            let mut cart = Minecart::new(CARRIER, CartKind::Rideable, Vec3::new(8.5, 64.0625, 8.5));
            cart.velocity.z = 0.2;
            game.carts.push(cart);
            assert!(game.try_mount_mob(RIDER, CARRIER));
            assert!(game.try_mount_mob(CHILD, RIDER));
            let mut z = 8.5;
            for _ in 0..2 {
                game.tick_world(true).unwrap();
                assert_eq!(
                    std::mem::take(&mut *turns.0.lock().unwrap()),
                    [
                        (STANDING, "pre"),
                        (STANDING, "post"),
                        (CARRIER, "pre"),
                        (CARRIER, "post"),
                        (RIDER, "pre"),
                        (RIDER, "post"),
                        (CHILD, "pre"),
                        (CHILD, "post"),
                    ]
                );
                let cart = &game.carts[0];
                let rider = game.mobs.iter().find(|m| m.id == RIDER).unwrap();
                assert_eq!(rider.extra.mount, Some(CARRIER));
                let child = game.mobs.iter().find(|m| m.id == CHILD).unwrap();
                assert_eq!(child.extra.mount, Some(RIDER));
                assert!(cart.position.z > z);
                assert_eq!(rider.position.z, cart.position.z);
                z = cart.position.z;
            }
        },
    );
}

/// A cart crosses a chunk boundary between two mobs' turns. On the next
/// tick it moves again in the new section, this time before either mob
/// would tick. The original crossing must only be reported once.
#[test]
#[ignore = "daily"]
fn a_cart_crossing_between_mobs_is_filed_for_the_next_tick() {
    with_turns(
        "game::ordered_cart_tests::a_cart_crossing_between_mobs_is_filed_for_the_next_tick",
        |game, turns| {
            game.streaming.forced.insert((0, 1));
            let registry = &game.pack.assets.registry;
            let stone = registry.default_state("minecraft:stone").unwrap();
            let rail = registry.default_state("minecraft:rail").unwrap();
            for x in [2, 4] {
                game.world.set(x, 63, 8, stone).unwrap();
            }
            for z in 14..=18 {
                game.world.set(8, 63, z, stone).unwrap();
                game.world.set(8, 64, z, rail).unwrap();
            }
            pig(game, PIG, 2.5);
            let mut cart = Minecart::new(
                CROSSING,
                CartKind::Rideable,
                Vec3::new(8.5, 64.0625, 15.9375),
            );
            cart.velocity.z = 0.2;
            game.carts.push(cart);
            pig(game, STANDING, 4.5);

            game.tick_world(true).unwrap();
            let z = game.carts[0].position.z;
            assert!((16.0..17.0).contains(&z));
            assert_eq!(
                std::mem::take(&mut *turns.0.lock().unwrap()),
                [
                    (PIG, "pre"),
                    (PIG, "post"),
                    (CROSSING, "pre"),
                    (CROSSING, "section"),
                    (CROSSING, "post"),
                    (STANDING, "pre"),
                    (STANDING, "post"),
                ]
            );

            // With the earlier pig gone, the cart moves in the ordinary
            // vehicle pass. It should already be filed in chunk (0, 1).
            game.mobs.retain(|m| m.id != PIG);
            game.tick_world(true).unwrap();
            assert!(game.carts[0].position.z > z && game.carts[0].position.z < 17.0);
            assert_eq!(
                *turns.0.lock().unwrap(),
                [
                    (CROSSING, "pre"),
                    (CROSSING, "post"),
                    (STANDING, "pre"),
                    (STANDING, "post"),
                ]
            );
        },
    );
}

/// In the two `hit:trident+minecart` cells from the Java tick-order
/// comparison, both carts break on tick six. The later shot hits the
/// cart after one more move, so it bounces 0.116 blocks sooner.
#[test]
#[ignore = "daily"]
fn a_trident_meets_a_waiting_cart_on_the_right_side_of_its_move() {
    with_turns(
        "game::ordered_cart_tests::a_trident_meets_a_waiting_cart_on_the_right_side_of_its_move",
        |game, _| {
            game.set_allow_commands(true);
            assert!(game.run_command("fill 0 63 0 15 63 15 bedrock"));
            pig(game, PIG, 8.5);
            for command in [
                "summon trident 0.5 64.2 2.5 {NoGravity:1b,Motion:[0.5d,0d,0d]}",
                "summon minecart 4.5 64 2.5 {NoGravity:1b,Motion:[-0.15d,0d,0d]}",
                "summon minecart 4.5 64 12.5 {NoGravity:1b,Motion:[-0.15d,0d,0d]}",
                "summon trident 0.5 64.2 12.5 {NoGravity:1b,Motion:[0.5d,0d,0d]}",
            ] {
                assert!(game.run_command(command));
            }
            for _ in 0..6 {
                game.tick_world(true).unwrap();
            }
            assert!(game.carts.is_empty());
            assert_eq!(game.tridents.len(), 2);
            for (z, x) in [(2.5, 3.131342816), (12.5, 3.015275683)] {
                let t = game.tridents.iter().find(|t| t.position.z == z).unwrap();
                assert!((t.position.x - x).abs() < 1e-6, "{z}: {:?}", t.position);
            }
        },
    );
}

/// Both chickens lay on their passenger turn. An interrupted first
/// delivery must leave the other egg queued across the outer pass.
#[test]
#[ignore = "daily"]
fn a_passenger_delivery_keeps_the_second_egg_on_unwind() {
    with_turns(
        "game::ordered_cart_tests::a_passenger_delivery_keeps_the_second_egg_on_unwind",
        |game, _| {
            game.load_server_loot();
            let [rail, stone] = ["minecraft:rail", "minecraft:stone"]
                .map(|name| game.pack.assets.registry.default_state(name).unwrap());
            for z in 6..=11 {
                game.world.set(8, 63, z, stone).unwrap();
                game.world.set(8, 64, z, rail).unwrap();
            }
            for id in [CHICKEN, CHILD] {
                let mut mob = Mob::new(
                    id,
                    game.res.mob_types()["minecraft:chicken"].clone(),
                    Vec3::new(9.2, 64.0625, 8.8),
                    0.,
                );
                mob.extra.egg_time = 2;
                mob.no_gravity = true;
                game.mobs.push(mob);
            }
            assert!(game.try_mount_mob(CHILD, CHICKEN));
            let mut cart = Minecart::new(CARRIER, CartKind::Rideable, Vec3::new(8.5, 64.0625, 8.5));
            cart.velocity.z = 0.3;
            game.carts.push(cart);
            pig(game, PIG, 12.5);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                game.tick_world(true).unwrap();
            }));
            assert_eq!(
                result.unwrap_err().downcast_ref::<&str>(),
                Some(&"interrupted egg delivery")
            );
            assert_eq!(
                game.mobs
                    .iter()
                    .find(|mob| mob.id == CHICKEN)
                    .unwrap()
                    .extra
                    .mount,
                Some(CARRIER)
            );
            let eggs = |game: &crate::game::Game<'_>| {
                game.dropped
                    .iter()
                    .filter(|item| item.stack.item.as_ref() == "minecraft:egg")
                    .map(|item| item.stack.count)
                    .sum::<u32>()
            };
            assert_eq!(eggs(game), 1);
            game.tick_world(true).unwrap();
            assert_eq!(eggs(game), 2);
        },
    );
}

/// The first shot breaks the only cart before the mob pass starts.
/// The second still precedes its victim, which counts down its hurt timer.
#[test]
#[ignore = "daily"]
fn a_shot_after_the_last_destroyed_cart_precedes_the_next_mob() {
    with_turns(
        "game::ordered_cart_tests::a_shot_after_the_last_destroyed_cart_precedes_the_next_mob",
        |game, _| {
            game.set_allow_commands(true);
            assert!(game.run_command("fill 0 63 0 15 63 15 bedrock"));
            pig(game, PIG, 12.5);
            for command in [
                "summon trident 3.5 64.35 2.5 {NoGravity:1b,Motion:[1.5d,0d,0d]}",
                "summon minecart 4.5 64 2.5 {NoGravity:1b}",
                "summon trident 3.5 64.35 8.5 {NoGravity:1b,Motion:[1.5d,0d,0d]}",
            ] {
                assert!(game.run_command(command));
            }
            pig(game, STANDING, 4.5);
            game.tick_world(true).unwrap();
            assert!(game.carts.is_empty());
            let victim = game.mobs.iter().find(|mob| mob.id == STANDING).unwrap();
            assert_eq!((victim.health, victim.hurt_time), (2., 9));
        },
    );
}

/// As on a 26.4.1 server, either shot alone kills the pig. A trident
/// that got there first bounces. A later one keeps flying through the
/// space the rocket's victim occupied.
#[test]
#[ignore = "daily"]
fn a_waiting_cart_keeps_a_trident_ahead_of_a_later_rocket() {
    with_turns(
        "game::ordered_cart_tests::a_waiting_cart_keeps_a_trident_ahead_of_a_later_rocket",
        |game, _| {
            game.set_allow_commands(true);
            game.load_server_loot();
            assert!(game.run_command("fill 0 63 0 15 63 15 bedrock"));
            assert!(game.run_command("summon pig 4.5 64 2.5 {NoAI:1b,NoGravity:1b,Health:1f}"));
            assert!(game.run_command("summon pig 4.5 64 12.5 {NoAI:1b,NoGravity:1b,Health:1f}"));
            assert!(game.run_command("summon minecart 12.5 64 8.5 {NoGravity:1b}"));
            let rocket = |z| {
                format!(
                    r#"summon firework_rocket 4.5 64.25 {z} {{LifeTime:0,ShotAtAngle:1b,Motion:[0d,0d,0d],FireworksItem:{{id:"minecraft:firework_rocket",count:1,components:{{"minecraft:fireworks":{{flight_duration:1b,explosions:[{{shape:"small_ball",colors:[I;255]}}]}}}}}}}}"#
                )
            };
            assert!(
                game.run_command("summon trident 3.5 64.35 2.5 {NoGravity:1b,Motion:[1.5d,0d,0d]}")
            );
            assert!(game.run_command(&rocket(3.5)));
            assert!(game.run_command(&rocket(13.5)));
            assert!(
                game.run_command(
                    "summon trident 3.5 64.35 12.5 {NoGravity:1b,Motion:[1.5d,0d,0d]}"
                )
            );
            game.tick_world(true).unwrap();
            assert!(game.rockets.is_empty());
            assert_eq!(game.tridents.len(), 2);
            assert!(game.tridents[0].dealt_damage);
            assert!(!game.tridents[1].dealt_damage);
        },
    );
}

/// An adult pig killed after its own turn already dropped its pork on
/// the first frozen tick in Java. The following tick adds no second drop.
#[test]
#[ignore = "daily"]
fn a_delayed_trident_drops_loot_when_its_victim_already_ticked() {
    with_turns(
        "game::ordered_cart_tests::a_delayed_trident_drops_loot_when_its_victim_already_ticked",
        |game, _| {
            game.set_allow_commands(true);
            game.load_server_loot();
            assert!(game.run_command("fill 0 63 0 15 63 15 bedrock"));
            assert!(game.run_command("summon pig 4.5 64 2.5 {NoAI:1b,NoGravity:1b,Health:1f}"));
            assert!(game.run_command("summon minecart 12.5 64 8.5 {NoGravity:1b}"));
            assert!(
                game.run_command("summon trident 3.5 64.35 2.5 {NoGravity:1b,Motion:[1.5d,0d,0d]}")
            );
            let pork = |game: &crate::game::Game<'_>| {
                game.dropped
                    .iter()
                    .filter(|item| item.stack.item.as_ref() == "minecraft:porkchop")
                    .map(|item| item.stack.count)
                    .sum::<u32>()
            };
            game.tick_world(true).unwrap();
            assert!(game.tridents[0].dealt_damage);
            let dropped = pork(game);
            assert!((1..=3).contains(&dropped));
            game.tick_world(true).unwrap();
            assert_eq!(pork(game), dropped);
        },
    );
}
