//! `ClientHost::predict_block`, `predict_block_entity_data` and `predict_inventory_slot` from the
//! real interaction callbacks of a connected client, settled by the server's packets.
use super::super::remote_chunks::DecodedColumn;
use super::*;
use crate::game::{
    Hit,
    native_entity_refs::tests::{run_fresh_cases, with_client_game},
};
use horizon_mod_runtime::attachments::AttachmentSync;
use horizon_protocol::attachment_sync;
use mod_api::{
    BlockPart, Flow, Hooks, HostSide, InteractionResult as Answer, ItemPart, PredictionError,
    Registrar, RightClickBlockEvent,
};
use std::sync::Mutex;

type Predict = Box<dyn FnMut(&mut dyn mod_api::ClientHost) + Send>;

#[derive(Clone, Default)]
struct Callbacks(Arc<Mutex<Shared>>);
#[derive(Default)]
struct Shared {
    /// What the next interaction callback predicts, by the callback's name.
    predict: HashMap<&'static str, Predict>,
    creative_packets: usize,
    /// The counts of the server's updates the block entity's part heard.
    received: Vec<Tag>,
}

impl Callbacks {
    fn on(
        &self,
        callback: &'static str,
        predict: impl FnMut(&mut dyn mod_api::ClientHost) + Send + 'static,
    ) {
        let mut shared = self.0.lock().unwrap();
        shared.predict.insert(callback, Box::new(predict));
    }

    fn run(&self, callback: &'static str, host: HostSide<'_>) -> bool {
        // Taken out while it runs: a prediction runs other hooks of this mod.
        let predict = self.0.lock().unwrap().predict.remove(callback);
        let (Some(mut predict), HostSide::Client(host)) = (predict, host) else {
            return false;
        };
        predict(host);
        let mut shared = self.0.lock().unwrap();
        shared.predict.entry(callback).or_insert(predict);
        true
    }
}

#[mod_api::__subscriptions]
impl Hooks for Callbacks {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        for block in ["minecraft:stone", "minecraft:dirt"] {
            let block = r.block_key(block);
            r.block_part(block, self.clone());
        }
        let stick = r.item_key("minecraft:stick");
        r.item_part(stick, self.clone());
        let counter = r.block_entity_type("counter").blocks(&[]).build();
        r.block_entity_part(&counter, self.clone()).unwrap();
    }
    fn right_click_block(&self, host: HostSide<'_>, event: &mut RightClickBlockEvent<'_>) -> Flow {
        if !self.run("right_click_block", host) {
            return Flow::Continue;
        }
        *event.cancellation_result = Answer::Success;
        Flow::Cancel
    }
    fn client_packet_send(
        &self,
        _: &dyn mod_api::ClientHost,
        event: &mut mod_api::ClientPacketSendEvent<'_>,
    ) -> Flow {
        if event.packet.id.path() == "set_creative_mode_slot" {
            self.0.lock().unwrap().creative_packets += 1;
        }
        Flow::Continue
    }
}
#[mod_api::horizon_part]
impl BlockPart for Callbacks {}
#[mod_api::horizon_part]
impl mod_api::BlockEntityPart for Callbacks {
    fn block_entity_data_received(
        &self,
        _: &dyn mod_api::ClientHost,
        event: &mut mod_api::BlockEntityDataReceivedEvent<'_>,
    ) {
        let count = event.tag.get(&"count".into()).cloned();
        self.0.lock().unwrap().received.extend(count);
    }
}
#[mod_api::horizon_part]
impl ItemPart for Callbacks {
    fn use_item(&self, host: HostSide<'_>, _: &mut mod_api::UseItemEvent<'_>) -> Option<Answer> {
        self.run("use_item", host).then_some(Answer::Consume)
    }
    fn on_use_tick(&self, host: HostSide<'_>, _: &mut mod_api::OnUseTickEvent<'_>) {
        self.run("on_use_tick", host);
    }
}

const AT: [i32; 3] = [1, 64, 1];

static SECOND: mod_api::AttachmentType<i32> = mod_api::AttachmentType {
    namespace: "predict",
    name: "second",
    default: || 0,
    codec: Some(mod_api::AttachmentCodec {
        encode: |n| Ok(counted(*n)),
        decode: |c| match c.get(&"count".into()) {
            Some(Tag::Int(n)) => Ok(*n),
            _ => Err(mod_api::AttachmentError::Decode),
        },
    }),
    copy_on_death: false,
    sync: true,
};

struct World {
    stone: BlockStateId,
    dirt: BlockStateId,
}

impl World {
    fn api(state: BlockStateId) -> mod_api::BlockState {
        crate::game::api_values::TryIntoApi::try_into_api(&state).unwrap()
    }
}

/// A survival player with a stick in a world of the mod's block entity on stone and dirt.
fn with_client(name: &str, test: impl FnOnce(&mut Game<'_>, &Callbacks, &World)) {
    let selector = format!("game::remote::callback_prediction_tests::{name}");
    if run_fresh_cases(&selector, "HORIZON_CALLBACK_PREDICTION_CHILD", &["predict"]) {
        return;
    }
    let callbacks = Callbacks::default();
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "predict",
        Box::new(callbacks.clone()),
    )]
    .into();
    mod_platform::testing::with_mods(mods.clone(), || {
        crate::game::api_values::install_parts(&mods).unwrap();
        horizon_client::block_entity_types::install(
            horizon_client::block_entity_types::BlockEntityTypes::new(
                [
                    ("minecraft:stone".into(), "predict:counter".into()),
                    ("minecraft:dirt".into(), "predict:counter".into()),
                ]
                .into(),
                vec!["predict:counter".into()],
            ),
        )
        .unwrap();
        with_client_game(|game| {
            let _connection = super::tests::connect_menu_test(game);
            super::tests::spawn_menu_test(game);
            Arc::make_mut(&mut game.remote.as_mut().unwrap().builtin)
                .registries
                .insert(
                    "minecraft:block_entity_type".into(),
                    horizon_protocol::registry::Ids::from_names(vec!["predict:counter".into()]),
                );
            (game.world.chunks).insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            stand(game);
            let state = |name| game.pack.assets.registry.default_state(name).unwrap();
            let world = World {
                stone: state("minecraft:stone"),
                dirt: state("minecraft:dirt"),
            };
            server_block(game, AT, world.stone);
            server_data(game, AT, 1);
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 8)));
            game.selected = 0;
            game.forced_hit = Some(Hit {
                pos: AT,
                face: [0, 0, 1],
                point: [1.5, 64.5, 2.0],
                inside: false,
            });
            test(game, &callbacks, &world);
        });
    });
}

fn stand(game: &mut Game<'_>) {
    game.handle_packet(C::PlayerPosition(play::PlayerPosition {
        teleport: 1,
        position: [1.5, 64.0, 4.5],
        delta: [0.0; 3],
        yaw: 180.0,
        pitch: 0.0,
        relatives: 0,
    }))
    .unwrap();
}
fn server_block(game: &mut Game<'_>, pos: [i32; 3], state: BlockStateId) {
    game.handle_packet(C::BlockUpdate(play::BlockUpdate {
        pos,
        state: state.0 as i32,
    }))
    .unwrap();
}
fn counted(count: i32) -> mod_api::Compound {
    [("count".into(), Tag::Int(count))].into()
}
fn server_data(game: &mut Game<'_>, pos: [i32; 3], count: i32) {
    game.handle_packet(C::BlockEntityData(play::BlockEntityData {
        pos,
        kind: 0,
        tag: Tag::Compound(counted(count)),
    }))
    .unwrap();
}
fn server_slot(game: &mut Game<'_>, slot: i32, stack: Option<ItemStack>) {
    let item = game.to_network(&stack);
    game.handle_packet(C::SetPlayerInventory(play::SetPlayerInventory {
        slot,
        item,
    }))
    .unwrap();
}
/// Column 0, 0 with a block entity at [`AT`] that has counted `count`.
fn column_packet(count: i32) -> play::LevelChunkWithLight {
    use horizon_protocol::chunk::{BlockEntityInfo, ChunkData, LightData};
    play::LevelChunkWithLight {
        x: 0,
        z: 0,
        chunk: ChunkData {
            heightmaps: Vec::new(),
            buffer: Vec::new(),
            block_entities: vec![BlockEntityInfo {
                packed_xz: 0x11,
                y: 64,
                kind: 0,
                tag: Tag::Compound(counted(count)),
            }],
        },
        light: LightData {
            sky_mask: Vec::new(),
            block_mask: Vec::new(),
            empty_sky_mask: Vec::new(),
            empty_block_mask: Vec::new(),
            sky: Vec::new(),
            block: Vec::new(),
        },
    }
}
/// The server sends column 0, 0 with `state` at [`AT`] and its block entity counting `count`.
fn server_column(game: &mut Game<'_>, state: BlockStateId, count: i32) {
    let mut column = Chunk::empty(0, 0);
    column.set(AT[0], AT[1], AT[2], state.0);
    let format = game.remote.as_ref().unwrap().chunk_format.clone();
    let shared = horizon_client::chunk::shared_generation();
    let decoded = DecodedColumn::new(format, shared, Ok(column));
    game.remote_chunk(&column_packet(count), Some(decoded));
}
fn received(callbacks: &Callbacks) -> Vec<Tag> {
    std::mem::take(&mut callbacks.0.lock().unwrap().received)
}
fn ack(game: &mut Game<'_>, sequence: i32) {
    game.handle_packet(C::BlockChangedAck(play::BlockChangedAck { sequence }))
        .unwrap();
}
fn sequence(game: &Game<'_>) -> i32 {
    game.remote.as_ref().unwrap().sequence
}
fn block(game: &Game<'_>, [x, y, z]: [i32; 3]) -> BlockStateId {
    game.world.block(x, y, z)
}
fn count(game: &Game<'_>, [x, y, z]: [i32; 3]) -> Option<i32> {
    match game.world.block_entities.get(&(x, y, z))? {
        BlockEntity::Mod(entity) => match entity.nbt.get(&"count".into())? {
            Tag::Int(count) => Some(*count),
            other => panic!("count is {other:?}"),
        },
        other => panic!("{other:?}"),
    }
}
fn held(game: &Game<'_>) -> Option<(String, u32)> {
    let stack = game.inventory[0].as_ref()?;
    Some((stack.item.to_string(), stack.count))
}
fn sticks(count: u32) -> Option<(String, u32)> {
    Some(("minecraft:stick".to_owned(), count))
}
fn api_sticks(count: u32) -> Option<mod_api::ItemStack> {
    crate::game::api_values::TryIntoApi::try_into_api(&Some(ItemStack::new(
        "minecraft:stick",
        count,
    )))
    .unwrap()
}

/// Each click turns the block to dirt with `count` 7 and takes one stick.
fn predict_machine(callbacks: &Callbacks, dirt: BlockStateId, left: u32) {
    let dirt = World::api(dirt);
    callbacks.on("right_click_block", move |host| {
        host.predict_block(AT, dirt).unwrap();
        host.predict_block_entity_data(AT, counted(7)).unwrap();
        host.predict_inventory_slot(0, api_sticks(left)).unwrap();
    });
}

#[test]
#[ignore = "daily"]
fn a_refused_click_puts_the_block_its_data_and_the_slot_back() {
    with_client(
        "a_refused_click_puts_the_block_its_data_and_the_slot_back",
        |game, callbacks, world| {
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            assert_eq!(block(game, AT), world.dirt);
            assert_eq!((count(game, AT), held(game)), (Some(7), sticks(7)));
            // An answer to an earlier action settles nothing.
            let click = sequence(game);
            ack(game, click - 1);
            assert_eq!(block(game, AT), world.dirt);
            assert_eq!((count(game, AT), held(game)), (Some(7), sticks(7)));
            // The server changed nothing, so the answer is all it sends.
            ack(game, click);
            assert_eq!(block(game, AT), world.stone);
            assert_eq!((count(game, AT), held(game)), (Some(1), sticks(8)));
        },
    );
}

#[test]
#[ignore = "daily"]
fn the_servers_own_change_replaces_the_guess_at_its_answer() {
    with_client(
        "the_servers_own_change_replaces_the_guess_at_its_answer",
        |game, callbacks, world| {
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            // Confirmed as guessed: nothing moves.
            server_block(game, AT, world.dirt);
            server_data(game, AT, 7);
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 7)));
            assert_eq!((count(game, AT), held(game)), (Some(7), sticks(7)));
            ack(game, click);
            assert_eq!(block(game, AT), world.dirt);
            assert_eq!((count(game, AT), held(game)), (Some(7), sticks(7)));

            // Corrected: its updates wait for the answer, the last one counts.
            predict_machine(callbacks, world.stone, 6);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            server_data(game, AT, 20);
            server_data(game, AT, 21);
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 3)));
            assert_eq!(block(game, AT), world.stone);
            assert_eq!((count(game, AT), held(game)), (Some(7), sticks(6)));
            ack(game, click);
            assert_eq!(block(game, AT), world.dirt);
            assert_eq!((count(game, AT), held(game)), (Some(21), sticks(3)));
            // Settled: an update is the server's at once.
            server_data(game, AT, 30);
            server_slot(game, 0, None);
            assert_eq!((count(game, AT), held(game)), (Some(30), None));
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_block_swapped_away_and_back_does_not_bring_its_old_entity() {
    with_client(
        "a_block_swapped_away_and_back_does_not_bring_its_old_entity",
        |game, callbacks, world| {
            // Two clicks, dirt and stone again, both done by the server before it answers. An
            // update of the old entity ends the guess with it, to be heard while it is there.
            for (update, shown) in [(None, Some(7)), (Some(5), None)] {
                server_data(game, AT, 1);
                predict_machine(callbacks, world.dirt, 7);
                assert!(game.remote_use_item_on(Hand::Main));
                predict_machine(callbacks, world.stone, 6);
                assert!(game.remote_use_item_on(Hand::Main));
                let click = sequence(game);
                received(callbacks);
                if let Some(count) = update {
                    server_data(game, AT, count);
                }
                server_block(game, AT, world.dirt);
                ack(game, click - 1);
                server_block(game, AT, world.stone);
                assert_eq!(count(game, AT), shown);
                ack(game, click);
                assert_eq!(block(game, AT), world.stone);
                assert_eq!(count(game, AT), None, "a new entity without data");
                let heard: Vec<_> = update.into_iter().map(Tag::Int).collect();
                assert_eq!(received(callbacks), heard);
            }

            // Data alone was predicted: the server's other block shows at once.
            server_data(game, AT, 1);
            callbacks.on("right_click_block", |host| {
                host.predict_block_entity_data(AT, counted(7)).unwrap();
            });
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            received(callbacks);
            server_data(game, AT, 5);
            server_block(game, AT, world.dirt);
            server_data(game, AT, 30);
            assert_eq!(received(callbacks), [5, 30].map(Tag::Int));
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(30)));
            ack(game, click);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(30)));
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_drop_from_a_predicted_slot_is_taken_from_both_stacks() {
    with_client(
        "a_drop_from_a_predicted_slot_is_taken_from_both_stacks",
        |game, callbacks, _| {
            for (correction, shown, settled) in [(None, 6, 7), (Some(3), 6, 2)] {
                server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 8)));
                callbacks.on("right_click_block", |host| {
                    host.predict_inventory_slot(0, api_sticks(7)).unwrap();
                });
                assert!(game.remote_use_item_on(Hand::Main));
                let click = sequence(game);
                if let Some(count) = correction {
                    server_slot(game, 0, Some(ItemStack::new("minecraft:stick", count)));
                }
                game.remote_drop(false);
                assert_eq!(held(game), sticks(shown));
                ack(game, click);
                assert_eq!(held(game), sticks(settled));
            }
            // The whole stack: nothing is left on either side.
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 8)));
            assert!(game.remote_use_item_on(Hand::Main));
            game.remote_drop(true);
            let click = sequence(game);
            ack(game, click);
            assert_eq!(held(game), None);
        },
    );
}

#[test]
#[ignore = "daily"]
fn an_entity_keeps_its_identity_its_attachments_and_every_update() {
    with_client(
        "an_entity_keeps_its_identity_its_attachments_and_every_update",
        |game, callbacks, world| {
            let holder = Holder::BlockEntity(AT);
            let (key, above) = ((AT[0], AT[1], AT[2]), [1, 65, 1]);
            let identity = |game: &Game<'_>| game.world.block_entities.generation(&key);
            let synced = |game: &Game<'_>| {
                let map = game.remote.as_ref()?.attachments.get(&holder)?;
                map.keys().next().map(|(_, name)| name.to_string().unwrap())
            };
            let sync = |game: &mut Game<'_>, name: &str| {
                let message = attachment_sync::Message {
                    holder,
                    replace: true,
                    changes: vec![AttachmentSync {
                        namespace: "predict".into(),
                        name: name.into(),
                        value: Some(counted(1)),
                    }],
                };
                game.remote_attachment_sync(&attachment_sync::encode(&message).unwrap());
            };
            sync(game, "first");
            let own = identity(game);

            // Data alone, refused: the same entity, with the data it had.
            callbacks.on("right_click_block", |host| {
                host.predict_block_entity_data(AT, counted(7)).unwrap();
            });
            assert!(game.remote_use_item_on(Hand::Main));
            assert_eq!(count(game, AT), Some(7));
            let click = sequence(game);
            ack(game, click);
            assert_eq!((count(game, AT), identity(game)), (Some(1), own));
            assert_eq!(synced(game).as_deref(), Some("first"));

            // Another block, refused: its entity comes back with the server's latest attachments.
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            assert_eq!(synced(game), None);
            sync(game, "second");
            let click = sequence(game);
            ack(game, click);
            assert_eq!(count(game, AT), Some(1));
            assert_eq!(synced(game).as_deref(), Some("second"));
            // Queries find them on the entity there now, not on the prediction's.
            let level = game.level(&game.remote.as_ref().unwrap().level).unwrap();
            let entity = game.block_entity(level, AT).unwrap();
            let rows = game.attachment_query("predict", "second");
            let holders: Vec<_> = (rows.query(&SECOND).unwrap().iter())
                .map(|row| row.unwrap().holder)
                .collect();
            assert_eq!(holders, [mod_api::AttachmentHolder::BlockEntity(entity)]);

            // More updates than are kept: none of the fields is lost.
            predict_machine(callbacks, world.stone, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            for n in 0..200 {
                let field = if n == 0 { "early" } else { "count" };
                game.handle_packet(C::BlockEntityData(play::BlockEntityData {
                    pos: AT,
                    kind: 0,
                    tag: Tag::Compound([(field.into(), Tag::Int(n))].into()),
                }))
                .unwrap();
            }
            ack(game, click);
            assert_eq!(count(game, AT), Some(199));
            let Some(BlockEntity::Mod(entity)) = game.world.block_entities.get(&key) else {
                panic!("the entity");
            };
            assert_eq!(entity.nbt.get(&"early".into()), Some(&Tag::Int(0)));

            // An entity only the prediction made goes with it.
            let dirt = World::api(world.dirt);
            callbacks.on("use_item", move |host| {
                host.predict_block(above, dirt).unwrap()
            });
            assert!(game.remote_use_item(Hand::Main));
            assert!(game.world.block_entities.contains_key(&(1, 65, 1)));
            let click = sequence(game);
            ack(game, click);
            assert!(!game.world.block_entities.contains_key(&(1, 65, 1)));
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_later_clicks_guess_stands_until_its_own_answer() {
    with_client(
        "a_later_clicks_guess_stands_until_its_own_answer",
        |game, callbacks, world| {
            for (n, left) in [(2, 7), (3, 6)] {
                callbacks.on("right_click_block", move |host| {
                    host.predict_block_entity_data(AT, counted(n)).unwrap();
                    host.predict_inventory_slot(0, api_sticks(left)).unwrap();
                });
                assert!(game.remote_use_item_on(Hand::Main));
            }
            let second = sequence(game);
            assert_eq!((count(game, AT), held(game)), (Some(3), sticks(6)));
            // The first click was done, the second refused. The held stack is the answer a use
            // waits for, so a later one isn't taken for it.
            game.remote.as_mut().unwrap().unpredicted_use[0] = true;
            server_data(game, AT, 2);
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 7)));
            ack(game, second - 1);
            assert_eq!((count(game, AT), held(game)), (Some(3), sticks(6)));
            ack(game, second);
            assert_eq!((count(game, AT), held(game)), (Some(2), sticks(7)));
            assert_eq!(block(game, AT), world.stone);
            assert!(!game.remote.as_ref().unwrap().unpredicted_use[0]);

            // So does a block both clicks predict alike.
            for _ in 0..2 {
                let dirt = World::api(world.dirt);
                callbacks.on("right_click_block", move |host| {
                    host.predict_block(AT, dirt).unwrap();
                });
                assert!(game.remote_use_item_on(Hand::Main));
            }
            let second = sequence(game);
            ack(game, second - 1);
            assert_eq!(block(game, AT), world.dirt);
            ack(game, second);
            assert_eq!((block(game, AT), count(game, AT)), (world.stone, Some(2)));

            // The air use's own sequence serves its callback, and a block placed there takes data.
            let above = [1, 65, 1];
            let dirt = World::api(world.dirt);
            callbacks.on("use_item", move |host| {
                host.predict_block(above, dirt).unwrap();
                host.predict_block_entity_data(above, counted(9)).unwrap();
            });
            assert!(game.remote_use_item(Hand::Main));
            let placed = sequence(game);
            assert_eq!(count(game, above), Some(9));
            server_block(game, above, world.dirt);
            ack(game, placed);
            assert_eq!(block(game, above), world.dirt);
            assert_eq!(count(game, above), None, "the server sent no data");
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_use_over_time_predicts_slots_and_settles_without_an_answer() {
    with_client(
        "a_use_over_time_predicts_slots_and_settles_without_an_answer",
        |game, callbacks, world| {
            let dirt = World::api(world.dirt);
            let left = Arc::new(Mutex::new(8));
            let counter = left.clone();
            callbacks.on("on_use_tick", move |host| {
                let mut left = counter.lock().unwrap();
                *left -= 1;
                host.predict_inventory_slot(0, api_sticks(*left)).unwrap();
                assert_eq!(
                    host.predict_block(AT, dirt),
                    Err(PredictionError::NoSequence)
                );
                assert_eq!(
                    host.predict_block_entity_data(AT, counted(5)),
                    Err(PredictionError::NoSequence)
                );
            });
            let stack = game.inventory[0].clone().unwrap();
            game.use_duration = 100;
            for ticks in 0..3 {
                game.item_on_use_tick(&stack, ticks);
            }
            assert_eq!(held(game), sticks(5));
            // Behind by two ticks: kept for later.
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 7)));
            assert_eq!(held(game), sticks(5));
            // Caught up: the slot is the server's again.
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 5)));
            server_slot(game, 0, Some(ItemStack::new("minecraft:stick", 4)));
            assert_eq!(held(game), sticks(4));

            // The server did nothing with the next tick: its stack comes back by itself.
            *left.lock().unwrap() = 4;
            game.item_on_use_tick(&stack, 3);
            assert_eq!(held(game), sticks(3));
            game.tick_callback_predictions();
            assert_eq!(held(game), sticks(3));
            game.ticks += 10;
            game.tick_callback_predictions();
            assert_eq!(held(game), sticks(4));

            // What the player put there since is not taken away.
            *left.lock().unwrap() = 4;
            game.item_on_use_tick(&stack, 4);
            game.inventory[0] = None;
            game.ticks += 10;
            game.tick_callback_predictions();
            assert_eq!(held(game), None);
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_call_that_cannot_be_predicted_is_refused_by_name() {
    with_client(
        "a_call_that_cannot_be_predicted_is_refused_by_name",
        |game, callbacks, world| {
            let dirt = World::api(world.dirt);
            let api: &mut dyn mod_api::ClientHost = game;
            assert_eq!(
                api.predict_block(AT, dirt),
                Err(PredictionError::OutsideUse)
            );
            assert_eq!(
                api.predict_block_entity_data(AT, counted(5)),
                Err(PredictionError::OutsideUse)
            );
            assert_eq!(
                api.predict_inventory_slot(0, None),
                Err(PredictionError::OutsideUse)
            );
            callbacks.on("right_click_block", move |host| {
                for pos in [[1, 64, 400], [1, 4000, 1]] {
                    let unloaded = Err(PredictionError::Unloaded { pos });
                    assert_eq!(host.predict_block(pos, dirt), unloaded);
                    assert_eq!(host.predict_block_entity_data(pos, counted(5)), unloaded);
                }
                let pos = [2, 64, 1];
                assert_eq!(
                    host.predict_block_entity_data(pos, counted(5)),
                    Err(PredictionError::NoBlockEntity { pos })
                );
                assert_eq!(
                    host.predict_inventory_slot(41, None),
                    Err(PredictionError::SlotOutOfRange { slot: 41, last: 40 })
                );
                let mut stack = api_sticks(1).unwrap();
                if stack.set_count(65).is_ok() {
                    assert!(matches!(
                        host.predict_inventory_slot(0, Some(stack)),
                        Err(PredictionError::Stack(_))
                    ));
                }
            });
            assert!(game.remote_use_item_on(Hand::Main));
            assert_eq!(block(game, AT), world.stone);
            assert_eq!((count(game, AT), held(game)), (Some(1), sticks(8)));
            let api: &mut dyn mod_api::ClientHost = game;
            assert_eq!(
                api.predict_inventory_slot(0, None),
                Err(PredictionError::OutsideUse),
                "the callback is over"
            );
        },
    );
}

#[test]
#[ignore = "daily"]
fn every_slot_is_numbered_as_the_servers_and_creative_sends_none() {
    with_client(
        "every_slot_is_numbered_as_the_servers_and_creative_sends_none",
        |game, callbacks, _| {
            game.set_mode_id(1);
            callbacks.on("right_click_block", |host| {
                for slot in 0..=40 {
                    host.predict_inventory_slot(slot, api_sticks(slot + 1))
                        .unwrap();
                }
            });
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            let predicted: Vec<_> = (game.inventory.iter())
                .chain(game.armor.iter().rev())
                .chain([&game.offhand])
                .map(|stack| stack.as_ref().map(|s| s.count))
                .collect();
            assert_eq!(predicted, (1..=41).map(Some).collect::<Vec<_>>());
            game.send_creative_slots();
            assert_eq!(callbacks.0.lock().unwrap().creative_packets, 0);
            // The server's word for a menu's slot and an inventory slot waits alike.
            server_slot(game, 36, Some(ItemStack::new("minecraft:stick", 60)));
            game.handle_packet(C::ContainerSetSlot(play::ContainerSetSlot {
                container: 0,
                state: 1,
                slot: 5,
                item: game.to_network(&Some(ItemStack::new("minecraft:stick", 59))),
            }))
            .unwrap();
            assert_eq!(game.armor[3].as_ref().map(|s| s.count), Some(37));
            assert_eq!(game.armor[0].as_ref().map(|s| s.count), Some(40));
            ack(game, click);
            assert_eq!(game.armor[3].as_ref().map(|s| s.count), Some(60));
            assert_eq!(game.armor[0].as_ref().map(|s| s.count), Some(59));
            assert_eq!(held(game), sticks(8));
            assert!(game.inventory[1..].iter().all(Option::is_none));
            assert!(game.offhand.is_none());
            game.send_creative_slots();
            assert_eq!(callbacks.0.lock().unwrap().creative_packets, 0);
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_column_sent_again_a_new_level_and_a_disconnect_end_predictions() {
    with_client(
        "a_column_sent_again_a_new_level_and_a_disconnect_end_predictions",
        |game, callbacks, world| {
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            callbacks.0.lock().unwrap().received.clear();
            server_data(game, AT, 39);
            assert!(callbacks.0.lock().unwrap().received.is_empty(), "held");
            server_column(game, world.dirt, 40);
            assert_eq!(count(game, AT), Some(40), "the column's own data");
            assert_eq!(received(callbacks), [39, 40].map(Tag::Int));
            ack(game, click);
            assert_eq!(block(game, AT), world.dirt, "the column's own block");
            server_data(game, AT, 41);
            assert_eq!(count(game, AT), Some(41), "nothing is held any more");

            // A world the player leaves but still views keeps the server's.
            predict_machine(callbacks, world.stone, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            server_data(game, AT, 42);
            assert_eq!((block(game, AT), count(game, AT)), (world.stone, Some(7)));
            assert_eq!(game.settle_callback_blocks(|_| true), [AT]);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(42)));

            // Out of view, the block entity and what waited for it go.
            predict_machine(callbacks, world.stone, 6);
            assert!(game.remote_use_item_on(Hand::Main));
            let forget = play::ForgetLevelChunk { pos: [0, 0] };
            game.handle_packet(C::ForgetLevelChunk(forget)).unwrap();
            assert!(
                game.remote
                    .as_ref()
                    .unwrap()
                    .callback_predictions
                    .data
                    .is_empty()
            );

            // A new level: the slot is the server's, and the old click's answer does nothing.
            super::tests::spawn_menu_test(game);
            assert_eq!(held(game), sticks(8));
            ack(game, click);
            assert_eq!(held(game), sticks(8));

            // Left in the middle of a callback's prediction.
            (game.world.chunks).insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            stand(game);
            server_block(game, AT, world.stone);
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            game.predicting(Some(9), |game| {
                game.remote = None;
                let api: &mut dyn mod_api::ClientHost = game;
                assert_eq!(
                    api.predict_inventory_slot(0, None),
                    Err(PredictionError::OutsideUse)
                );
            });
            assert!(game.remote.is_none());
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_respawn_in_the_same_level_puts_the_servers_block_entity_back() {
    with_client(
        "a_respawn_in_the_same_level_puts_the_servers_block_entity_back",
        |game, callbacks, world| {
            for (correction, settled) in [(None, 1), (Some(9), 9)] {
                predict_machine(callbacks, world.dirt, 7);
                assert!(game.remote_use_item_on(Hand::Main));
                let click = sequence(game);
                received(callbacks);
                if let Some(count) = correction {
                    server_data(game, AT, count);
                }
                assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(7)));
                // The level stays and its columns are not sent again.
                let dimension = game.remote.as_ref().unwrap().level.clone();
                game.handle_packet(C::Respawn(play::Respawn {
                    spawn: play::SpawnInfo {
                        dimension_type: 0,
                        dimension,
                        game_type: 0,
                        previous_game_type: None,
                        flat: true,
                        last_death: None,
                        portal_cooldown: 0,
                        sea_level: 63,
                    },
                    keep: 0,
                }))
                .unwrap();
                let servers = (world.stone, Some(settled));
                assert_eq!((block(game, AT), count(game, AT)), servers);
                let heard: Vec<_> = correction.into_iter().map(Tag::Int).collect();
                assert_eq!(received(callbacks), heard);
                ack(game, click);
                assert_eq!((block(game, AT), count(game, AT)), servers);
                stand(game);
            }
        },
    );
}

#[test]
#[ignore = "daily"]
fn an_old_clicks_answer_leaves_a_column_loaded_again_alone() {
    with_client(
        "an_old_clicks_answer_leaves_a_column_loaded_again_alone",
        |game, callbacks, world| {
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            received(callbacks);
            server_data(game, AT, 9);
            let forget = play::ForgetLevelChunk { pos: [0, 0] };
            game.handle_packet(C::ForgetLevelChunk(forget)).unwrap();
            let heard = received(callbacks);

            // The block changed while the column was out of view.
            server_column(game, world.dirt, 40);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(40)));
            ack(game, click);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(40)));
            assert_eq!(heard, [Tag::Int(9)], "accepted before the column left");
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_view_that_leaves_a_prediction_behind_ends_it_with_its_updates_heard() {
    with_client(
        "a_view_that_leaves_a_prediction_behind_ends_it_with_its_updates_heard",
        |game, callbacks, world| {
            let center = |game: &mut Game<'_>, x| {
                let center = play::SetChunkCacheCenter { x, z: 0 };
                game.handle_packet(C::SetChunkCacheCenter(center)).unwrap();
            };
            let radius = |game: &mut Game<'_>, distance| {
                let radius = play::Distance { distance };
                game.handle_packet(C::SetChunkCacheRadius(radius)).unwrap();
            };
            radius(game, 10);
            center(game, 0);
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            received(callbacks);
            server_data(game, AT, 9);
            center(game, 8);
            assert_eq!(received(callbacks), [], "still in view");

            // The column stays, out of view, as the server had it.
            center(game, 100);
            assert_eq!(received(callbacks), [Tag::Int(9)]);
            server_data(game, AT, 10);
            ack(game, click);
            center(game, 8);
            assert_eq!((block(game, AT), count(game, AT)), (world.stone, Some(9)));
            assert_eq!(received(callbacks), [], "10 came while it was out of view");

            // A smaller view drops the column.
            predict_machine(callbacks, world.dirt, 6);
            assert!(game.remote_use_item_on(Hand::Main));
            received(callbacks);
            server_data(game, AT, 11);
            radius(game, 2);
            assert_eq!(received(callbacks), [Tag::Int(11)]);
            assert_eq!(count(game, AT), None);
        },
    );
}

#[test]
#[ignore = "daily"]
fn more_updates_than_are_kept_end_the_prediction_and_are_each_heard() {
    with_client(
        "more_updates_than_are_kept_end_the_prediction_and_are_each_heard",
        |game, callbacks, world| {
            predict_machine(callbacks, world.dirt, 7);
            assert!(game.remote_use_item_on(Hand::Main));
            let click = sequence(game);
            received(callbacks);
            for n in 100..164 {
                server_data(game, AT, n);
            }
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(7)));
            assert_eq!(received(callbacks), [], "64 wait for the answer");
            server_data(game, AT, 164);
            assert_eq!((block(game, AT), count(game, AT)), (world.stone, Some(164)));
            let heard: Vec<_> = (100..=164).map(Tag::Int).collect();
            assert_eq!(received(callbacks), heard);
            // The server's next block shows at once, and the click's answer changes nothing.
            server_block(game, AT, world.dirt);
            server_data(game, AT, 165);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(165)));
            assert_eq!(held(game), sticks(7), "the slot waits for the answer");
            ack(game, click);
            assert_eq!((block(game, AT), count(game, AT)), (world.dirt, Some(165)));
            assert_eq!(held(game), sticks(8));
        },
    );
}

#[test]
#[ignore = "daily"]
fn a_block_back_before_the_answer_moves_the_player_out_as_the_answer_does() {
    with_client(
        "a_block_back_before_the_answer_moves_the_player_out_as_the_answer_does",
        |game, callbacks, world| {
            let air = BlockStateId(0);
            let position = |game: &Game<'_>| game.player.as_ref().unwrap().position;
            let center = |game: &mut Game<'_>, x| {
                let center = play::SetChunkCacheCenter { x, z: 0 };
                game.handle_packet(C::SetChunkCacheCenter(center)).unwrap();
            };
            let stood = position(game);
            let inside = Vec3::new(1.5, 64.0, 1.5);
            // The stone goes at once, and the player walks to where it was.
            let walk_in = |game: &mut Game<'_>| {
                server_block(game, AT, world.stone);
                game.player.as_mut().unwrap().position = stood;
                let gone = World::api(air);
                callbacks.on("right_click_block", move |host| {
                    host.predict_block(AT, gone).unwrap();
                });
                assert!(game.remote_use_item_on(Hand::Main));
                assert_eq!(block(game, AT), air);
                game.player.as_mut().unwrap().position = inside;
            };
            let too_many_updates = |game: &mut Game<'_>| {
                for n in 0..65 {
                    server_data(game, AT, n);
                }
            };

            walk_in(game);
            let click = sequence(game);
            ack(game, click);
            assert_eq!((block(game, AT), position(game)), (world.stone, stood));

            walk_in(game);
            too_many_updates(game);
            assert_eq!((block(game, AT), position(game)), (world.stone, stood));

            walk_in(game);
            center(game, 100);
            assert_eq!(position(game), stood, "the view left");
            center(game, 0);
            assert_eq!(block(game, AT), world.stone);

            // Another block of the server's while updates of the old one wait.
            walk_in(game);
            server_data(game, AT, 1);
            server_block(game, AT, world.dirt);
            assert_eq!((block(game, AT), position(game)), (world.dirt, stood));
            walk_in(game);
            server_data(game, AT, 1);
            server_block(game, AT, air);
            assert_eq!((block(game, AT), position(game)), (air, inside));

            // Teleported since: the remembered position is an old one.
            walk_in(game);
            stand(game);
            game.player.as_mut().unwrap().position = inside;
            too_many_updates(game);
            assert_eq!((block(game, AT), position(game)), (world.stone, inside));
        },
    );
}
