use crate::clean_idle::{them, you, Action, Idle, Joint, Joint::*, Prop};
use crate::clean_props::{cube, held, part, skinned, small, sprite, strip, Hands, Props, GROUND};
use crate::clean_sparks::{tinted, Out};
use crate::clean_sprite::Shape;
use glam::{EulerRot, Mat4, Vec3};
use horizon_cosmetics::{Part, Texture};
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

const FLIGHT: f32 = 0.35;
const RED: [f32; 3] = [255., 40., 40.];
const WHITE: [f32; 3] = [255.; 3];
const TNT_AT: [f32; 2] = [16., 9.];
const SNOW_AT: f32 = 42.;
const SNOW: f32 = 10.;

pub(super) const DOG: Action = Action {
    moves: &[
        (
            MobX,
            &[
                [0., 66.],
                [2.2, 22.],
                [6.2, 22.],
                [7.6, -20.],
                [9., 22.],
                [10.9, 22.],
                [12.7, 80.],
            ],
        ),
        (
            MobZ,
            &[[0., 0.], [6.2, 0.], [6.9, 14.], [8.3, -14.], [9., 0.]],
        ),
        (
            MobTurn,
            &[
                [0., -80.],
                [6.1, -80.],
                [6.5, -125.],
                [6.9, -90.],
                [7.6, 0.],
                [8.3, 90.],
                [8.8, 140.],
                [9.3, 280.],
                [10.7, 280.],
                [11.1, 445.],
            ],
        ),
        (
            MobSit,
            &[
                [0., 0.],
                [2.3, 0.],
                [2.6, 1.],
                [4., 1.],
                [4.15, 0.],
                [4.8, 0.],
                [5., 1.],
                [5.9, 1.],
                [6.15, 0.],
                [9.3, 0.],
                [9.6, 1.],
                [10.5, 1.],
                [10.75, 0.],
            ],
        ),
        (
            MobLift,
            &[
                [0., 0.],
                [4.1, 0.],
                [4.27, 5.],
                [4.44, 0.],
                [4.61, 5.],
                [4.78, 0.],
            ],
        ),
        (
            MobTilt,
            &[
                [0., 0.],
                [2.6, 0.],
                [2.85, 24.],
                [3.3, 24.],
                [3.5, -20.],
                [3.8, -20.],
                [4., 0.],
            ],
        ),
        (
            HeadYaw,
            &[
                [0., 0.],
                [0.6, 0.],
                [0.9, -42.],
                [1.4, -42.],
                [1.8, 0.],
                [6.3, 0.],
                [6.8, 8.],
                [7.5, 62.],
                [8.3, 0.],
                [8.9, -40.],
                [9.4, 0.],
                [11.2, 0.],
                [11.6, -30.],
                [12.9, 0.],
            ],
        ),
        (
            Turn,
            &[
                [0., 0.],
                [1.4, 0.],
                [1.8, -45.],
                [6.2, -45.],
                [6.7, 0.],
                [8.8, 0.],
                [9.3, -45.],
                [10.9, -45.],
                [11.4, 0.],
            ],
        ),
        (
            HeadPitch,
            &[
                [0., 0.],
                [2.4, 0.],
                [2.8, 22.],
                [5.9, 22.],
                [6.3, 0.],
                [9.3, 0.],
                [9.6, 20.],
                [10.6, 20.],
                [11., 0.],
            ],
        ),
        (
            Crouch,
            &[[0., 0.], [2.4, 0.], [2.8, 1.], [5.9, 1.], [6.2, 0.]],
        ),
        (
            RightArm,
            &[
                [0., 0.],
                [2.2, 0.],
                [2.7, -66.],
                [3.9, -66.],
                [4.3, 0.],
                [4.7, 0.],
                [5., -64.],
                [5.2, -50.],
                [5.4, -64.],
                [5.6, -50.],
                [5.8, -64.],
                [6.2, 0.],
            ],
        ),
        (
            RightOut,
            &[
                [0., 0.],
                [11.1, 0.],
                [11.4, 145.],
                [11.6, 118.],
                [11.8, 145.],
                [12., 118.],
                [12.2, 145.],
                [12.4, 118.],
                [12.9, 0.],
            ],
        ),
    ],
    props: &[(Prop::Bone, 2.1, 3.95), (Prop::Dog, 0.12, 12.6)],
    beats: &[3.95, 5., 9.7],
    sounds: &[
        them(0.9, "entity.wolf.ambient", 0.5),
        them(2.7, "entity.wolf.whine", 0.5),
        you(3.95, "entity.item.pickup", 0.2),
        them(4.15, "entity.wolf.ambient", 0.5),
        them(4.66, "entity.wolf.ambient", 0.5),
        them(5.15, "entity.wolf.pant", 0.5),
        them(7.7, "entity.wolf.ambient", 0.5),
        them(9.7, "entity.wolf.pant", 0.5),
        them(11.2, "entity.wolf.ambient", 0.5),
    ],
    feet: Some(("entity.wolf.step", 0.42)),
};

pub(super) const FIGHT: Action = Action {
    moves: &[
        (
            MobX,
            &[
                [0., 66.],
                [3.4, 21.],
                [3.5, 21.],
                [3.75, 31.],
                [4.4, 21.],
                [4.5, 21.],
                [4.75, 31.],
                [5.4, 21.],
                [5.5, 21.],
                [5.8, 33.],
            ],
        ),
        (MobTurn, &[[0., -75.]]),
        (
            MobLift,
            &[
                [0., 0.],
                [3.5, 0.],
                [3.62, 3.5],
                [3.75, 0.],
                [4.5, 0.],
                [4.62, 3.5],
                [4.75, 0.],
                [5.5, 0.],
                [5.65, 5.],
                [5.8, 0.],
            ],
        ),
        (MobRoll, &[[0., 0.], [5.7, 0.], [6.15, 90.]]),
        (
            HeadYaw,
            &[[0., 0.], [0.9, 0.], [1.15, -42.], [1.6, -42.], [1.9, 0.]],
        ),
        (
            Lift,
            &[
                [0., 0.],
                [1.15, 0.],
                [1.3, 1.5],
                [1.45, 0.],
                [7.8, 0.],
                [7.98, 1.4],
                [8.16, 0.],
                [8.24, 0.],
                [8.42, 1.4],
                [8.6, 0.],
            ],
        ),
        (
            Turn,
            &[[0., 0.], [1.5, 0.], [1.85, -45.], [7.2, -45.], [7.7, 0.]],
        ),
        (
            Slide,
            &[
                [0., 0.],
                [3.35, 0.],
                [3.52, 5.],
                [3.9, 0.],
                [4.35, 0.],
                [4.52, 5.],
                [4.9, 0.],
                [5.35, 0.],
                [5.52, 6.],
                [6.2, 0.],
            ],
        ),
        (
            RightArm,
            &[
                [0., 0.],
                [1.7, 0.],
                [2.2, -55.],
                [3.1, -55.],
                [3.36, -160.],
                [3.52, -40.],
                [3.95, -55.],
                [4.1, -55.],
                [4.36, -160.],
                [4.52, -40.],
                [4.95, -55.],
                [5.1, -55.],
                [5.36, -170.],
                [5.52, -34.],
                [7.2, -34.],
                [7.7, -165.],
                [8.6, -165.],
                [9.2, 0.],
            ],
        ),
        (
            LeftOut,
            &[
                [0., 0.],
                [1.15, 0.],
                [1.3, -40.],
                [1.6, 0.],
                [7.5, 0.],
                [7.9, -130.],
                [8.5, -130.],
                [9., 0.],
            ],
        ),
        (
            HeadPitch,
            &[
                [0., 0.],
                [5.7, 0.],
                [6.1, 24.],
                [7., 24.],
                [7.5, -8.],
                [8.6, -8.],
                [9.1, 0.],
            ],
        ),
    ],
    props: &[(Prop::Sword, 1.75, 9.05), (Prop::Zombie, 0.12, 9.)],
    beats: &[3.5, 4.5, 5.5, 6.9],
    sounds: &[
        them(0.4, "entity.zombie.ambient", 0.7),
        you(1.75, "item.armor.equip_iron", 0.7),
        them(2.4, "entity.zombie.ambient", 0.7),
        you(3.5, "entity.player.attack.sweep", 1.),
        them(3.52, "entity.zombie.hurt", 0.8),
        you(4.5, "entity.player.attack.sweep", 1.),
        them(4.52, "entity.zombie.hurt", 0.8),
        you(5.5, "entity.player.attack.crit", 1.),
        them(5.55, "entity.zombie.death", 0.8),
        you(7.3, "entity.experience_orb.pickup", 0.2),
        you(7.42, "entity.experience_orb.pickup", 0.2),
        you(7.8, "entity.player.levelup", 0.6),
    ],
    feet: Some(("entity.zombie.step", 0.3)),
};

pub(super) const CHASE: Action = Action {
    moves: &[
        (
            Walk,
            &[
                [0., 0.],
                [1.4, 0.],
                [3.2, 13.],
                [3.4, 13.],
                [3.7, 24.],
                [3.9, 24.],
                [5.6, 72.],
                [6.3, 72.],
                [7.5, 46.],
            ],
        ),
        (
            MobX,
            &[
                [0., 36.],
                [1.1, 30.],
                [3.4, 30.],
                [5.3, 90.],
                [5.8, 90.],
                [7.6, 8.],
                [8.2, 8.],
                [8.9, 30.],
                [11.2, 30.],
                [11.7, 14.],
                [12.9, -20.],
            ],
        ),
        (
            MobZ,
            &[[0., 0.], [5.6, 0.], [6.2, 12.], [7.2, 12.], [7.6, 0.]],
        ),
        (
            MobTurn,
            &[
                [0., -70.],
                [1.2, -70.],
                [1.5, 45.],
                [2.4, 45.],
                [2.7, -50.],
                [3.35, -50.],
                [3.5, 85.],
                [5.35, 85.],
                [5.75, -85.],
                [7.6, -85.],
                [8.1, 85.],
                [8.9, 85.],
                [9.2, 20.],
                [11.1, 20.],
                [11.35, -85.],
            ],
        ),
        (
            MobLift,
            &[
                [0., 0.],
                [3.35, 0.],
                [3.55, 10.],
                [3.85, 0.],
                [8.4, 0.],
                [8.7, 11.],
                [8.95, 7.],
                [11.2, 7.],
                [11.4, 10.],
                [11.75, 0.],
            ],
        ),
        (
            MobHead,
            &[
                [0., 0.],
                [1.2, 0.],
                [1.35, 60.],
                [1.5, 0.],
                [1.65, 60.],
                [1.8, 0.],
                [2.2, 0.],
                [2.35, 60.],
                [2.5, 0.],
                [9.3, 0.],
                [9.45, 55.],
                [9.6, 0.],
                [9.75, 55.],
                [9.9, 0.],
            ],
        ),
        (
            HeadYaw,
            &[
                [0., 0.],
                [0.6, 0.],
                [0.9, -40.],
                [1.4, -40.],
                [1.7, 0.],
                [12.2, 0.],
                [12.35, 28.],
                [12.55, -28.],
                [12.75, 20.],
                [12.95, 0.],
            ],
        ),
        (
            Crouch,
            &[[0., 0.], [1.2, 0.], [1.5, 1.], [3.3, 1.], [3.45, 0.]],
        ),
        (
            RightArm,
            &[
                [0., 0.],
                [1.4, 0.],
                [1.8, -50.],
                [3.3, -50.],
                [3.5, -95.],
                [5.6, -95.],
                [6., 0.],
                [6.4, 0.],
                [6.7, -95.],
                [7.2, -95.],
                [7.5, -168.],
                [11.6, -168.],
                [12.2, 0.],
            ],
        ),
        (
            LeftArm,
            &[
                [0., 0.],
                [1.4, 0.],
                [1.8, -58.],
                [3.3, -58.],
                [3.5, -95.],
                [5.6, -95.],
                [6., 0.],
                [6.4, 0.],
                [6.7, -95.],
                [7.2, -95.],
                [7.5, -160.],
                [11.6, -160.],
                [12.2, 0.],
            ],
        ),
        (
            Fall,
            &[[0., 0.], [7.15, 0.], [7.5, 90.], [11.7, 90.], [12.25, 0.]],
        ),
        (
            HeadPitch,
            &[
                [0., 0.],
                [7.2, 0.],
                [7.5, -14.],
                [9.3, -14.],
                [9.45, 4.],
                [9.6, -14.],
                [9.75, 4.],
                [9.9, -14.],
                [11.7, -14.],
                [12.2, 0.],
            ],
        ),
    ],
    props: &[(Prop::Chicken, 0.12, 12.8)],
    beats: &[10.4, 7.42],
    sounds: &[
        them(0.5, "entity.chicken.ambient", 0.8),
        them(2.2, "entity.chicken.ambient", 0.8),
        them(3.4, "entity.chicken.hurt", 0.8),
        them(4.4, "entity.chicken.ambient", 0.8),
        them(6.5, "entity.chicken.ambient", 0.8),
        you(7.42, "entity.player.big_fall", 0.8),
        them(9.4, "entity.chicken.ambient", 0.8),
        them(10.4, "entity.chicken.egg", 0.8),
        them(11.4, "entity.chicken.ambient", 0.8),
    ],
    feet: Some(("entity.chicken.step", 0.6)),
};

pub(super) const BOOM: Action = Action {
    moves: &[
        (
            Walk,
            &[
                [0., 0.],
                [2., 0.],
                [3.7, 74.],
                [5.7, 74.],
                [7.7, 36.],
                [9.1, 36.],
                [10.1, 62.],
            ],
        ),
        (
            Turn,
            &[
                [0., 0.],
                [0.35, -30.],
                [1.9, -30.],
                [2.1, 0.],
                [7.6, 0.],
                [7.95, 74.],
                [12.3, 74.],
                [12.8, 0.],
            ],
        ),
        (
            RightArm,
            &[
                [0., 0.],
                [0.35, -20.],
                [0.6, -95.],
                [0.8, -40.],
                [1.2, 0.],
                [1.45, -62.],
                [1.6, -48.],
                [1.75, -66.],
                [2., 0.],
                [3.7, 0.],
                [3.95, -150.],
                [4.9, -150.],
                [5.3, 0.],
                [7.9, 0.],
                [8.15, -78.],
                [8.3, -60.],
                [8.45, -84.],
                [8.6, -60.],
                [8.75, -30.],
                [9.1, -20.],
                [9.4, -150.],
                [10.1, -90.],
                [11.8, -20.],
                [12.3, 0.],
            ],
        ),
        (
            LeftArm,
            &[
                [0., 0.],
                [3.7, 0.],
                [3.95, -150.],
                [4.9, -150.],
                [5.3, 0.],
                [9.1, 0.],
                [9.4, -140.],
                [10.1, -60.],
                [12.3, 0.],
            ],
        ),
        (
            RightYaw,
            &[[0., 0.], [3.7, 0.], [3.95, -22.], [4.9, -22.], [5.3, 0.]],
        ),
        (
            LeftYaw,
            &[[0., 0.], [3.7, 0.], [3.95, 22.], [4.9, 22.], [5.3, 0.]],
        ),
        (
            Crouch,
            &[
                [0., 0.],
                [1.2, 0.],
                [1.4, 1.],
                [1.85, 1.],
                [2., 0.],
                [3.75, 0.],
                [3.95, 1.],
                [4.9, 1.],
                [5.2, 0.],
            ],
        ),
        (
            HeadPitch,
            &[
                [0., 0.],
                [0.4, 18.],
                [1.9, 18.],
                [2.1, 0.],
                [3.75, 0.],
                [3.95, 24.],
                [4.9, 24.],
                [5.2, 0.],
                [7.8, 0.],
                [8.1, 24.],
                [8.7, 24.],
                [8.8, -10.],
                [9.2, 0.],
            ],
        ),
        (
            HeadYaw,
            &[
                [0., 0.],
                [5., 0.],
                [5.25, 62.],
                [5.7, 62.],
                [6., 0.],
                [12.3, 0.],
                [12.45, 26.],
                [12.65, -26.],
                [12.85, 18.],
                [13.05, 0.],
            ],
        ),
        (
            HeadRoll,
            &[
                [0., 0.],
                [10.2, 0.],
                [10.5, 16.],
                [10.9, -16.],
                [11.3, 12.],
                [11.7, 0.],
            ],
        ),
        (
            Lift,
            &[
                [0., 0.],
                [8.7, 0.],
                [8.82, 0.5],
                [8.95, 0.],
                [9.1, 0.],
                [9.5, 12.],
                [10.05, 0.],
            ],
        ),
        (Flip, &[[0., 0.], [9.1, 0.], [10.05, -360.]]),
        (
            Fall,
            &[[0., 0.], [9.5, 0.], [10.05, -90.], [11.7, -90.], [12.3, 0.]],
        ),
    ],
    props: &[(Prop::Flint, 1.1, 1.95), (Prop::Tnt, 0.7, 13.)],
    beats: &[1.7, 4.8, 8.7, 9.1],
    sounds: &[
        you(0.72, "block.grass.place", 0.8),
        you(1.66, "item.flintandsteel.use", 0.8),
        you(1.75, "entity.tnt.primed", 0.7),
        you(4.8, "block.fire.extinguish", 0.5),
        you(8.28, "block.grass.hit", 0.5),
        you(8.58, "block.grass.hit", 0.5),
        you(8.7, "entity.tnt.primed", 0.7),
        you(9.1, "entity.generic.explode", 1.1),
        you(9.16, "entity.player.hurt", 0.8),
        you(10.05, "entity.player.big_fall", 0.8),
    ],
    feet: None,
};

pub(super) const SNOWMAN: Action = Action {
    moves: &[
        (Walk, &[[0., 0.], [0.1, 0.], [1.1, 22.]]),
        (
            Turn,
            &[[0., 0.], [1., 0.], [1.4, -45.], [12.4, -45.], [12.9, 0.]],
        ),
        (
            RightArm,
            &[
                [0., 0.],
                [1.45, -20.],
                [1.75, -80.],
                [1.95, -40.],
                [2.3, -40.],
                [2.55, -88.],
                [2.75, -50.],
                [3.2, -60.],
                [3.45, -135.],
                [3.7, -80.],
                [4.1, 0.],
                [6.6, 0.],
                [6.8, -110.],
                [7., -88.],
                [7.15, -110.],
                [7.4, 0.],
                [7.6, -40.],
                [7.9, -170.],
                [8.05, -50.],
                [8.5, 0.],
                [9.6, 0.],
                [9.8, -120.],
                [10.3, -120.],
                [10.6, -60.],
                [11.6, 0.],
            ],
        ),
        (
            LeftArm,
            &[
                [0., 0.],
                [1.45, -20.],
                [1.75, -72.],
                [1.95, -40.],
                [2.3, -40.],
                [2.55, -80.],
                [2.75, -50.],
                [3.2, -60.],
                [3.45, -125.],
                [3.7, -80.],
                [4.1, 0.],
                [9.6, 0.],
                [9.8, -120.],
                [10.3, -120.],
                [10.6, -60.],
                [11.6, 0.],
            ],
        ),
        (
            RightOut,
            &[[0., 0.], [4.3, 0.], [4.5, 130.], [5.3, 130.], [5.6, 0.]],
        ),
        (
            LeftOut,
            &[[0., 0.], [4.3, 0.], [4.5, -130.], [5.3, -130.], [5.6, 0.]],
        ),
        (
            Crouch,
            &[[0., 0.], [1.35, 0.], [1.65, 1.], [2.2, 1.], [2.45, 0.]],
        ),
        (
            Lift,
            &[
                [0., 0.],
                [3.3, 0.],
                [3.45, 1.2],
                [3.6, 0.],
                [4.4, 0.],
                [4.58, 1.4],
                [4.76, 0.],
                [4.84, 0.],
                [5.02, 1.4],
                [5.2, 0.],
            ],
        ),
        (
            HeadPitch,
            &[
                [0., 0.],
                [1.5, 20.],
                [2.7, 8.],
                [3.4, -14.],
                [4., 0.],
                [6.52, 0.],
                [6.6, -34.],
                [6.85, 12.],
                [7.3, 0.],
                [9.72, 0.],
                [9.78, -20.],
                [10., -4.],
                [10.08, -24.],
                [10.3, -4.],
                [10.38, -30.],
                [11.5, 0.],
            ],
        ),
        (
            Slide,
            &[
                [0., 0.],
                [6.52, 0.],
                [6.62, -3.],
                [7.2, 0.],
                [9.72, 0.],
                [9.8, -2.],
                [10.1, -4.],
                [10.4, -6.],
                [11.9, 0.],
            ],
        ),
        (
            Fall,
            &[[0., 0.], [10.33, 0.], [10.7, -90.], [11.5, -90.], [12., 0.]],
        ),
        (
            HeadYaw,
            &[
                [0., 0.],
                [12., 0.],
                [12.15, 26.],
                [12.35, -26.],
                [12.55, 18.],
                [12.8, 0.],
            ],
        ),
        (MobX, &[[0., 42.], [10.9, 42.], [13.1, 88.]]),
        (
            MobTurn,
            &[
                [0., 0.],
                [4.3, 0.],
                [4.7, 24.],
                [5.1, -24.],
                [5.6, -62.],
                [10.5, -62.],
                [10.9, 80.],
            ],
        ),
        (
            MobLift,
            &[
                [0., 0.],
                [8.8, 0.],
                [8.95, 4.],
                [9.1, 0.],
                [9.25, 4.],
                [9.4, 0.],
                [10.55, 0.],
                [10.7, 5.],
                [10.85, 0.],
                [11.2, 0.],
                [11.4, 3.],
                [11.6, 0.],
                [11.8, 3.],
                [12., 0.],
                [12.2, 3.],
                [12.4, 0.],
            ],
        ),
        (
            MobTilt,
            &[[0., 0.], [8.35, 0.], [8.45, 20.], [8.6, -16.], [8.75, 0.]],
        ),
        (
            MobArms,
            &[
                [0., 0.],
                [6., 0.],
                [6.12, 60.],
                [6.25, -30.],
                [6.5, 0.],
                [9.3, 0.],
                [9.36, 60.],
                [9.46, -30.],
                [9.66, 60.],
                [9.76, -30.],
                [9.96, 60.],
                [10.06, -30.],
                [10.3, 0.],
            ],
        ),
    ],
    props: &[(Prop::Ball, 7.5, 8.), (Prop::Golem, 1.7, 13.)],
    beats: &[1.75, 2.55, 3.45, 3.95, 6.2, 8., 9.4, 9.7, 10.],
    sounds: &[
        you(1.75, "block.snow.place", 0.8),
        you(2.55, "block.snow.place", 0.8),
        you(3.45, "block.wood.place", 0.8),
        them(3.95, "block.snow.break", 0.8),
        them(6.2, "entity.snow_golem.shoot", 0.5),
        you(6.55, "block.snow.break", 0.8),
        you(6.57, "entity.player.hurt", 0.7),
        you(7.6, "block.snow.hit", 0.6),
        you(8., "entity.snowball.throw", 0.5),
        them(8.35, "block.snow.break", 0.8),
        them(8.37, "entity.snow_golem.hurt", 0.8),
        them(8.86, "block.wood.fall", 0.7),
        them(9.4, "entity.snow_golem.shoot", 0.5),
        them(9.7, "entity.snow_golem.shoot", 0.5),
        you(9.75, "block.snow.break", 0.8),
        them(10., "entity.snow_golem.shoot", 0.5),
        you(10.05, "block.snow.break", 0.8),
        you(10.35, "block.snow.break", 0.8),
        you(10.65, "entity.player.big_fall", 0.8),
        them(10.85, "block.snow.step", 0.4),
        them(11.6, "block.snow.step", 0.4),
        them(12., "block.snow.step", 0.4),
        them(12.4, "block.snow.step", 0.4),
    ],
    feet: None,
};

struct Limb {
    part: Part,
    at: Vec3,
}

type Box3 = ([f32; 2], [f32; 3], [f32; 3]);

fn limb(sheet: [f32; 2], at: [f32; 3], boxes: &[Box3]) -> Limb {
    let faces = boxes
        .iter()
        .flat_map(|(uv, from, size)| skinned(sheet, *uv, *from, *size));
    Limb {
        part: part(faces.collect()),
        at: at.into(),
    }
}

fn wolf() -> [Limb; 8] {
    let low = [64., 32.];
    let leg = |x, z| {
        limb(
            low,
            [x, 16., z],
            &[([0., 18.], [0., 0., -1.], [2., 8., 2.])],
        )
    };
    [
        limb(
            low,
            [-1., 13.5, -7.],
            &[
                ([0., 0.], [-2., -3., -2.], [6., 6., 4.]),
                ([16., 14.], [-2., -5., 0.], [2., 2., 1.]),
                ([16., 14.], [2., -5., 0.], [2., 2., 1.]),
                ([0., 10.], [-0.5, -0.02, -5.], [3., 3., 4.]),
            ],
        ),
        limb(
            low,
            [0., 14., 2.],
            &[([18., 14.], [-3., -2., -3.], [6., 9., 6.])],
        ),
        limb(
            low,
            [-1., 14., -3.],
            &[([21., 0.], [-3., -3., -3.], [8., 6., 7.])],
        ),
        limb(
            low,
            [-1., 12., 8.],
            &[([9., 18.], [0., 0., -1.], [2., 8., 2.])],
        ),
        leg(-2.5, 7.),
        leg(0.5, 7.),
        leg(-2.5, -4.),
        leg(0.5, -4.),
    ]
}

fn chicken() -> [Limb; 6] {
    let low = [64., 32.];
    let leg = |x| {
        limb(
            low,
            [x, 19., 1.],
            &[([26., 0.], [-1., 0., -3.], [3., 5., 3.])],
        )
    };
    [
        limb(
            low,
            [0., 15., -4.],
            &[
                ([0., 0.], [-2., -6., -2.], [4., 6., 3.]),
                ([14., 0.], [-2., -4., -4.], [4., 2., 2.]),
                ([14., 4.], [-1., -2., -3.], [2., 2., 2.]),
            ],
        ),
        limb(
            low,
            [0., 16., 0.],
            &[([0., 9.], [-3., -4., -3.], [6., 8., 6.])],
        ),
        limb(
            low,
            [-4., 13., 0.],
            &[([24., 13.], [0., 0., -3.], [1., 4., 6.])],
        ),
        limb(
            low,
            [4., 13., 0.],
            &[([24., 13.], [-1., 0., -3.], [1., 4., 6.])],
        ),
        leg(-2.),
        leg(1.),
    ]
}

fn zombie() -> [Limb; 6] {
    let tall = [64.; 2];
    let leg = |x| {
        limb(
            tall,
            [x, 12., 0.],
            &[([0., 16.], [-2., 0., -2.], [4., 12., 4.])],
        )
    };
    [
        limb(tall, [0.; 3], &[([0., 0.], [-4., -8., -4.], [8.; 3])]),
        limb(
            tall,
            [0.; 3],
            &[([16., 16.], [-4., 0., -2.], [8., 12., 4.])],
        ),
        limb(
            tall,
            [-5., 2., 0.],
            &[([40., 16.], [-3., -2., -2.], [4., 12., 4.])],
        ),
        limb(
            tall,
            [5., 2., 0.],
            &[([40., 16.], [-1., -2., -2.], [4., 12., 4.])],
        ),
        leg(-1.9),
        leg(1.9),
    ]
}

fn golem() -> [Limb; 5] {
    let tall = [64.; 2];
    let arm = |x, z| {
        limb(
            tall,
            [x, 6., z],
            &[([32., 0.], [-1., 0., -1.], [12., 2., 2.])],
        )
    };
    [
        limb(tall, [0., 4., 0.], &[([0., 0.], [-4., -8., -4.], [8.; 3])]),
        limb(
            tall,
            [0., 13., 0.],
            &[([0., 16.], [-5., -10., -5.], [10.; 3])],
        ),
        limb(
            tall,
            [0., 24., 0.],
            &[([0., 36.], [-6., -12., -6.], [12.; 3])],
        ),
        arm(-5., -1.),
        arm(5., 1.),
    ]
}

pub(super) struct Cast {
    wolf: ([Limb; 8], [Texture; 2]),
    chicken: ([Limb; 6], Texture),
    zombie: ([Limb; 6], [Texture; 2]),
    golem: ([Limb; 5], Texture),
    tnt: (Part, [Texture; 2]),
    snow: (Part, Texture),
    pumpkin: (Part, Texture),
    bone: (Part, Texture),
    sword: (Part, Texture),
    flint: (Part, Texture),
    ball: (Part, Texture),
    egg: (Part, Texture),
}

fn collared(wolf: &Texture, collar: &Texture) -> Option<Texture> {
    if wolf.rgba.len() != collar.rgba.len() {
        return None;
    }
    let mut out = wolf.clone();
    let band = collar.rgba.as_chunks::<4>().0;
    for (p, c) in out.rgba.as_chunks_mut::<4>().0.iter_mut().zip(band) {
        if c[3] >= 128 {
            p.copy_from_slice(&[(u32::from(c[0]) * 200 / 255) as u8, c[1] / 6, c[2] / 6, 255]);
        }
    }
    Some(out)
}

impl Cast {
    pub(super) fn from(read: &impl Fn(&str) -> Option<Texture>) -> Option<Self> {
        let item = |name: &str| read(name).map(|t| (sprite(&t), t));
        let tame = collared(
            &read("entity/wolf/wolf_tame")?,
            &read("entity/wolf/wolf_collar")?,
        )?;
        let green = read("entity/zombie/zombie")?;
        let tnt = strip(&[&read("block/tnt_side")?, &read("block/tnt_top")?])?;
        let side = read("block/pumpkin_side")?;
        let pumpkin = strip(&[
            &side,
            &read("block/pumpkin_top")?,
            &read("block/carved_pumpkin")?,
        ])?;
        let mut face = cube([SNOW; 3], [0., 0., 1. / 3., 1.], [1. / 3., 0., 2. / 3., 1.]);
        for corner in &mut face.faces[0].vertices {
            corner[3] += 2. / 3.;
        }
        let whole = [0., 0., 1., 1.];
        Some(Self {
            wolf: (wolf(), [read("entity/wolf/wolf")?, tame]),
            chicken: (chicken(), read("entity/chicken/chicken_temperate")?),
            zombie: (zombie(), [tinted(&green, RED, 0.45), green]),
            golem: (golem(), read("entity/snow_golem/snow_golem")?),
            tnt: (
                cube([16.; 3], [0., 0., 0.5, 1.], [0.5, 0., 1., 1.]),
                [tinted(&tnt, WHITE, 0.75), tnt],
            ),
            snow: (cube([SNOW; 3], whole, whole), read("block/snow")?),
            pumpkin: (face, pumpkin),
            bone: item("item/bone")?,
            sword: item("item/diamond_sword")?,
            flint: item("item/flint_and_steel")?,
            ball: item("item/snowball")?,
            egg: item("item/egg")?,
        })
    }

    pub(super) fn holding(&self, prop: Prop) -> Option<&(Part, Texture)> {
        match prop {
            Prop::Bone => Some(&self.bone),
            Prop::Sword => Some(&self.sword),
            Prop::Flint => Some(&self.flint),
            Prop::Ball => Some(&self.ball),
            _ => None,
        }
    }
}

struct Mob<'i> {
    idle: &'i Idle,
    base: Mat4,
    swing: f32,
    step: f32,
}

impl<'i> Mob<'i> {
    fn new(idle: &'i Idle, hands: &Hands, grown: f32) -> Self {
        let is = |joint| idle.track(joint);
        let roll = is(MobRoll).to_radians();
        let up = is(MobLift) + 3.5 * roll.sin().abs();
        let pace = idle.pace(MobX).hypot(idle.pace(MobZ));
        let base = Mat4::from_translation(hands.spot(is(MobX), GROUND - up, is(MobZ)))
            * Mat4::from_rotation_y(-is(MobTurn).to_radians())
            * Mat4::from_rotation_x(-roll)
            * Mat4::from_scale(Vec3::splat(grown))
            * Mat4::from_translation(-Vec3::Y * GROUND / 16.);
        Self {
            idle,
            base,
            swing: (pace / 24.).min(1.),
            step: is(MobX) - is(MobZ),
        }
    }

    fn legs(&self, often: f32) -> f32 {
        (self.step * often).sin() * self.swing
    }

    fn is(&self, joint: Joint) -> f32 {
        self.idle.track(joint).to_radians()
    }

    fn put<'a>(
        &self,
        limb: &'a Limb,
        at: Vec3,
        [x, y, z]: [f32; 3],
        texture: &'a Texture,
        out: &mut Vec<Shape<'a>>,
    ) {
        let turned = Mat4::from_euler(EulerRot::ZYX, z, y, x);
        let base = self.base * Mat4::from_translation(at / 16.) * turned;
        out.push(Shape {
            root: &limb.part,
            base,
            texture,
        });
    }

    fn wolf<'a>(
        &self,
        limbs: &'a [Limb; 8],
        texture: &'a Texture,
        happy: bool,
        out: &mut Vec<Shape<'a>>,
    ) {
        let sit = self.idle.track(MobSit);
        let mix = |a: f32, b: f32| a + (b - a) * sit;
        let run = self.legs(0.42) * 1.2;
        let wag = if happy {
            (self.idle.time() * 24.).sin() * 0.45
        } else {
            0.
        };
        let tail = if happy { 1.35 } else { mix(0.7, 1.3) };
        let poses = [
            (Vec3::ZERO, [self.is(MobHead), 0., self.is(MobTilt)]),
            (
                Vec3::new(0., 4., -2.) * sit,
                [mix(FRAC_PI_2, FRAC_PI_4), 0., 0.],
            ),
            (
                Vec3::new(0., 2., 0.) * sit,
                [mix(FRAC_PI_2, 1.2566), 0., 0.],
            ),
            (Vec3::new(0., 9., -2.) * sit, [tail, wag, 0.]),
            (
                Vec3::new(0., 6.7, -5.) * sit,
                [mix(run, -FRAC_PI_2), 0., 0.],
            ),
            (
                Vec3::new(0., 6.7, -5.) * sit,
                [mix(-run, -FRAC_PI_2), 0., 0.],
            ),
            (Vec3::new(0., 1., 0.) * sit, [mix(-run, -0.47), 0., 0.]),
            (Vec3::new(0., 1., 0.) * sit, [mix(run, -0.47), 0., 0.]),
        ];
        for (limb, (moved, turn)) in limbs.iter().zip(poses) {
            self.put(limb, limb.at + moved, turn, texture, out);
        }
    }

    fn chicken<'a>(&self, (limbs, texture): &'a ([Limb; 6], Texture), out: &mut Vec<Shape<'a>>) {
        let run = self.legs(0.6) * 1.3;
        let hurry = (self.idle.pace(MobX).abs() / 30.)
            .min(1.)
            .max(self.idle.pace(MobLift).abs().min(1.));
        let flap = (0.7 + 0.7 * (self.idle.time() * 42.).sin()) * hurry;
        let turns = [
            [self.is(MobHead), 0., 0.],
            [FRAC_PI_2, 0., 0.],
            [0., 0., flap],
            [0., 0., -flap],
            [run, 0., 0.],
            [-run, 0., 0.],
        ];
        for (limb, turn) in limbs.iter().zip(turns) {
            self.put(limb, limb.at, turn, texture, out);
        }
    }

    fn zombie<'a>(&self, limbs: &'a [Limb; 6], texture: &'a Texture, out: &mut Vec<Shape<'a>>) {
        let run = self.legs(0.3) * 0.9;
        let sway = (self.idle.time() * 2.4).sin() * 0.07;
        let turns = [
            [0.05, sway * 2., 0.],
            [0.; 3],
            [-1.45 + sway, 0.08, 0.05],
            [-1.45 - sway, -0.08, -0.05],
            [run, 0., 0.],
            [-run, 0., 0.],
        ];
        for (limb, turn) in limbs.iter().zip(turns) {
            self.put(limb, limb.at, turn, texture, out);
        }
    }

    fn golem<'a>(&self, (limbs, texture): &'a ([Limb; 5], Texture), out: &mut Vec<Shape<'a>>) {
        let throw = self.is(MobArms);
        let turns = [
            [0., 0., self.is(MobTilt)],
            [0.; 3],
            [0.; 3],
            [0., PI, -1. + throw],
            [0., 0., 1.],
        ];
        for (limb, turn) in limbs.iter().zip(turns) {
            self.put(limb, limb.at, turn, texture, out);
        }
    }
}

fn upright((part, texture): &(Part, Texture), at: Vec3, size: f32) -> Shape<'_> {
    let base = Mat4::from_translation(at) * Mat4::from_rotation_z(PI);
    held((part, texture), base, size)
}

impl Props {
    pub(super) fn tale<'a>(
        &'a self,
        prop: Prop,
        idle: &Idle,
        hands: &Hands,
        grown: f32,
        out: &mut Out<'a>,
    ) {
        let mob = Mob::new(idle, hands, grown);
        let place = |up: f32| {
            hands.place(
                idle.track(MobX),
                GROUND - idle.track(MobLift) - up,
                idle.track(MobZ),
            )
        };
        let (cast, sparks) = (&self.cast, self.sparks(hands));
        match prop {
            Prop::Dog => {
                let tame = idle.beat(0) >= 0.;
                mob.wolf(
                    &cast.wolf.0,
                    &cast.wolf.1[usize::from(tame)],
                    tame,
                    &mut out.solid,
                );
                if let Some(sparks) = sparks {
                    idle.beats()
                        .for_each(|beat| sparks.hearts(place(16.), beat, out));
                }
            }
            Prop::Zombie => {
                let gone = idle.beat(3);
                if let Some(sparks) = sparks {
                    let chest = place(17.) - Vec3::new(5., 0., 7.);
                    let before = chest + Vec3::new(-3., 1., -14.);
                    idle.beats()
                        .take(2)
                        .for_each(|hit| sparks.sweep(before, hit, out));
                    sparks.crits(chest, idle.beat(2), out);
                    sparks.puff(place(5.), gone, 30, 14., out);
                }
                if gone >= 0. {
                    return;
                }
                let hurt =
                    idle.beats().take(3).any(|t| (0. ..0.3).contains(&t)) || idle.beat(2) >= 0.;
                mob.zombie(
                    &cast.zombie.0,
                    &cast.zombie.1[usize::from(!hurt)],
                    &mut out.solid,
                );
            }
            Prop::Chicken => {
                mob.chicken(&cast.chicken, &mut out.solid);
                if let Some(sparks) = sparks {
                    let face = Vec3::new(-14., GROUND - 2., -3.);
                    sparks.puff(face, idle.beat(1), 16, 12., out);
                }
                let laid = idle.beat(0);
                if laid >= 0. {
                    let fall = (laid * laid * 60.).min(7.);
                    let x = 30. + 4. * (laid / 0.35).min(1.);
                    let egg = upright(
                        &cast.egg,
                        hands.spot(x, GROUND - 10. + fall, -11.),
                        0.4 * grown,
                    );
                    out.solid.push(egg);
                }
            }
            Prop::Tnt => self.tnt(idle, hands, grown, out),
            Prop::Golem => self.golem(&mob, hands, out),
            _ => {}
        }
    }

    fn tnt<'a>(&'a self, idle: &Idle, hands: &Hands, grown: f32, out: &mut Out<'a>) {
        let [lit, fizzled, again, boom] = [0, 1, 2, 3].map(|i| idle.beat(i));
        let [x, z] = TNT_AT;
        let (part, looks) = &self.cast.tnt;
        if let Some(sparks) = self.sparks(hands) {
            let (top, middle) = (
                hands.place(x, GROUND - 17., z),
                hands.place(x, GROUND - 9., z),
            );
            sparks.smoulder(top, lit, lit - fizzled, out);
            sparks.soot(top - Vec3::Y * 2., fizzled, 14, 7., out);
            sparks.smoulder(top, again, again - boom, out);
            sparks.blast(middle, boom, out);
            sparks.puff(middle, boom - 0.05, 40, 40., out);
            sparks.soot(middle, boom - 0.12, 22, 34., out);
            sparks.bits(&looks[1], middle, boom, 30, [50., 72.], out);
        }
        if boom >= 0. {
            return;
        }
        let burning = (lit >= 0. && fizzled < 0.) || again >= 0.;
        let (since, fast) = if again >= 0. { (again, 9.) } else { (lit, 2.5) };
        let flash = burning && (since * fast).fract() < 0.5;
        out.solid.push(Shape {
            root: part,
            base: Mat4::from_translation(hands.spot(x, GROUND, z))
                * Mat4::from_rotation_y(-0.35)
                * Mat4::from_scale(Vec3::splat(grown * if burning { 1.03 } else { 1. })),
            texture: &looks[usize::from(!flash)],
        });
    }

    fn golem<'a>(&'a self, mob: &Mob, hands: &Hands, out: &mut Out<'a>) {
        let idle = mob.idle;
        let cast = &self.cast;
        let sparks = self.sparks(hands);
        let alive = idle.beat(3);
        let block = |(part, texture): &'a (Part, Texture), up: f32, since: f32| Shape {
            root: part,
            base: Mat4::from_translation(hands.spot(SNOW_AT, GROUND - up, 0.))
                * Mat4::from_rotation_y(0.2)
                * Mat4::from_scale(Vec3::splat((since / 0.12).min(1.))),
            texture,
        };
        for (i, part) in [&cast.snow, &cast.snow, &cast.pumpkin]
            .into_iter()
            .enumerate()
        {
            let (since, up) = (idle.beat(i), SNOW * i as f32);
            if since > 0. && alive < 0. {
                out.solid.push(block(part, up, since));
            }
            if let Some(sparks) = sparks {
                sparks.bits(
                    &part.1,
                    hands.place(SNOW_AT, GROUND - up - 3., -8.),
                    since,
                    9,
                    [26., 16.],
                    out,
                );
            }
        }
        if let Some(sparks) = sparks {
            sparks.puff(hands.place(SNOW_AT, GROUND - 14., 0.), alive, 30, 17., out);
        }
        if alive < 0. {
            return;
        }
        mob.golem(&cast.golem, &mut out.solid);
        let hit = idle.beat(5) - FLIGHT;
        let (part, texture) = &cast.pumpkin;
        if hit < 0. {
            let tilt = Mat4::from_rotation_z(mob.is(MobTilt));
            let base = mob.base * Mat4::from_translation(Vec3::Y * 4. / 16.) * tilt;
            out.solid.push(Shape {
                root: part,
                base,
                texture,
            });
        } else {
            let rolled = 34. * (1. - (-1.6 * hit).exp());
            let up = (20. - 75. * hit * hit).max(0.) + 7. * (1. - (hit * 1.6).min(1.));
            let size = (1. - (hit - 1.7) / 0.2).clamp(0., 1.);
            let middle = Vec3::Y * SNOW / 32.;
            out.solid.push(Shape {
                root: part,
                base: Mat4::from_translation(
                    hands.spot(SNOW_AT + rolled, GROUND - up, 6.) - middle,
                ) * Mat4::from_rotation_z(rolled / 5.)
                    * Mat4::from_scale(Vec3::splat(size))
                    * Mat4::from_translation(middle),
                texture,
            });
        }
        let head = hands.place(26., GROUND - 27., -3.);
        let golem = hands.place(SNOW_AT - 6., GROUND - 19., -4.);
        for (i, to_golem) in [(4, false), (5, true), (6, false), (7, false), (8, false)] {
            let since = idle.beat(i);
            let (from, to) = if to_golem {
                (head, golem - Vec3::Y * 5.)
            } else {
                (golem, head)
            };
            if (0. ..FLIGHT).contains(&since) {
                let p = since / FLIGHT;
                let arc = Vec3::Y * -5. * 4. * p * (1. - p);
                out.solid
                    .push(upright(&cast.ball, (from.lerp(to, p) + arc) / 16., 0.32));
            }
            if let Some(sparks) = sparks {
                sparks.bits(
                    &cast.snow.1,
                    to - Vec3::Z * 3.,
                    since - FLIGHT,
                    16,
                    [28., 26.],
                    out,
                );
            }
        }
    }

    pub(super) fn arrive<'a>(
        &'a self,
        prop: Prop,
        idle: &Idle,
        hands: &Hands,
        [since, left]: [f32; 2],
        out: &mut Out<'a>,
    ) {
        let Some(sparks) = self.sparks(hands) else {
            return;
        };
        if !matches!(prop, Prop::Dog | Prop::Zombie | Prop::Chicken | Prop::Golem) {
            return;
        }
        let middle = hands.place(idle.track(MobX), GROUND - 8., idle.track(MobZ));
        if prop != Prop::Golem {
            sparks.puff(middle, since, 16, 9., out);
        }
        if prop != Prop::Zombie {
            sparks.puff(middle, 0.2 - left, 16, 9., out);
        }
    }

    pub(super) fn holds<'a>(
        &'a self,
        prop: Prop,
        hands: &Hands,
        grown: f32,
        out: &mut Vec<Shape<'a>>,
    ) {
        if let Some(item) = self.cast.holding(prop) {
            let grip = if prop == Prop::Sword {
                crate::clean_props::tool()
            } else {
                small()
            };
            out.push(held((&item.0, &item.1), hands.right * grip, grown));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stories_stay_on_the_line() {
        for tale in [&DOG, &FIGHT, &CHASE, &BOOM, &SNOWMAN] {
            for (joint, keys) in tale.moves {
                let room = match joint {
                    Walk => 0. ..=75.,
                    MobX => -21. ..=90.,
                    _ => continue,
                };
                assert!(keys.iter().all(|key| room.contains(&key[1])), "{joint:?}");
            }
        }
    }
}
