//! `block_destroy_as`: a block a mod has dug as another state takes that state's hardness and tool rule
//! (Create's copycat is dug as its material).

use horizon_client::{chunk::Chunk, motion::PlayerMotion};
use horizon_core::geometry::Vec3;
use std::sync::Arc;

/// With a listener that has every block dug as dirt, bare-handed progress on stone equals progress on dirt
/// (hardness 0.5, no tool needed: 1 / 0.5 / 30) and not stone's own (1 / 1.5 / 100).
#[test]
#[ignore = "daily"]
fn a_block_dug_as_another_state_takes_that_states_hardness_and_tool_rule() {
    use mod_api::{self, Flow, Hooks};
    struct AsDirt;
    #[mod_api::__subscriptions]
    impl Hooks for AsDirt {
        fn block_destroy_as(
            &self,
            host: &dyn mod_api::Host,
            event: &mut mod_api::BlockDestroyAsEvent<'_>,
        ) -> Flow {
            *event.destroy_as = host.block_state_id("minecraft:dirt");
            Flow::Continue
        }
    }
    let mods: mod_api::Mods =
        Arc::from([mod_api::ModEntry::new("dug-as-dirt", Box::new(AsDirt))]);
    mod_platform::__private::install(mods);
    super::native_entity_refs::tests::with_game(|game| {
        game.player = Some(PlayerMotion::new(game.motion, Vec3::new(4.5, 62.0, 4.5)).unwrap());
        game.player.as_mut().unwrap().ground.on_ground = true;
        game.creative = false;
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let registry = game.pack.assets.registry;
        let (stone, dirt) = (
            registry.default_state("minecraft:stone").unwrap(),
            registry.default_state("minecraft:dirt").unwrap(),
        );
        let pos = [5, 63, 4];
        game.world.set(pos[0], pos[1], pos[2], dirt).unwrap();
        let on_dirt = game.destroy_progress(pos);
        game.world.set(pos[0], pos[1], pos[2], stone).unwrap();
        let on_stone = game.destroy_progress(pos);
        assert_eq!(on_dirt, 1.0 / 0.5 / 30.0);
        assert_eq!(on_stone, on_dirt, "stone is dug as dirt");
        assert_ne!(on_stone, 1.0 / 1.5 / 100.0);
    });
}
