use super::*;
#[test]
#[ignore = "daily"]
fn actual_game_stage_refuses_nested_frame_and_mutated_actor() {
    use horizon_client::{
        containers::{BlockEntity, ModBlockEntity, ModMenuType},
        crafting::{Ingredient, Placement},
        lan::menu::{Menu as Open, Slots},
        recipe_book::{
            settings_connection::Connection, settings_sync::Authority,
            slot_layout::CheckedSlotLayout,
        },
    };
    super::super::native_guest_turn_tests::with_guests(|game| {
        let pos = (3, 64, 5);
        let kind = Box::leak(Box::new(ModMenuType {
            id: "review:menu",
            slots: 3,
            data_slots: 0,
            results: vec![2],
            inputs: Vec::new(),
            crafting: None,
            links: None,
        }));
        let mut block = ModBlockEntity::new("review:block".into(), Default::default());
        block.items = vec![
            Some(horizon_client::items::ItemStack::new("minecraft:dirt", 1)),
            None,
            None,
        ];
        game.world
            .block_entities
            .insert(pos, BlockEntity::Mod(Box::new(block)));
        game.world.block_entities.set_mod_containers(
            [(
                game.world.block(pos.0, pos.1, pos.2).0,
                std::sync::Arc::new(horizon_client::containers::ModContainer {
                    slots: 3,
                    ..Default::default()
                }),
            )]
            .into_iter()
            .collect(),
        );
        game.world.modified.clear();
        game.lan.as_mut().unwrap().hub.guests.update(0, |g| {
            g.menu_generation = 1;
            g.menu = Some(Open {
                window: 1,
                kind: 0,
                registry_id: "review:menu".into(),
                pos: Some(pos),
                slots: Slots::Block(pos),
                size: 3,
                state: 0,
                sent: vec![],
                drag: None,
                sent_data: vec![],
                hidden: vec![],
                mod_type: Some(kind),
                craft: None,
                links: vec![],
                asks_still_valid: false,
                block_entity_generation: None,
            });
        });
        let before = game.mod_book_menu_snapshot(12, 1, "review:menu").unwrap();
        let catalog = sync::CatalogIdentity {
            epoch: 1,
            number: 1,
            window: 1,
            nonce: 1,
            instance: 1,
            generation: 1,
            menu: "review:menu".to_owned().try_into().unwrap(),
            book: "review:book".to_owned().try_into().unwrap(),
        };
        let selection = sync::Selection {
            catalog: catalog.clone(),
            number: 2,
            display: sync::DisplayId {
                recipe: "review:recipe".to_owned().try_into().unwrap(),
                source: 0,
            },
        };
        let mut server = super::super::native_book_placement::Server::new(1);
        server.peer.hello(1, sync::schema()).unwrap();
        server.peer.publish(catalog).unwrap();
        game.native_net.placement.servers.insert(12, server);
        let mut connection = Connection::default();
        connection.authority = Some(Authority::negotiate(
            1,
            vec!["review:book".into()],
            &["review:book".into()].into_iter().collect(),
        ));
        game.native_net.book_connections.insert(12, connection);
        let layout = CheckedSlotLayout::new(
            mod_api::RecipeBookLayout::Furnace {
                input: 0,
                fuel: 1,
                result: 2,
            },
            3,
        )
        .unwrap();
        let plan = MenuPlacement::new(
            "review:menu".into(),
            Placement::of(
                vec![Some(Ingredient::of(vec!["minecraft:iron_ore".into()]))],
                None,
            ),
            &layout,
        )
        .unwrap();
        let root = game.transaction_open();
        assert!(game.mod_book_placement_context(&before, &selection));
        let child = game.transaction_open();
        assert_eq!(
            game.stage_mod_book_place(&before, &selection, &plan, false),
            Err(sync::Refusal::Changed)
        );
        game.transaction_close(&child, false);
        assert!(game.mod_book_placement_context(&before, &selection));
        game.lan
            .as_mut()
            .unwrap()
            .hub
            .guests
            .update(0, |g| g.health = 1.0);
        assert_eq!(
            game.stage_mod_book_place(&before, &selection, &plan, false),
            Err(sync::Refusal::Changed)
        );
        assert_eq!(
            game.world.block_entities.get(&pos).unwrap().slots()[0]
                .as_ref()
                .unwrap()
                .count,
            1
        );
        assert!(game.world.modified.is_empty());
        game.transaction_close(&root, false);
    });
}

#[test]
#[ignore = "daily"]
fn blockless_menu_recipe_book_placement_and_individual_hidden_slots() {
    use horizon_client::{
        containers::ModMenuType,
        crafting::{Ingredient, Placement},
        items::ItemStack,
        lan::menu::{Menu as Open, Slots},
        recipe_book::{
            settings_connection::Connection, settings_sync::Authority,
            slot_layout::CheckedSlotLayout,
        },
    };
    super::super::native_guest_turn_tests::with_guests(|game| {
        let kind = Box::leak(Box::new(ModMenuType {
            id: "portable:furnace",
            slots: 4,
            data_slots: 0,
            results: vec![2],
            inputs: vec![],
            crafting: None,
            links: None,
        }));
        game.lan.as_mut().unwrap().hub.guests.update(0, |g| {
            g.menu_generation = 1;
            g.inventory[0] = Some(ItemStack::new("minecraft:iron_ore", 4));
            g.native_menu = vec![Some(ItemStack::new("minecraft:dirt", 1)), None, None, None];
            g.menu = Some(Open {
                window: 1,
                kind: 0,
                registry_id: "portable:furnace".into(),
                pos: None,
                slots: Slots::Native,
                size: 4,
                state: 0,
                sent: vec![],
                drag: None,
                sent_data: vec![],
                // Slot 3 is hidden; visible slots 0..=2 must still resolve individually.
                hidden: vec![3],
                mod_type: Some(kind),
                craft: None,
                links: vec![],
                asks_still_valid: false,
                block_entity_generation: None,
            });
        });

        // Individual hidden-slot enforcement: visible slot 0 resolves, hidden slot 3 returns None.
        let uuid = game.lan.as_ref().unwrap().hub.guest(12).unwrap().uuid;
        let player = game.player(uuid).unwrap();
        let menu_ref = game.player_container_menu(player).unwrap();
        assert!(game.menu_slot_backing(menu_ref, 0).is_some());
        assert!(game.menu_slot_backing(menu_ref, 3).is_none());
        assert!(!game.place_menu_click(uuid, 1, 0, 0, 0));
        assert!(game.place_menu_click(uuid, 1, 3, 0, 0));

        let before = game
            .mod_book_menu_snapshot(12, 1, "portable:furnace")
            .unwrap();
        let catalog = sync::CatalogIdentity {
            epoch: 1,
            number: 1,
            window: 1,
            nonce: 1,
            instance: 1,
            generation: 1,
            menu: "portable:furnace".to_owned().try_into().unwrap(),
            book: "portable:book".to_owned().try_into().unwrap(),
        };
        let selection = sync::Selection {
            catalog: catalog.clone(),
            number: 2,
            display: sync::DisplayId {
                recipe: "portable:smelt".to_owned().try_into().unwrap(),
                source: 0,
            },
        };
        let mut server = super::super::native_book_placement::Server::new(1);
        server.peer.hello(1, sync::schema()).unwrap();
        server.peer.publish(catalog).unwrap();
        game.native_net.placement.servers.insert(12, server);
        let mut connection = Connection::default();
        connection.authority = Some(Authority::negotiate(
            1,
            vec!["portable:book".into()],
            &["portable:book".into()].into_iter().collect(),
        ));
        game.native_net.book_connections.insert(12, connection);
        let layout = CheckedSlotLayout::new(
            mod_api::RecipeBookLayout::Furnace {
                input: 0,
                fuel: 1,
                result: 2,
            },
            4,
        )
        .unwrap();
        let plan = MenuPlacement::new(
            "portable:furnace".into(),
            Placement::of(
                vec![Some(Ingredient::of(vec!["minecraft:iron_ore".into()]))],
                None,
            ),
            &layout,
        )
        .unwrap();

        let root = game.transaction_open();
        let post = game
            .stage_mod_book_place(&before, &selection, &plan, false)
            .expect("blockless recipe-book placement succeeds");
        game.transaction_close(&root, true);
        assert_ne!(post, PostPlace::Ghost);

        let guest = game.lan.as_ref().unwrap().hub.guest(12).unwrap();
        assert_eq!(
            guest.native_menu[0]
                .as_ref()
                .map(|s| (s.item.as_ref(), s.count)),
            Some(("minecraft:iron_ore", 1))
        );

        // Mutating the blockless backing invalidates the earlier snapshot.
        let before_stale = game
            .mod_book_menu_snapshot(12, 1, "portable:furnace")
            .unwrap();
        game.lan.as_mut().unwrap().hub.guests.update(0, |g| {
            g.native_menu[0] = None;
        });
        assert!(!game.mod_book_menu_unchanged(&before_stale));
    });
}

#[test]
#[ignore = "daily"]
fn blockless_snapshot_refuses_duplicate_physical_places() {
    use horizon_client::{
        containers::ModMenuType,
        lan::menu::{Menu as Open, Slots},
    };
    super::super::native_guest_turn_tests::with_guests(|game| {
        let kind = Box::leak(Box::new(ModMenuType {
            id: "portable:furnace",
            slots: 4,
            data_slots: 0,
            results: vec![2],
            inputs: vec![],
            crafting: None,
            links: None,
        }));
        game.lan.as_mut().unwrap().hub.guests.update(0, |g| {
            g.menu_generation = 1;
            g.native_menu = vec![None, None, None, None];
            g.menu = Some(Open {
                window: 1,
                kind: 0,
                registry_id: "portable:furnace".into(),
                pos: None,
                slots: Slots::Native,
                size: 4,
                state: 0,
                sent: vec![],
                drag: None,
                sent_data: vec![],
                hidden: vec![],
                mod_type: Some(kind),
                craft: None,
                links: vec![],
                asks_still_valid: false,
                block_entity_generation: None,
            });
        });
        let uuid = game.lan.as_ref().unwrap().hub.guest(12).unwrap().uuid;
        let entity = game.player(uuid).unwrap().entity();
        let place = |slot| mod_api::MenuSlotPlace::EntityItems { entity, slot };
        // Distinct physical places snapshot normally.
        game.lan
            .as_mut()
            .unwrap()
            .menus
            .entry(12)
            .or_default()
            .slot_places = Some(super::super::native_menu_places::MenuSlotPlaces::for_test(
            1,
            vec![place(0), place(1)],
        ));
        assert!(
            game.mod_book_menu_snapshot(12, 1, "portable:furnace")
                .is_ok()
        );
        // The same physical place behind two slots would double-count its
        // contents as placement stock, so the snapshot refuses it.
        game.lan
            .as_mut()
            .unwrap()
            .menus
            .entry(12)
            .or_default()
            .slot_places = Some(super::super::native_menu_places::MenuSlotPlaces::for_test(
            1,
            vec![place(0), place(0)],
        ));
        assert_eq!(
            game.mod_book_menu_snapshot(12, 1, "portable:furnace").err(),
            Some(sync::Refusal::Unavailable)
        );
    });
}
