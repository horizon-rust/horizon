use super::*;

impl Game<'_> {
    /// `CampfireBlock.makeParticles` is about to make a lit campfire's smoke at `pos` (its
    /// cosy or signal smoke column, a few puffs a tick, and the twenty puffs of a doused
    /// campfire): `smoke` starts true, and a mod sets it false to make none. `above` is the
    /// block state on top of the campfire, which is what Java mods test (Farm & Charm's
    /// `suppress_campfire_smoke_particles` tag: a cooking pot on the fire). The smoke over
    /// a cooking item is not `makeParticles` and stays. Client-side.
    pub(in crate::game) fn native_campfire_smoke(
        &self,
        pos: [i32; 3],
        above: BlockStateId,
        smoke: &mut bool,
    ) {
        self.fire_campfire_smoke(pos, above, smoke);
    }

    /// Whether the campfire at `pos` makes its smoke, as the mods' `campfire_smoke` answers;
    /// true with no listener, without looking anything up.
    pub(in crate::game) fn campfire_makes_smoke(&self, pos: [i32; 3]) -> bool {
        if !mod_api::__private::listened(mod_api::HookId::CampfireSmoke) {
            return true;
        }
        let above = self.world.block(pos[0], pos[1] + 1, pos[2]);
        let mut smoke = true;
        self.native_campfire_smoke(pos, above, &mut smoke);
        smoke
    }
}

#[cfg(test)]
mod tests {
    use mod_api::{ClientHost, Hooks, ModEntry};
    use mod_platform::testing::with_mods;
    use std::sync::{Arc, Mutex};

    type Heard = Arc<Mutex<Vec<([i32; 3], String)>>>;

    /// Records what it is asked and keeps the campfires at x = 1 from smoking.
    struct NoSmokeAtOne(Heard);
    #[mod_api::__subscriptions]
    impl Hooks for NoSmokeAtOne {
        fn campfire_smoke(&self, host: &dyn ClientHost, event: &mut mod_api::CampfireSmokeEvent) {
            let above = host.block_state_string(event.above).unwrap_or_default();
            let block = above.split('[').next().unwrap_or_default().to_owned();
            self.0.lock().unwrap().push((event.pos, block));
            if event.pos[0] == 1 {
                event.smoke = false;
            }
        }
    }

    /// With no listener every campfire smokes; a mod hears the campfire's position and the
    /// state on top of it, and its false answer stops that campfire's smoke only.
    #[test]
    #[ignore = "daily"]
    fn a_mod_stops_one_campfires_smoke() {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            assert!(game.campfire_makes_smoke([1, 64, 0]));
        });
        let heard: Heard = Arc::default();
        let mods: mod_api::Mods = vec![ModEntry::new(
            "no-smoke",
            Box::new(NoSmokeAtOne(Arc::clone(&heard))),
        )]
        .into();
        let mut above = Vec::new();
        with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                assert!(!game.campfire_makes_smoke([1, 64, 0]));
                assert!(game.campfire_makes_smoke([0, 64, 0]));
                let name = |x: i32| {
                    let id = game.world.block(x, 65, 0);
                    game.pack
                        .assets
                        .registry
                        .state(id)
                        .map(|s| s.name.to_string())
                        .unwrap_or_default()
                };
                above = vec![name(1), name(0)];
            });
        });
        assert_eq!(
            *heard.lock().unwrap(),
            [
                ([1, 64, 0], above[0].clone()),
                ([0, 64, 0], above[1].clone())
            ]
        );
    }
}
