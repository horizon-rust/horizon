//! A real guest registration, including the host-issued keys going back over the wire.
use super::*;
use mod_api::{FluidBecomes, FluidInteraction, FluidNeighbour, FluidProduct, WorldFluid};

thread_local! {
    // All loopback cases share a generated guest. Do not add fluid requests to
    // fixtures which deliberately resolve only their own small registries.
    static REGISTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) struct FluidInteractionHooks;
impl FluidInteractionHooks {
    pub(super) fn register(
        &self,
        registrar: &mut dyn mod_api::Registrar,
        cx: &mod_api::RegistrationContext,
    ) {
        if !REGISTER.get() {
            return;
        }
        let oil = registrar.declare_world_fluid("oil", WorldFluid::default());
        let acid = registrar.declare_world_fluid("acid", WorldFluid::default());
        let stone = registrar.block_key("minecraft:stone");
        registrar.fluid_interaction(
            oil,
            FluidInteraction::new(
                FluidNeighbour::Fluid(acid),
                FluidBecomes::by_source(stone, oil),
            )
            .below(),
        );
        registrar.fluid_interaction(
            acid,
            FluidInteraction::new(FluidNeighbour::Block(stone), FluidBecomes::always(oil)),
        );
    }
}

#[test]
fn wire_loopback_fluid_interactions_keep_the_registered_pair_and_products() {
    REGISTER.set(true);
    let mods = [mod_api::ModEntry::new(
        "wire_test",
        Box::<WasmMod>::default(),
    )];
    mod_api::__private::part_tests::install_parts_fixture(&mods).unwrap();
    REGISTER.set(false);
    mod_api::__private::resolve_fluids(&[], &[]).unwrap();
    let oil = mod_api::__private::fluid_key("wire_test:oil").unwrap();
    let acid = mod_api::__private::fluid_key("wire_test:acid").unwrap();
    let rules = mod_api::__private::declared_fluid_interactions();
    let [(owner, source, down), (_, other, side)] = &*rules else {
        panic!("expected one downward and one side reaction");
    };
    assert_eq!((*owner, *source, *other), ("wire_test", oil, acid));
    assert!(down.below);
    assert_eq!(down.neighbour, FluidNeighbour::Fluid(acid));
    let FluidProduct::Block(block) = down.becomes.source else {
        panic!("source should leave stone");
    };
    assert_eq!(
        mod_api::__private::block_key_id(block),
        Some("minecraft:stone")
    );
    assert_eq!(down.becomes.flowing, FluidProduct::Fluid(oil));
    assert!(!side.below);
    assert_eq!(side.neighbour, FluidNeighbour::Block(block));
    assert_eq!(side.becomes, FluidBecomes::always(oil));
}
