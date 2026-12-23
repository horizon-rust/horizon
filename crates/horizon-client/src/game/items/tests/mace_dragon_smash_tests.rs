//! `Player.itemAttackInteraction` on an `EnderDragonPart`: the weapon's `hurtEnemy` and
//! `postHurtEnemy` run for the part's `parentMob`, so a mace smash is a whole smash (#27322).
use crate::game::{
    dragon::{Dragon, SPECIAL},
    native_entity_refs::tests::with_game,
};
use horizon_client::{items::ItemStack, mobs::Mob, motion::PlayerMotion};
use horizon_core::geometry::Vec3;

#[test]
#[ignore = "daily"]
fn a_smash_on_a_dragon_part_stops_the_fall_and_pushes_the_mobs_around_the_dragon() {
    with_game(|game| {
        let dragon_at = Vec3::new(8.0, 64.0, 8.0);
        let mut dragon = Dragon::new(dragon_at, 0.0, 0);
        dragon.id = 225_100;
        game.dragon.replace(dragon);
        let kind = game.res.mob_types().get("minecraft:zombie").unwrap();
        let zombie = Mob::new(900, kind.clone(), Vec3::new(10.0, 64.0, 8.0), 0.0);
        game.mobs.push(zombie);
        let mut body = PlayerMotion::new(game.motion, Vec3::new(8.0, 68.0, 8.0)).unwrap();
        body.velocity = Vec3::new(0.0, -1.0, 0.0);
        body.fall_distance = 6.0;
        game.player = Some(body);
        game.creative = false;
        game.inventory[game.selected] = Some(ItemStack::new("minecraft:mace", 1));
        game.attack_ticks = 100;
        game.audio.capture = Some(Vec::new());

        assert!(game.strike_dragon(SPECIAL));

        let player = game.player.as_ref().unwrap();
        assert_eq!(player.velocity.y, f64::from(0.01_f32), "the fall stops");
        assert_eq!(player.fall_distance, 0.0, "postHurtEnemy resets the fall");
        assert_eq!(
            player.impulse.impact_position,
            Some(Vec3::new(8.0, 68.0, 8.0)),
            "fall damage is waived from where the hit landed"
        );
        // MaceItem.getKnockbackPower two blocks away after a fall of more than five:
        // (3.5 - 2) * 0.7 * 2 along x, and 0.7 up.
        let pushed = game.mobs.iter().find(|m| m.id == 900).unwrap().velocity;
        assert!((pushed.x - 2.1).abs() < 1e-6, "{pushed:?}");
        assert_eq!(pushed.y, f64::from(0.7_f32));
        let smashes = game
            .audio
            .capture
            .iter()
            .flatten()
            .filter(|sound| sound.event == "minecraft:item.mace.smash_air")
            .count();
        assert_eq!(smashes, 1, "the dragon is never on the ground");
        let mace = game.inventory[game.selected].as_ref().unwrap();
        assert_eq!(mace.damage, 1, "one hit wears the mace once");
    });
}
