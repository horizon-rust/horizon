//! `ClientPredictionClientHost` from a wasm mod reaches the client with the state, data and stack
//! whole, and each refusal comes back by name (#30478).
use super::*;
use mod_api::prelude::*;
use mod_api::{
    BlockMetadata, BlockState, Compound, ItemStack, PredictionError, StackWriteError, Tag,
};
use std::cell::RefCell;

#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Block([i32; 3], BlockState),
    Data([i32; 3], Compound),
    Slot(u32, Option<ItemStack>),
}

/// A client that keeps what it is asked to predict and answers with the next of `answers`.
#[derive(Default)]
struct Client {
    asked: Vec<Asked>,
    answers: Vec<Result<(), PredictionError>>,
}
impl Client {
    fn ask(&mut self, asked: Asked) -> Result<(), PredictionError> {
        self.asked.push(asked);
        self.answers.remove(0)
    }
}
struct Register;
#[mod_api::__subscriptions]
impl Hooks for Register {
    fn register(&self, registrar: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
        registrar.block_key("test:machine");
        REGISTERED_ITEM.set(Some(registrar.item_key("minecraft:stone")));
    }
}
impl mod_api::Host for Client {}
mod_api::impl_host_areas!(Client);
impl mod_api::ClientHost for Client {}
mod_api::impl_client_host_areas!(Client, except(client_prediction));
impl ClientPredictionClientHost for Client {
    fn predict_block(&mut self, pos: [i32; 3], state: BlockState) -> Result<(), PredictionError> {
        self.ask(Asked::Block(pos, state))
    }
    fn predict_block_entity_data(
        &mut self,
        pos: [i32; 3],
        data: Compound,
    ) -> Result<(), PredictionError> {
        self.ask(Asked::Data(pos, data))
    }
    fn predict_inventory_slot(
        &mut self,
        slot: u32,
        stack: Option<ItemStack>,
    ) -> Result<(), PredictionError> {
        self.ask(Asked::Slot(slot, stack))
    }
}

#[test]
fn a_wasm_mods_predictions_reach_the_client_and_get_each_refusal_by_name() {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("test", Box::new(Register))].into();
    mod_api::testing::with_mods(mods.clone(), || {
        mod_api::__private::part_tests::install_parts_fixture(&mods).unwrap();
        let properties = std::collections::BTreeMap::new();
        mod_api::__private::resolve_block_keys(["test:machine"], |_| {
            horizon_mod_runtime::block_definitions::BlockDefinition::new(&[&properties], 0)
                .map_err(|e| format!("{e:?}"))
        })
        .unwrap();
        let blocks = mod_api::__private::block_definitions().unwrap();
        let machine = mod_api::__private::part_tests::block_key("test:machine");
        predictions_cross(BlockState::from(blocks.of(machine, &[]).unwrap()));
    });
}

fn predictions_cross(state: BlockState) {
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
    let pos = [-30_000_000, -64, 7];
    let data = Compound::from([("count".into(), Tag::Int(7))]);
    let mut named = ItemStack::new(REGISTERED_ITEM.get().unwrap(), 3).unwrap();
    let owner = Tag::Compound(data.clone());
    named
        .set_components([("minecraft:custom_data".into(), owner)].into())
        .unwrap();
    let cases = [
        (Asked::Block(pos, state.clone()), Ok(())),
        (
            Asked::Block(pos, state),
            Err(PredictionError::Unloaded { pos }),
        ),
        (Asked::Data(pos, data.clone()), Ok(())),
        (
            Asked::Data(pos, Compound::new()),
            Err(PredictionError::NoBlockEntity { pos }),
        ),
        (
            Asked::Data(pos, data.clone()),
            Err(PredictionError::NoSequence),
        ),
        (
            Asked::Data(pos, data),
            Err(PredictionError::Unloaded { pos }),
        ),
        (Asked::Slot(40, None), Ok(())),
        (Asked::Slot(5, Some(named)), Ok(())),
        (Asked::Slot(0, None), Err(PredictionError::OutsideUse)),
        (
            Asked::Slot(41, None),
            Err(PredictionError::SlotOutOfRange { slot: 41, last: 40 }),
        ),
        (
            Asked::Slot(3, None),
            Err(PredictionError::Stack(StackWriteError::CountExceeded {
                maximum: 16,
            })),
        ),
        (Asked::Slot(4, None), Err(PredictionError::Unavailable)),
    ];
    let mut client = Client {
        answers: cases.iter().map(|(_, answer)| answer.clone()).collect(),
        ..Client::default()
    };
    let mut frame = boundary::Frame::default();
    frame.set_client_host_mut(&mut client);
    let mut cx = boundary::Cx::default();
    cx.frames.push(frame);
    let cx = RefCell::new(cx);
    guest::set_transport(Some(Rc::new(move |id, bytes| {
        let mut out = Writer::new();
        // SAFETY: client and its frame remain live for this synchronous transport.
        unsafe { boundary::serve(id, &mut *cx.borrow_mut(), bytes, &mut out) }.unwrap();
        out.into_bytes()
    })));
    for (asked, answer) in &cases {
        let given = match asked.clone() {
            Asked::Block(pos, state) => guest::Guest.predict_block(pos, state),
            Asked::Data(pos, data) => guest::Guest.predict_block_entity_data(pos, data),
            Asked::Slot(slot, stack) => guest::Guest.predict_inventory_slot(slot, stack),
        };
        assert_eq!(given, *answer);
    }
    guest::set_transport(None);
    let sent: Vec<_> = cases.into_iter().map(|(asked, _)| asked).collect();
    assert_eq!(client.asked, sent);
}
