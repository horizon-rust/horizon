//! The SDK of c666da0ce8 had `facing` in `ModContainer` and `ModEnergyBuffer`; the API declares it
//! by calls of its own now. A mod built with that SDK still turns its faces.
use super::*;
use mod_api::wire::published;
use mod_api::{BlockKey, Registrar, RegistrationContext};

/// Makes the calls such a mod makes, by the bytes it sends.
struct OlderMod;
#[mod_api::__subscriptions]
impl Hooks for OlderMod {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let keys = ["older:turned", "older:fixed"].map(|block| (block, r.block_key(block)));
        for (block, key) in keys {
            let facing = (block == "older:turned").then(|| "facing".to_owned());
            let container = published::ModContainer {
                slots: 3,
                faces: Default::default(),
                inputs: vec![0],
                outputs: vec![1],
                menu: None,
                facing: facing.clone(),
            };
            let energy = published::ModEnergyBuffer {
                capacity: 1000,
                max_insert: 10,
                max_extract: 20,
                insert_faces: [true, false, false, false, false, false],
                extract_faces: [false; 6],
                facing,
            };
            assert!(send(r, "block_container", key, container).is_empty());
            assert!(send(r, "block_energy", key, energy).is_empty());
        }
    }
}

fn send(r: &mut dyn Registrar, call: &str, key: BlockKey, sent: impl mod_api::wire::Wire) -> Vec<u8> {
    // The published SDK is of wire revision 3.
    let mut bytes = Writer::for_revision(3);
    bytes.put(&key);
    bytes.put(&sent);
    ask("Registrar", call, bytes, |frame| frame.set_registrar_mut(r))
}

fn ask(
    owner: &str,
    call: &str,
    bytes: Writer,
    resource: impl FnOnce(&mut boundary::Frame),
) -> Vec<u8> {
    let module = WasmMod::default();
    let mut cx = Box::new(boundary::Cx::default());
    let mut frame = boundary::Frame::default();
    resource(&mut frame);
    cx.frames.push(frame);
    cx.module = &module;
    let pointer = &mut *cx as *mut boundary::Cx;
    let _root = unsafe { boundary::resource_scope(pointer, true) };
    let _scope = unsafe { boundary::resource_scope(pointer, false) };
    let id = boundary::import_id(owner, call).unwrap();
    let mut out = Writer::for_revision(3);
    unsafe { boundary::serve(id, pointer, bytes.bytes(), &mut out) }.unwrap();
    out.into_bytes()
}

struct World;
impl mod_api::Host for World {}
mod_api::impl_host_areas!(World);

#[test]
fn an_older_mods_containers_and_energy_turn_with_the_facing_it_sends() {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("older", Box::new(OlderMod))].into();
    mod_api::__private::install(mods.clone());
    mod_api::__private::part_tests::install_parts_fixture(&mods).unwrap();
    use mod_api::__private::parts_installation as installed;
    let container = installed::block_container("older:turned").unwrap();
    assert_eq!((container.slots, container.outputs), (3, vec![1]));
    let energy = installed::block_energy("older:turned").unwrap();
    assert_eq!((energy.max_insert, energy.max_extract), (10, 20));
    for (block, facing) in [("older:turned", Some("facing")), ("older:fixed", None)] {
        assert_eq!(installed::block_container_facing(block).as_deref(), facing);
        assert_eq!(installed::block_energy_facing(block).as_deref(), facing);
        // And it reads its declarations back as it made them.
        let read = |call: &str| {
            let mut bytes = Writer::for_revision(3);
            bytes.put(block);
            ask("CapabilityProviders", call, bytes, |frame| {
                frame.set_host(&World)
            })
        };
        let answer = read("block_container");
        let answer: Option<published::ModContainer> =
            Reader::for_revision(&answer, 3).take().unwrap();
        assert_eq!(answer.unwrap().facing.as_deref(), facing);
        let answer = read("block_energy");
        let answer: Option<published::ModEnergyBuffer> =
            Reader::for_revision(&answer, 3).take().unwrap();
        assert_eq!(answer.unwrap().facing.as_deref(), facing);
    }
}
