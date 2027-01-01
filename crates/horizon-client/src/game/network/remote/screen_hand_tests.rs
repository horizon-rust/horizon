//! An opted-in mod holds one hand action while the screen keeps the player's input.
use super::*;
use mod_api::ClientHandHold;
use winit::keyboard::KeyCode;

#[derive(Default, Clone)]
struct Order {
    hold: Arc<Mutex<Option<ClientHandHold>>>,
    screens: Arc<Mutex<Vec<String>>>,
    cooldown: Arc<Mutex<Option<i32>>>,
}

#[mod_api::__subscriptions]
impl Hooks for Order {
    fn client_click_input(
        &self,
        _: &mut dyn ClientHost,
        event: &mut mod_api::ClientClickInputEvent,
    ) -> Option<mod_api::ClickInput> {
        if !event.held_repeat {
            return None;
        }
        let miss_time = (*self.cooldown.lock().unwrap())?;
        Some(mod_api::ClickInput {
            miss_time,
            ..event.vanilla
        })
    }

    fn client_hand_hold(
        &self,
        _: &dyn ClientHost,
        event: &mut mod_api::ClientHandHoldEvent<'_>,
    ) -> Option<ClientHandHold> {
        self.screens.lock().unwrap().push(event.screen.to_owned());
        *self.hold.lock().unwrap()
    }
}

fn with_order(test: impl FnOnce(&mut Game<'_>, &Order, &Mutex<Vec<String>>)) {
    let order = Order::default();
    let listener = mod_api::ModEntry::new("order", Box::new(order.clone()));
    with_callback_game(false, Some(listener), |game, packets, _| {
        order.screens.lock().unwrap().clear();
        test(game, &order, packets);
    });
}

#[test]
#[ignore = "daily"]
fn chat_keeps_the_same_dig_until_the_order_stops() {
    with_order(|game, order, packets| {
        stone_under_the_crosshair(game);
        *order.hold.lock().unwrap() = Some(ClientHandHold::Mine);
        game.remote_handle_input();
        assert_eq!(
            sent(packets),
            ["minecraft:player_action", "minecraft:punch"]
        );
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:punch"]);
        let progress = game.remote.as_ref().unwrap().destroying.unwrap().2;

        // The ordinary clicks queued before chat opened must not reach the world.
        game.click_mapping("key.attack").unwrap();
        game.click_mapping("key.use").unwrap();
        game.key_pressed(KeyCode::KeyT, KeyCode::KeyT).unwrap();
        assert_eq!(game.screen, Screen::Chat);
        game.ui.chat_screen.as_mut().unwrap().input.value = "typing".into();
        game.track_toggle_screens();
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:punch"]);
        assert!(game.remote.as_ref().unwrap().destroying.unwrap().2 > progress);
        assert_eq!(game.ui.chat_screen.as_ref().unwrap().input.value, "typing");
        assert!(!game.left && !game.right);
        assert_eq!(
            *order.screens.lock().unwrap(),
            ["playing", "playing", "chat"]
        );

        *order.hold.lock().unwrap() = None;
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:player_action"]);
        assert!(game.mining.is_none());
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn inventory_keeps_a_bow_drawn_until_one_release() {
    with_order(|game, order, packets| {
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:bow", 1));
        game.inventory[9] = Some(ItemStack::new("minecraft:arrow", 64));
        *order.hold.lock().unwrap() = Some(ClientHandHold::Use);
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:use_item"]);
        game.key_pressed(KeyCode::KeyE, KeyCode::KeyE).unwrap();
        assert_eq!(game.screen, Screen::Inventory);
        game.track_toggle_screens();
        game.use_delay = 0;
        game.remote_handle_input();
        assert!(game.using.is_some());
        assert!(!game.right);
        assert!(sent(packets).is_empty());

        *order.hold.lock().unwrap() = None;
        game.remote_handle_input();
        assert!(game.using.is_none());
        assert_eq!(sent(packets), ["minecraft:player_action"]);
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn an_inventory_order_obeys_the_use_delay_and_stays_out_of_server_menus() {
    with_order(|game, order, packets| {
        stone_under_the_crosshair(game);
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:stone", 8));
        game.screen = Screen::Inventory;
        game.remote
            .as_mut()
            .unwrap()
            .menu
            .set(Some((7, "minecraft:generic_9x3".into())));
        *order.hold.lock().unwrap() = Some(ClientHandHold::Use);
        game.remote_handle_input();
        game.remote.as_mut().unwrap().menu.set(None);
        game.pause = true;
        game.remote_handle_input();
        game.pause = false;
        assert!(order.screens.lock().unwrap().is_empty());
        assert!(sent(packets).is_empty());

        game.use_delay = 1;
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
        game.use_delay = 0;
        game.remote_handle_input();
        assert_eq!(
            sent(packets).first().map(String::as_str),
            Some("minecraft:use_item_on")
        );
        assert_eq!(game.use_delay, 4);
        game.remote_handle_input();
        assert!(sent(packets).is_empty());
    });
}

#[test]
#[ignore = "daily"]
fn a_real_miss_delays_a_chat_dig_but_the_grab_on_close_does_not() {
    with_order(|game, order, packets| {
        *order.hold.lock().unwrap() = Some(ClientHandHold::Mine);
        game.click_mapping("key.attack").unwrap();
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:punch"]);

        stone_under_the_crosshair(game);
        game.key_pressed(KeyCode::KeyT, KeyCode::KeyT).unwrap();
        for _ in 0..9 {
            game.remote_handle_input();
        }
        assert!(sent(packets).is_empty());
        game.remote_handle_input();
        assert_eq!(
            sent(packets),
            ["minecraft:player_action", "minecraft:punch"]
        );
        game.set_screen(Screen::Playing);
        game.capture(true);
        // The player's queued click still sees the grab. Only the held dig
        // reaches the target, producing a single punch.
        game.click_mapping("key.attack").unwrap();
        game.remote_handle_input();
        assert_eq!(sent(packets), ["minecraft:punch"]);
    });
}

#[test]
#[ignore = "daily"]
fn a_click_override_can_delay_a_held_dig_even_for_the_grab_duration() {
    with_order(|game, order, packets| {
        stone_under_the_crosshair(game);
        *order.hold.lock().unwrap() = Some(ClientHandHold::Mine);
        for ticks in [9999, 10000] {
            *order.cooldown.lock().unwrap() = Some(ticks);
            game.remote_handle_input();
            assert!(sent(packets).is_empty());
            assert_eq!(game.hand_input.clicks.miss_time, ticks - 1);
        }
        *order.cooldown.lock().unwrap() = Some(0);
        game.remote_handle_input();
        assert_eq!(
            sent(packets),
            ["minecraft:player_action", "minecraft:punch"]
        );
    });
}
