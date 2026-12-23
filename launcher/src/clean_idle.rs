use crate::clean_tales::{BOOM, CHASE, DOG, FIGHT, SNOWMAN};
use std::f32::consts::PI;
use std::time::{SystemTime, UNIX_EPOCH};

const PAUSE: [f32; 2] = [5., 12.];
const FOOTSTEP: f32 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Joint {
    HeadPitch,
    HeadYaw,
    HeadRoll,
    RightArm,
    RightOut,
    RightYaw,
    LeftArm,
    LeftOut,
    LeftYaw,
    RightLeg,
    LeftLeg,
    Lean,
    Turn,
    Lift,
    Crouch,
    Slide,
    Squash,
    HeadSize,
    Walk,
    Fall,
    Flip,
    MobX,
    MobZ,
    MobTurn,
    MobLift,
    MobRoll,
    MobHead,
    MobTilt,
    MobSit,
    MobArms,
}
use Joint::*;

pub(super) type Keys = &'static [[f32; 2]];
pub(super) type Moves = &'static [(Joint, Keys)];

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Prop {
    Pickaxe,
    Ore,
    Food,
    Torch,
    Book,
    Stool,
    Anvil,
    Creeper,
    Bone,
    Sword,
    Flint,
    Ball,
    Dog,
    Zombie,
    Chicken,
    Tnt,
    Golem,
}

pub(super) struct Action {
    pub(super) moves: Moves,
    pub(super) props: &'static [(Prop, f32, f32)],
    pub(super) beats: &'static [f32],
    pub(super) sounds: &'static [Cue],
    pub(super) feet: Option<(&'static str, f32)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cue {
    at: f32,
    pub(super) event: &'static str,
    pub(super) gain: f32,
    pub(super) theirs: bool,
}

pub(super) const fn you(at: f32, event: &'static str, gain: f32) -> Cue {
    Cue {
        at,
        event,
        gain,
        theirs: false,
    }
}

pub(super) const fn them(at: f32, event: &'static str, gain: f32) -> Cue {
    Cue {
        at,
        event,
        gain,
        theirs: true,
    }
}

pub(super) const TREAD: Cue = you(0., "block.grass.step", FOOTSTEP);

const fn bare(moves: Moves) -> Action {
    Action {
        moves,
        props: &[],
        beats: &[],
        sounds: &[],
        feet: None,
    }
}

const GLANCE: Moves = &[
    (
        HeadYaw,
        &[
            [0., 0.],
            [0.5, 38.],
            [1.3, 38.],
            [2., -34.],
            [2.8, -34.],
            [3.4, 0.],
        ],
    ),
    (HeadPitch, &[[0., 0.], [0.5, -4.], [2., 5.], [3.4, 0.]]),
];
const STRETCH: Moves = &[
    (
        RightOut,
        &[[0., 0.], [0.9, 152.], [1.5, 160.], [2.2, 152.], [3.1, 0.]],
    ),
    (
        LeftOut,
        &[[0., 0.], [1., -152.], [1.6, -160.], [2.2, -152.], [3.2, 0.]],
    ),
    (HeadPitch, &[[0., 0.], [1., -18.], [2.2, -18.], [3., 0.]]),
    (Lift, &[[0., 0.], [1.1, 0.12], [2.1, 0.12], [2.8, 0.]]),
];
const SHIFT: Moves = &[
    (
        Lean,
        &[
            [0., 0.],
            [0.7, 3.5],
            [1.9, 3.5],
            [2.7, -3.],
            [3.6, -3.],
            [4.3, 0.],
        ],
    ),
    (
        HeadRoll,
        &[
            [0., 0.],
            [0.8, -7.],
            [1.9, -7.],
            [2.8, 6.],
            [3.6, 6.],
            [4.3, 0.],
        ],
    ),
    (RightArm, &[[0., 0.], [0.9, 8.], [2.8, -6.], [4.3, 0.]]),
    (LeftArm, &[[0., 0.], [0.9, -6.], [2.8, 8.], [4.3, 0.]]),
];
const SKY: Moves = &[
    (HeadPitch, &[[0., 0.], [0.7, -36.], [2.9, -36.], [3.6, 0.]]),
    (
        HeadYaw,
        &[[0., 0.], [0.7, 8.], [1.8, -12.], [2.8, 10.], [3.6, 0.]],
    ),
];
const HOP: Moves = &[
    (
        Lift,
        &[
            [0., 0.],
            [0.2, 1.],
            [0.4, 0.],
            [0.52, 0.],
            [0.72, 1.],
            [0.92, 0.],
        ],
    ),
    (
        RightOut,
        &[[0., 0.], [0.2, 34.], [0.45, 8.], [0.72, 34.], [1.1, 0.]],
    ),
    (
        LeftOut,
        &[[0., 0.], [0.2, -34.], [0.45, -8.], [0.72, -34.], [1.1, 0.]],
    ),
    (
        RightLeg,
        &[[0., 0.], [0.2, -16.], [0.4, 0.], [0.72, 14.], [0.92, 0.]],
    ),
    (
        LeftLeg,
        &[[0., 0.], [0.2, 14.], [0.4, 0.], [0.72, -16.], [0.92, 0.]],
    ),
];
const KICK: Moves = &[
    (
        RightLeg,
        &[
            [0., 0.],
            [0.35, 24.],
            [0.6, -46.],
            [1.05, 0.],
            [1.3, 16.],
            [1.5, -30.],
            [2., 0.],
        ],
    ),
    (
        LeftArm,
        &[
            [0., 0.],
            [0.35, 14.],
            [0.6, -26.],
            [1.05, 0.],
            [1.5, -16.],
            [2., 0.],
        ],
    ),
    (
        RightArm,
        &[
            [0., 0.],
            [0.35, -10.],
            [0.6, 20.],
            [1.05, 0.],
            [1.5, 12.],
            [2., 0.],
        ],
    ),
    (HeadPitch, &[[0., 0.], [0.35, 18.], [1.6, 18.], [2.1, 0.]]),
];
const SNEAK: Moves = &[(
    Crouch,
    &[
        [0., 0.],
        [0.15, 1.],
        [0.4, 1.],
        [0.55, 0.],
        [0.7, 0.],
        [0.85, 1.],
        [1.1, 1.],
        [1.25, 0.],
    ],
)];
const HANDS: Moves = &[
    (
        RightArm,
        &[[0., 0.], [0.6, -62.], [1.4, -54.], [2.8, -62.], [3.5, 0.]],
    ),
    (
        LeftArm,
        &[[0., 0.], [0.9, -56.], [2., -64.], [2.8, -58.], [3.6, 0.]],
    ),
    (HeadPitch, &[[0., 0.], [0.7, 24.], [2.8, 24.], [3.5, 0.]]),
    (HeadYaw, &[[0., 0.], [1., 14.], [2.1, -14.], [3.3, 0.]]),
];
const SPIN: Moves = &[
    (Turn, &[[0., 0.], [0.9, 360.]]),
    (Lift, &[[0., 0.], [0.12, 0.], [0.45, 1.], [0.78, 0.]]),
    (RightOut, &[[0., 0.], [0.35, 58.], [0.7, 58.], [1.2, 0.]]),
    (LeftOut, &[[0., 0.], [0.35, -58.], [0.7, -58.], [1.2, 0.]]),
];
const DANCE: Moves = &[
    (
        Lean,
        &[
            [0., 0.],
            [0.35, 5.],
            [0.7, -5.],
            [1.05, 5.],
            [1.4, -5.],
            [1.75, 5.],
            [2.1, -5.],
            [2.5, 0.],
        ],
    ),
    (
        HeadRoll,
        &[
            [0., 0.],
            [0.35, 9.],
            [0.7, -9.],
            [1.05, 9.],
            [1.4, -9.],
            [1.75, 9.],
            [2.1, -9.],
            [2.5, 0.],
        ],
    ),
    (
        RightOut,
        &[
            [0., 0.],
            [0.35, 110.],
            [0.7, 30.],
            [1.05, 110.],
            [1.4, 30.],
            [1.75, 110.],
            [2.1, 30.],
            [2.6, 0.],
        ],
    ),
    (
        LeftOut,
        &[
            [0., 0.],
            [0.35, -30.],
            [0.7, -110.],
            [1.05, -30.],
            [1.4, -110.],
            [1.75, -30.],
            [2.1, -110.],
            [2.6, 0.],
        ],
    ),
];
const MINE: Action = Action {
    moves: &[
        (Turn, &[[0., 0.], [0.4, -45.], [3.6, -45.], [4.2, 0.]]),
        (HeadPitch, &[[0., 0.], [0.5, 20.], [3.2, 20.], [3.9, 0.]]),
        (
            RightArm,
            &[
                [0., 0.],
                [0.3, 0.],
                [0.72, -118.],
                [0.9, -38.],
                [1.17, -118.],
                [1.35, -38.],
                [1.62, -118.],
                [1.8, -38.],
                [2.07, -118.],
                [2.25, -38.],
                [2.52, -118.],
                [2.7, -34.],
                [3.3, -26.],
                [3.9, 0.],
            ],
        ),
        (LeftArm, &[[0., 0.], [0.7, 14.], [2.8, 14.], [3.5, 0.]]),
    ],
    props: &[(Prop::Pickaxe, 0.2, 3.8), (Prop::Ore, 0.35, 3.5)],
    beats: &[0.88, 1.33, 1.78, 2.23, 2.68],
    sounds: &[],
    feet: None,
};
const EAT: Action = Action {
    moves: &[
        (
            RightArm,
            &[
                [0., 0.],
                [0.5, -78.],
                [0.8, -86.],
                [0.95, -78.],
                [1.1, -86.],
                [1.25, -78.],
                [1.4, -86.],
                [1.55, -78.],
                [1.7, -86.],
                [1.85, -78.],
                [2., -86.],
                [2.3, -78.],
                [2.9, 0.],
            ],
        ),
        (RightYaw, &[[0., 0.], [0.5, -34.], [2.3, -34.], [2.9, 0.]]),
        (
            HeadPitch,
            &[
                [0., 0.],
                [0.5, 4.],
                [0.8, 9.],
                [0.95, 3.],
                [1.1, 9.],
                [1.25, 3.],
                [1.4, 9.],
                [1.55, 3.],
                [1.7, 9.],
                [1.85, 3.],
                [2., 9.],
                [2.9, 0.],
            ],
        ),
    ],
    props: &[(Prop::Food, 0.12, 2.1)],
    beats: &[0.8, 1.1, 1.4, 1.7, 2.],
    sounds: &[],
    feet: None,
};
const LIGHT: Action = Action {
    moves: &[
        (RightArm, &[[0., 0.], [0.6, -112.], [3.6, -112.], [4.3, 0.]]),
        (
            RightYaw,
            &[[0., 0.], [0.8, 34.], [1.8, 12.], [3., 36.], [4., 0.]],
        ),
        (
            HeadYaw,
            &[[0., 0.], [0.8, 26.], [1.8, -28.], [3., 24.], [4., 0.]],
        ),
        (HeadPitch, &[[0., 0.], [0.8, -6.], [3., -6.], [4., 0.]]),
    ],
    props: &[(Prop::Torch, 0.12, 4.1)],
    beats: &[],
    sounds: &[],
    feet: None,
};
const READ: Action = Action {
    moves: &[
        (RightArm, &[[0., 0.], [0.6, -54.], [5.2, -54.], [5.9, 0.]]),
        (
            RightYaw,
            &[
                [0., 0.],
                [0.6, -20.],
                [1.9, -20.],
                [2.3, -34.],
                [2.8, -20.],
                [5.2, -20.],
                [5.9, 0.],
            ],
        ),
        (LeftArm, &[[0., 0.], [0.6, -54.], [5.2, -54.], [5.9, 0.]]),
        (LeftYaw, &[[0., 0.], [0.6, 20.], [5.2, 20.], [5.9, 0.]]),
        (HeadPitch, &[[0., 0.], [0.7, 27.], [5.2, 27.], [5.9, 0.]]),
        (
            HeadYaw,
            &[
                [0., 0.],
                [0.9, 8.],
                [1.9, -8.],
                [2.6, 8.],
                [3.7, -8.],
                [4.3, 8.],
                [5.2, -6.],
                [5.9, 0.],
            ],
        ),
    ],
    props: &[(Prop::Book, 0.3, 5.6)],
    beats: &[2., 3.8],
    sounds: &[],
    feet: None,
};
const SIT: Action = Action {
    moves: &[
        (
            Turn,
            &[[0., 0.], [0.12, 0.], [0.5, -35.], [6.6, -35.], [7.1, 0.]],
        ),
        (
            Lift,
            &[
                [0., 0.],
                [0.25, 1.],
                [0.45, 0.69],
                [6.6, 0.69],
                [6.8, 1.],
                [7.05, 0.],
            ],
        ),
        (
            RightLeg,
            &[
                [0., 0.],
                [0.12, 0.],
                [0.45, -82.],
                [1.4, -82.],
                [1.8, -66.],
                [2.2, -86.],
                [2.6, -66.],
                [3., -86.],
                [3.4, -66.],
                [3.8, -84.],
                [6.65, -82.],
                [7.05, 0.],
            ],
        ),
        (
            LeftLeg,
            &[
                [0., 0.],
                [0.12, 0.],
                [0.45, -82.],
                [1.4, -82.],
                [1.8, -86.],
                [2.2, -66.],
                [2.6, -86.],
                [3., -66.],
                [3.4, -86.],
                [3.8, -80.],
                [6.65, -82.],
                [7.05, 0.],
            ],
        ),
        (RightArm, &[[0., 0.], [0.5, -34.], [6.5, -34.], [7.05, 0.]]),
        (LeftArm, &[[0., 0.], [0.5, -34.], [6.5, -34.], [7.05, 0.]]),
        (
            HeadYaw,
            &[
                [0., 0.],
                [1.2, 0.],
                [1.9, 24.],
                [3.2, 24.],
                [4.1, -22.],
                [5.4, -22.],
                [6.3, 0.],
            ],
        ),
        (
            HeadPitch,
            &[[0., 0.], [1.2, 6.], [3.2, 0.], [5.4, -8.], [6.5, 0.]],
        ),
    ],
    props: &[(Prop::Stool, 0.16, 6.95)],
    beats: &[],
    sounds: &[],
    feet: None,
};
const OWL: Moves = &[
    (
        HeadYaw,
        &[[0., 0.], [0.5, -34.], [0.9, -34.], [2., 360.], [3.1, 360.]],
    ),
    (
        HeadRoll,
        &[
            [0., 0.],
            [2., 0.],
            [2.2, 13.],
            [2.5, -11.],
            [2.8, 7.],
            [3.1, 0.],
        ],
    ),
];
const FLOAT: Moves = &[
    (RightOut, &[[0., 0.], [0.12, 82.], [3.7, 82.], [4., 0.]]),
    (LeftOut, &[[0., 0.], [0.12, -82.], [3.7, -82.], [4., 0.]]),
    (
        Lift,
        &[[0., 0.], [0.7, 0.], [1.9, 3.], [3.3, 3.], [3.45, 0.]],
    ),
    (Turn, &[[0., 0.], [0.9, 0.], [3.2, 720.], [4., 720.]]),
];
const MOONWALK: Moves = &[
    (Turn, &[[0., 0.], [0.35, -62.], [4.3, -62.], [4.8, 0.]]),
    (
        Slide,
        &[[0., 0.], [0.5, 0.], [2.7, -15.], [3.2, -15.], [4.2, 0.]],
    ),
    (
        RightLeg,
        &[
            [0., 0.],
            [0.5, 0.],
            [0.8, -26.],
            [1.1, 24.],
            [1.4, -26.],
            [1.7, 24.],
            [2., -26.],
            [2.3, 24.],
            [2.7, 0.],
            [3.2, 0.],
            [3.4, 34.],
            [3.6, -34.],
            [3.8, 34.],
            [4., -34.],
            [4.3, 0.],
        ],
    ),
    (
        LeftLeg,
        &[
            [0., 0.],
            [0.5, 0.],
            [0.8, 24.],
            [1.1, -26.],
            [1.4, 24.],
            [1.7, -26.],
            [2., 24.],
            [2.3, -26.],
            [2.7, 0.],
            [3.2, 0.],
            [3.4, -34.],
            [3.6, 34.],
            [3.8, -34.],
            [4., 34.],
            [4.3, 0.],
        ],
    ),
    (
        RightArm,
        &[
            [0., 0.],
            [0.5, -20.],
            [1.1, 16.],
            [1.7, -20.],
            [2.3, 16.],
            [2.7, 0.],
            [3.4, -30.],
            [3.8, 30.],
            [4.3, 0.],
        ],
    ),
    (
        LeftArm,
        &[
            [0., 0.],
            [0.5, 16.],
            [1.1, -20.],
            [1.7, 16.],
            [2.3, -20.],
            [2.7, 0.],
            [3.4, 30.],
            [3.8, -30.],
            [4.3, 0.],
        ],
    ),
    (HeadPitch, &[[0., 0.], [0.5, 14.], [2.6, 14.], [3.2, 0.]]),
];
const BALLOON: Moves = &[
    (
        HeadSize,
        &[
            [0., 0.],
            [0.5, 0.12],
            [0.7, 0.09],
            [1.2, 0.24],
            [1.4, 0.2],
            [1.9, 0.34],
            [2.5, 0.36],
            [2.62, -0.4],
            [2.85, 0.12],
            [3.05, -0.06],
            [3.3, 0.],
        ],
    ),
    (
        HeadPitch,
        &[[0., 0.], [0.5, -8.], [2.5, -14.], [2.62, 12.], [3.3, 0.]],
    ),
    (
        RightOut,
        &[[0., 0.], [1.9, 16.], [2.5, 22.], [2.65, 60.], [3.3, 0.]],
    ),
    (
        LeftOut,
        &[[0., 0.], [1.9, -16.], [2.5, -22.], [2.65, -60.], [3.3, 0.]],
    ),
];
const DAB: Moves = &[
    (
        RightArm,
        &[[0., 0.], [0.16, -104.], [1.3, -104.], [1.6, 0.]],
    ),
    (RightYaw, &[[0., 0.], [0.16, -58.], [1.3, -58.], [1.6, 0.]]),
    (LeftOut, &[[0., 0.], [0.16, -118.], [1.3, -118.], [1.6, 0.]]),
    (HeadPitch, &[[0., 0.], [0.16, 30.], [1.3, 30.], [1.6, 0.]]),
    (HeadYaw, &[[0., 0.], [0.16, 24.], [1.3, 24.], [1.6, 0.]]),
    (Lean, &[[0., 0.], [0.16, -5.], [1.3, -5.], [1.6, 0.]]),
];
const SQUASHED: Action = Action {
    moves: &[
        (HeadPitch, &[[0., 0.], [0.5, -30.], [1.16, -34.], [1.3, 0.]]),
        (
            Squash,
            &[
                [0., 0.],
                [1.18, 0.],
                [1.27, 0.9],
                [2.5, 0.9],
                [2.68, -0.08],
                [2.86, 0.1],
                [3.04, -0.04],
                [3.25, 0.],
            ],
        ),
        (
            HeadYaw,
            &[
                [0., 0.],
                [3.2, 0.],
                [3.4, 26.],
                [3.6, -26.],
                [3.8, 22.],
                [4.1, 0.],
            ],
        ),
    ],
    props: &[(Prop::Anvil, 0.85, 3.4)],
    beats: &[1.18, 2.5],
    sounds: &[],
    feet: None,
};
const CREEPER: Action = Action {
    moves: &[
        (
            HeadYaw,
            &[
                [0., 0.],
                [1.7, 0.],
                [2., 52.],
                [2.8, 52.],
                [2.95, 0.],
                [3.7, 0.],
                [3.9, 24.],
                [4.1, -24.],
                [4.3, 20.],
                [4.6, 0.],
            ],
        ),
        (
            Lift,
            &[
                [0., 0.],
                [2.35, 0.],
                [2.5, 0.8],
                [2.7, 0.],
                [2.82, 0.],
                [3.05, 2.4],
                [3.35, 0.],
            ],
        ),
        (
            RightOut,
            &[
                [0., 0.],
                [2.35, 0.],
                [2.5, 70.],
                [2.8, 40.],
                [3.05, 120.],
                [3.5, 0.],
            ],
        ),
        (
            LeftOut,
            &[
                [0., 0.],
                [2.35, 0.],
                [2.5, -70.],
                [2.8, -40.],
                [3.05, -120.],
                [3.5, 0.],
            ],
        ),
        (Turn, &[[0., 0.], [2.82, 0.], [3.35, -360.], [4.6, -360.]]),
    ],
    props: &[(Prop::Creeper, 0.1, 4.4)],
    beats: &[1.6, 2.82],
    sounds: &[],
    feet: None,
};
const PLAIN: std::ops::Range<usize> = 0..10;
const USEFUL: std::ops::Range<usize> = 10..15;
const FUNNY: std::ops::Range<usize> = 15..22;
pub(super) const TALES: std::ops::Range<usize> = 22..27;
const KINDS: [std::ops::Range<usize>; 4] = [PLAIN, USEFUL, FUNNY, TALES];
const ACTIONS: [Action; 27] = [
    bare(GLANCE),
    bare(STRETCH),
    bare(SHIFT),
    bare(SKY),
    bare(HOP),
    bare(KICK),
    bare(SNEAK),
    bare(HANDS),
    bare(SPIN),
    bare(DANCE),
    MINE,
    EAT,
    LIGHT,
    READ,
    SIT,
    bare(OWL),
    bare(FLOAT),
    bare(MOONWALK),
    bare(BALLOON),
    bare(DAB),
    SQUASHED,
    CREEPER,
    DOG,
    FIGHT,
    CHASE,
    BOOM,
    SNOWMAN,
];

pub(super) fn sound_names() -> Vec<&'static str> {
    let cues = ACTIONS
        .iter()
        .flat_map(|action| action.sounds)
        .map(|cue| cue.event);
    let feet = ACTIONS
        .iter()
        .filter_map(|action| action.feet)
        .map(|(event, _)| event);
    cues.chain(feet).chain([TREAD.event]).collect()
}

fn along(keys: Keys, time: f32) -> f32 {
    let Some(next) = keys.iter().position(|k| k[0] > time) else {
        return keys[keys.len() - 1][1];
    };
    let ([t0, a], [t1, b]) = (keys[next - 1], keys[next]);
    let p = (time - t0) / (t1 - t0);
    a + (b - a) * p * p * (3. - 2. * p)
}

fn lasts(action: &Action) -> f32 {
    let ends = action.moves.iter().map(|(_, keys)| keys[keys.len() - 1][0]);
    ends.fold(0., f32::max)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Idle {
    now: Option<(usize, f32)>,
    share: f32,
    pause: f32,
    left: [u32; 4],
    last: [usize; 4],
    kind: usize,
    armed: bool,
    roomy: bool,
    seed: u64,
}

impl Idle {
    pub(super) fn new() -> Self {
        let clock = SystemTime::now().duration_since(UNIX_EPOCH);
        Self::seeded(clock.map_or(1, |t| t.as_nanos() as u64))
    }

    fn seeded(seed: u64) -> Self {
        Self {
            now: None,
            share: 0.,
            pause: PAUSE[0],
            left: [0; 4],
            last: [ACTIONS.len(); 4],
            kind: 0,
            armed: false,
            roomy: false,
            seed,
        }
    }

    fn random(&mut self) -> u64 {
        self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.seed;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(super) fn arm(&mut self, armed: bool, roomy: bool) {
        (self.armed, self.roomy) = (armed, roomy);
    }

    fn can(&self, action: usize) -> bool {
        (self.armed || ACTIONS[action].props.is_empty()) && (self.roomy || !TALES.contains(&action))
    }

    fn pick(&mut self) -> usize {
        let kinds: Vec<usize> = (0..KINDS.len())
            .filter(|k| *k != self.kind && KINDS[*k].clone().any(|i| self.can(i)))
            .collect();
        let kind = kinds[(self.random() % kinds.len() as u64) as usize];
        self.kind = kind;
        let (left, last) = (self.left[kind], self.last[kind]);
        let mut open: Vec<usize> = KINDS[kind].clone().filter(|i| self.can(*i)).collect();
        if open.iter().any(|i| left >> i & 1 == 1) {
            open.retain(|i| left >> i & 1 == 1);
        } else {
            self.left[kind] = open.iter().fold(0, |bits, i| bits | 1 << i);
            open.retain(|i| *i != last);
        }
        let picked = open[(self.random() % open.len() as u64) as usize];
        self.left[kind] &= !(1 << picked);
        self.last[kind] = picked;
        picked
    }

    pub(super) fn step(&mut self, free: bool, dt: f32) -> bool {
        let stays = free && self.now.is_none_or(|(action, _)| self.can(action));
        if let Some((action, time)) = &mut self.now {
            *time += dt;
            if !stays {
                self.share *= (-14. * dt).exp();
            }
            if *time >= lasts(&ACTIONS[*action]) || self.share < 0.02 {
                self.now = None;
                let [least, most] = PAUSE;
                let part = (self.random() % 1000) as f32 / 1000.;
                self.pause = least + (most - least) * part;
            }
        } else if free {
            self.pause -= dt;
            if self.pause <= 0. {
                self.now = Some((self.pick(), 0.));
                self.share = 1.;
            }
        }
        self.now.is_some()
    }

    fn at(&self, joint: Joint, late: f32) -> Option<f32> {
        let (action, time) = self.now?;
        let (_, keys) = ACTIONS[action].moves.iter().find(|(j, _)| *j == joint)?;
        Some(along(keys, (time - late).max(0.)))
    }

    pub(super) fn track(&self, joint: Joint) -> f32 {
        self.at(joint, 0.).unwrap_or(0.)
    }

    pub(super) fn pace(&self, joint: Joint) -> f32 {
        const LATE: f32 = 0.02;
        let was = self.at(joint, LATE).unwrap_or(0.);
        (self.track(joint) - was) / LATE
    }

    pub(super) fn walk(&self) -> Option<[f32; 2]> {
        Some([self.at(Walk, 0.)?, self.pace(Walk)])
    }

    pub(super) fn time(&self) -> f32 {
        self.now.map_or(0., |(_, time)| time)
    }

    pub(super) fn value(&self, joint: Joint) -> f32 {
        self.track(joint) * self.share
    }

    pub(super) fn angle(&self, joint: Joint) -> f32 {
        self.value(joint).to_radians()
    }

    pub(super) fn share(&self) -> f32 {
        self.share
    }

    pub(super) fn props(&self) -> impl Iterator<Item = (Prop, f32, f32)> {
        let (action, time) = self.now.unwrap_or_default();
        let props = if self.now.is_some() {
            ACTIONS[action].props
        } else {
            &[]
        };
        props
            .iter()
            .map(move |(prop, from, to)| (*prop, time - from, to - time))
    }

    pub(super) fn beats(&self) -> impl Iterator<Item = f32> {
        let (action, time) = self.now.unwrap_or_default();
        ACTIONS[action].beats.iter().map(move |beat| time - beat)
    }

    pub(super) fn beat(&self, which: usize) -> f32 {
        self.beats().nth(which).unwrap_or(-1.)
    }

    pub(super) fn heard(&self, dt: f32) -> impl Iterator<Item = Cue> + use<> {
        let (action, time) = self.now.unwrap_or_default();
        let cues = if self.now.is_some() {
            ACTIONS[action].sounds
        } else {
            &[]
        };
        let now = move |cue: &Cue| cue.at > time - dt && cue.at <= time;
        cues.iter().copied().filter(now).chain(self.footfall(dt))
    }

    fn footfall(&self, dt: f32) -> Option<Cue> {
        let (action, time) = self.now?;
        let (event, often) = ACTIONS[action].feet?;
        let where_at = |joint, late| self.at(joint, late).unwrap_or(0.);
        let steps = |late| ((where_at(MobX, late) - where_at(MobZ, late)) * often / PI).floor();
        let down = self.track(MobLift) < 0.5 && self.track(MobRoll) == 0.;
        (down && steps(0.) != steps(dt)).then(|| them(time, event, FOOTSTEP))
    }

    pub(super) fn audible(&self) -> bool {
        self.now
            .is_some_and(|(action, _)| !ACTIONS[action].sounds.is_empty())
    }

    pub(super) fn busy(&self) -> bool {
        self.now.is_some_and(|(action, _)| !PLAIN.contains(&action))
    }

    #[cfg(test)]
    pub(super) fn showing(action: usize, part: f32) -> Self {
        let mut idle = Self::seeded(1);
        idle.arm(true, true);
        idle.now = Some((action, lasts(&ACTIONS[action]) * part));
        idle.share = 1.;
        idle
    }
}

#[cfg(test)]
pub(super) const COUNT: usize = ACTIONS.len();

#[cfg(test)]
mod tests {
    use super::*;

    fn order(idle: &mut Idle, count: usize) -> Vec<usize> {
        let mut seen = Vec::new();
        while seen.len() < count {
            let was = idle.now;
            if idle.step(true, 0.05) && was.is_none() {
                seen.extend(idle.now.map(|(action, _)| action));
            }
        }
        seen
    }

    fn rounds(seen: &[usize], all: std::ops::Range<usize>) {
        for round in seen.chunks_exact(all.len()) {
            let mut round = round.to_vec();
            round.sort_unstable();
            assert_eq!(round, all.clone().collect::<Vec<_>>());
        }
        assert!(seen.windows(2).all(|two| two[0] != two[1]));
    }

    #[test]
    fn every_action_comes_once_a_round_and_never_twice_in_a_row() {
        let mut idle = Idle::seeded(7);
        idle.arm(true, true);
        let seen = order(&mut idle, 300);
        for kind in KINDS {
            let seen: Vec<_> = seen.iter().copied().filter(|i| kind.contains(i)).collect();
            assert!(seen.len() > 2 * kind.len());
            rounds(&seen, kind);
        }
        let kind = |i: &usize| KINDS.iter().position(|k| k.contains(i));
        assert!(seen.windows(2).all(|two| kind(&two[0]) != kind(&two[1])));
        let mut other = Idle::seeded(8);
        other.arm(true, true);
        assert_ne!(seen[..10], order(&mut other, 10));
    }

    #[test]
    fn without_textures_no_action_needs_a_prop() {
        let seen = order(&mut Idle::seeded(7), 60);
        assert!(seen.iter().all(|i| ACTIONS[*i].props.is_empty()));
        assert!((15..20).all(|i| seen.contains(&i)));
    }

    #[test]
    fn a_narrow_line_has_no_stories() {
        let mut idle = Idle::seeded(7);
        idle.arm(true, false);
        let seen = order(&mut idle, 100);
        assert!(!seen.iter().any(|i| TALES.contains(i)) && seen.iter().any(|i| USEFUL.contains(i)));
    }

    #[test]
    fn actions_start_and_end_standing_still_and_put_their_props_away() {
        for action in &ACTIONS {
            for (joint, keys) in action.moves {
                assert!(
                    keys.windows(2).all(|two| two[0][0] < two[1][0]),
                    "{joint:?} {keys:?}"
                );
                if [Walk, MobX, MobZ, MobTurn, MobRoll].contains(joint) {
                    continue;
                }
                assert_eq!(keys[0], [0., 0.]);
                let whole = if [Turn, HeadYaw, Flip].contains(joint) {
                    360.
                } else {
                    f32::INFINITY
                };
                assert_eq!(keys[keys.len() - 1][1] % whole, 0.);
            }
            let whole = 0. ..lasts(action);
            assert!(action
                .props
                .iter()
                .all(|(_, from, to)| whole.contains(from) && whole.contains(to)));
            assert!(action.beats.iter().all(|beat| whole.contains(beat)));
            assert!(action.sounds.windows(2).all(|two| two[0].at < two[1].at));
            assert!(action.sounds.iter().all(|cue| whole.contains(&cue.at)));
        }
    }

    #[test]
    fn a_story_makes_each_sound_once_and_the_rest_are_silent() {
        for (action, told) in ACTIONS.iter().enumerate() {
            let mut idle = Idle::showing(action, 0.);
            let mut heard = Vec::new();
            for dt in [0.004, 0.016, 0.1].into_iter().cycle() {
                if !idle.step(true, dt) {
                    break;
                }
                heard.extend(idle.heard(dt).filter(|cue| cue.gain != FOOTSTEP));
            }
            assert_eq!(heard, told.sounds, "action {action}");
            assert_eq!(told.sounds.is_empty(), !TALES.contains(&action));
        }
    }

    #[test]
    fn turning_stories_off_ends_the_one_being_told() {
        let told = |action: usize| {
            let mut idle = Idle::showing(action, 0.2);
            idle.arm(true, false);
            (0..30).all(|_| idle.step(true, 1. / 60.))
        };
        assert!(!told(TALES.start));
        assert!(told(USEFUL.start));
    }

    #[test]
    fn an_action_gives_way_quickly() {
        let mut idle = Idle::showing(1, 0.5);
        assert!(idle.value(RightOut) > 150.);
        for _ in 0..20 {
            idle.step(false, 1. / 60.);
        }
        assert_eq!(idle.value(RightOut), 0.);
        for _ in 0..6000 {
            assert!(!idle.step(false, 1. / 60.));
        }
    }
}
