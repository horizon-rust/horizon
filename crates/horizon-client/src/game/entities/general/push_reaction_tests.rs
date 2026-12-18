//! A mod's general entity type says what a piston does to it
//! (`Registrar::set_general_entity_push_reaction`): `Ignore` makes the engine's pistons pass
//! through its rows and the `entity_piston_push_reaction` host read answers `ignore`; a type that
//! did not say stays `normal`.
use super::*;
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::chunk::Chunk;
use mod_api::{
    EntityRef,
    EntitySpawn, GeneralEntityCategory, GeneralPushReaction, GeneralSavePolicy, Hooks, LevelRef,
    Registrar, SpawnBody,
};

struct Declare;

#[mod_api::__subscriptions]
impl Hooks for Declare {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        for path in ["contraption", "label"] {
            r.declare_general_entity(
                path,
                GeneralEntityCategory::Misc,
                1.0,
                1.0,
                GeneralSavePolicy::NoSave,
                true,
                8,
                3,
                1,
                &[],
            )
            .unwrap();
        }
        r.set_general_entity_push_reaction("contraption", GeneralPushReaction::Ignore)
            .unwrap();
    }
}

#[test]
#[ignore = "daily"]
fn a_general_type_that_ignores_pistons_is_ignored_by_the_engine_and_the_host_read() {
    mod_platform::__private::initialize().expect("test registration requires the mod API runtime");
    let _phase = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::Registration);
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new("mymod", Box::new(Declare))].into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            game.options.dedicated = Some(Vec::new());
            game.native_level_opened(crate::game::Dim::Overworld);
            game.build_registries();
            game.reset_entity_residency();
            game.world
                .chunks
                .insert((0, 0), std::sync::Arc::new(Chunk::empty(0, 0)));
            let _world = mod_api::__private::PhaseOwner::scope(mod_api::__private::ModPhase::World);
            let level: LevelRef = game.level(game.dim.id()).unwrap();
            let mut spawn = |kind: &str, x: f64| {
                game.level_spawn_entity(
                    level,
                    kind,
                    [x, 64.0, 0.5],
                    &EntitySpawn::new(SpawnBody::General),
                )
                .expect("a declared type in a loaded chunk spawns")
            };
            let contraption = spawn("mymod:contraption", 0.5);
            let label = spawn("mymod:label", 2.5);
            let rows = &game.resident_entities.general.rows;
            let by = |e: EntityRef| rows.iter().find(|r| r.id == e.id()).unwrap();
            assert_eq!(
                by(contraption).get_piston_push_reaction(),
                PushReaction::IgnoreEntity
            );
            assert_eq!(by(label).get_piston_push_reaction(), PushReaction::PushPull);
            assert_eq!(
                game.entity_piston_push_reaction(contraption),
                Some("ignore")
            );
            assert_eq!(game.entity_piston_push_reaction(label), Some("normal"));
        })
    });
}
