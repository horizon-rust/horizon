use crate::clean_idle::{Idle, Joint, Prop};
use crate::clean_sparks::{Out, Sparks};
use crate::clean_sprite::Shape;
use crate::clean_tales::Cast;
use glam::{EulerRot, Mat4, Vec3};
use horizon_cosmetics::{Face, Part, Texture};
use horizon_launcher::instances;
use std::f32::consts::{FRAC_PI_2, PI};
use std::path::Path;

pub(super) const GROUND: f32 = 24.;
const ORE_YAW: f32 = 1.105;
const ORE_AWAY: f32 = 14.5;
const STOOL_YAW: f32 = 0.93;
const STOOL: f32 = 12.;
const POP: f32 = 0.16;
const BITE_SIZED: f32 = 0.8;
pub(super) const FALLS: f32 = 0.7;
const GRAVITY: f32 = 150.;
const DROP: f32 = 0.33;
const CREEPER: [f32; 3] = [-23., -13., 5.];
const STAGES: usize = 10;
const FAINT: u8 = 25;
const LARGEST: u64 = 1 << 20;
const COVER: f32 = 0.25;
const PAGES: f32 = 0.75;

pub(super) struct Props {
    pickaxe: (Part, Texture),
    apple: (Part, Texture),
    cookie: (Part, Texture),
    torch: (Part, Texture),
    ore: (Part, Vec<Texture>),
    stool: (Part, Texture),
    book: ([Part; 2], Texture),
    page: Part,
    scrap: Part,
    anvil: (Part, Texture),
    creeper: (Part, [Texture; 2]),
    smoke: Texture,
    pub(super) cast: Cast,
    sparks: Sparks,
}

pub(super) struct Hands {
    pub body: Mat4,
    pub right: Mat4,
    pub festive: bool,
    pub effects: bool,
    pub walked: f32,
}

impl Hands {
    fn bits(&self, count: u32) -> u32 {
        if self.effects {
            count
        } else {
            0
        }
    }

    pub(super) fn place(&self, x: f32, y: f32, z: f32) -> Vec3 {
        Vec3::new(x - self.walked, y, z)
    }

    pub(super) fn spot(&self, x: f32, y: f32, z: f32) -> Vec3 {
        self.place(x, y, z) / 16.
    }
}

impl Props {
    pub(super) fn load(resources: &Path) -> Option<Self> {
        let textures = resources.join("assets/minecraft/textures");
        Self::from(|name| {
            let png =
                instances::read_capped(&textures.join(format!("{name}.png")), LARGEST).ok()?;
            let image = image::load_from_memory(&png).ok()?.to_rgba8();
            let side = image.width().min(image.height());
            let wide = if name.starts_with("entity/") {
                image.width()
            } else {
                side
            };
            let square = image::imageops::crop_imm(&image, 0, 0, wide, side).to_image();
            Some(Texture {
                width: wide,
                height: side,
                rgba: square.into_raw(),
            })
        })
    }

    pub(super) fn from(read: impl Fn(&str) -> Option<Texture>) -> Option<Self> {
        let item = |name: &str| read(name).map(|t| (sprite(&t), t));
        let ore = read("block/diamond_ore")?;
        let cracked: Option<Vec<_>> = (0..STAGES)
            .map(|i| cracked(&ore, &read(&format!("block/destroy_stage_{i}"))?))
            .collect();
        let mut ores = vec![ore];
        ores.extend(cracked?);
        let stool = strip(&[&read("block/barrel_side")?, &read("block/barrel_top")?])?;
        let whole = [0., 0., 1., 1.];
        let anvil = strip(&[&read("block/anvil")?, &read("block/anvil_top")?])?;
        let green = read("entity/creeper/creeper")?;
        let mut flash = green.clone();
        for p in flash.rgba.as_chunks_mut::<4>().0 {
            p[..3].iter_mut().for_each(|c| *c = 200 + *c / 5);
        }
        Some(Self {
            cast: Cast::from(&read)?,
            sparks: Sparks::from(&read)?,
            anvil: (self::anvil(), anvil),
            creeper: (creeper(), [green, flash]),
            smoke: Texture {
                width: 1,
                height: 1,
                rgba: vec![214, 214, 218, 255],
            },
            pickaxe: item("item/iron_pickaxe")?,
            apple: item("item/apple")?,
            cookie: item("item/cookie")?,
            torch: item("block/torch")?,
            ore: (cube([16.; 3], whole, whole), ores),
            stool: (
                cube([STOOL; 3], [0., 0., 0.5, 1.], [0.5, 0., 1., 1.]),
                stool,
            ),
            book: ([half(-1.), half(1.)], paper()),
            page: slab([2.2, 0., 0.], [4.2, 6., 0.12], PAGES),
            scrap: cube([1.; 3], [0.4, 0.4, 0.55, 0.55], [0.4, 0.4, 0.55, 0.55]),
        })
    }

    pub(super) fn sparks(&self, hands: &Hands) -> Option<&Sparks> {
        hands.effects.then_some(&self.sparks)
    }

    pub(super) fn shapes<'a>(&'a self, idle: &Idle, hands: &Hands, out: &mut Out<'a>) {
        for (prop, since, left) in idle.props() {
            if since > 0. {
                self.arrive(prop, idle, hands, [since, left], out);
            }
            let grown = (since.min(left) / POP).clamp(0., 1.) * idle.share();
            if grown <= 0. {
                continue;
            }
            match prop {
                Prop::Pickaxe => out.solid.push(held(
                    (&self.pickaxe.0, &self.pickaxe.1),
                    hands.right * tool(),
                    grown,
                )),
                Prop::Torch => out.solid.push(held(
                    (&self.torch.0, &self.torch.1),
                    hands.right * small(),
                    grown,
                )),
                Prop::Bone | Prop::Sword | Prop::Flint | Prop::Ball => {
                    self.holds(prop, hands, grown, &mut out.solid)
                }
                Prop::Dog | Prop::Zombie | Prop::Chicken | Prop::Tnt | Prop::Golem => {
                    self.tale(prop, idle, hands, grown, out);
                }
                Prop::Food => {
                    let food = if hands.festive {
                        &self.cookie
                    } else {
                        &self.apple
                    };
                    out.solid.push(held(
                        (&food.0, &food.1),
                        hands.right * small(),
                        grown * BITE_SIZED,
                    ));
                    for bite in idle.beats().filter(|t| (0. ..FALLS).contains(t)) {
                        let mouth = hands.body.transform_point3(Vec3::new(0., -1.5, -5.5) / 16.);
                        out.solid.extend(self.scraps(
                            &food.1,
                            mouth * 16.,
                            bite,
                            hands.bits(3),
                            [9., 8.],
                            0.7,
                        ));
                    }
                }
                Prop::Ore => {
                    let ahead = Mat4::from_rotation_y(-ORE_YAW);
                    let at = ahead.transform_point3(Vec3::new(0., GROUND, -ORE_AWAY));
                    let hits = idle.beats().filter(|t| *t >= 0.).count();
                    let broken = idle.beats().last().is_some_and(|t| t >= 0.);
                    let (part, stages) = &self.ore;
                    if !broken {
                        let grown = (since / POP).min(1.) * idle.share();
                        out.solid.push(Shape {
                            root: part,
                            base: Mat4::from_translation(at / 16.)
                                * ahead
                                * Mat4::from_scale(Vec3::splat(grown)),
                            texture: &stages[(hits * 2).min(STAGES)],
                        });
                    }
                    let total = idle.beats().count();
                    for (i, hit) in idle.beats().enumerate() {
                        if !(0. ..FALLS).contains(&hit) {
                            continue;
                        }
                        let near = ahead.transform_vector3(Vec3::new(0., 0., 7.));
                        let last = i + 1 == total;
                        let from = if last {
                            at - Vec3::Y * 8.
                        } else {
                            at + near - Vec3::Y * 14.
                        };
                        let (count, spread) = if last {
                            (22, [28., 40.])
                        } else {
                            (4, [16., 18.])
                        };
                        out.solid.extend(self.scraps(
                            &stages[0],
                            from,
                            hit,
                            hands.bits(count),
                            spread,
                            1.9,
                        ));
                    }
                }
                Prop::Stool => out.solid.push(Shape {
                    root: &self.stool.0,
                    base: Mat4::from_translation(Vec3::Y * GROUND / 16.)
                        * Mat4::from_rotation_y(-STOOL_YAW)
                        * Mat4::from_scale(Vec3::splat(grown)),
                    texture: &self.stool.1,
                }),
                Prop::Anvil => {
                    let [hit, gone] = [0, 1].map(|i| idle.beat(i));
                    let tall = if gone < 0. {
                        1. - idle.value(Joint::Squash)
                    } else {
                        0.1
                    };
                    let fall = (-hit / DROP).clamp(0., 1.);
                    let bottom = GROUND
                        - if hit < 0. {
                            34. + 46. * fall * (2. - fall)
                        } else {
                            34. * tall
                        };
                    let at = Vec3::Y * bottom;
                    let base = Mat4::from_translation(at / 16.) * Mat4::from_rotation_y(0.5);
                    if gone < 0. && since > 0. {
                        out.solid.push(Shape {
                            root: &self.anvil.0,
                            base,
                            texture: &self.anvil.1,
                        });
                    }
                    if (0. ..FALLS).contains(&hit) {
                        let feet = Vec3::Y * (GROUND - 1.);
                        out.solid.extend(self.scraps(
                            &self.smoke,
                            feet,
                            hit,
                            hands.bits(14),
                            [40., 16.],
                            1.5,
                        ));
                    }
                    if (0. ..FALLS).contains(&gone) {
                        let middle = at - Vec3::Y * 8.;
                        out.solid.extend(self.scraps(
                            &self.anvil.1,
                            middle,
                            gone,
                            hands.bits(20),
                            [34., 44.],
                            1.9,
                        ));
                    }
                }
                Prop::Creeper => {
                    let [lit, burst] = [0, 1].map(|i| idle.beat(i));
                    let [from, to, behind] = CREEPER;
                    let come = (since / (since - lit)).clamp(0., 1.);
                    let come = come * come * (3. - 2. * come);
                    let at = Vec3::new(from + (to - from) * come, GROUND, behind);
                    if burst < 0. {
                        let fuse = (lit / (lit - burst)).clamp(0., 1.);
                        let blinks = lit > 0. && (lit * (3. + 5. * fuse)).fract() < 0.5;
                        let fat = 1.
                            + 0.22 * fuse * fuse
                            + if lit > 0. {
                                0.02 * (lit * 60.).sin()
                            } else {
                                0.
                            };
                        let bob = Vec3::Y
                            * -0.5
                            * (come * 22.).sin().abs()
                            * f32::from(u8::from(lit < 0.));
                        let (part, looks) = &self.creeper;
                        out.solid.push(Shape {
                            root: part,
                            base: Mat4::from_translation((at + bob) / 16.)
                                * Mat4::from_rotation_y(-0.75)
                                * Mat4::from_scale(
                                    Vec3::new(fat, 1. + (fat - 1.) * 0.4, fat) * grown,
                                ),
                            texture: &looks[usize::from(blinks)],
                        });
                    } else if burst < FALLS {
                        let middle = at - Vec3::Y * 12.;
                        out.solid.extend(self.scraps(
                            &self.smoke,
                            middle,
                            burst,
                            hands.bits(34),
                            [36., 62.],
                            3.2,
                        ));
                        out.solid.extend(self.scraps(
                            &self.creeper.1[0],
                            middle,
                            burst,
                            hands.bits(16),
                            [30., 52.],
                            2.,
                        ));
                    }
                }
                Prop::Book => {
                    let at = hands.body
                        * Mat4::from_translation(Vec3::new(0., 5.6, -9.6) / 16.)
                        * Mat4::from_rotation_x(0.75)
                        * Mat4::from_scale(Vec3::splat(grown));
                    let (halves, texture) = &self.book;
                    for (part, open) in halves.iter().zip([0.35, -0.35]) {
                        out.solid.push(Shape {
                            root: part,
                            base: at * Mat4::from_rotation_y(open),
                            texture,
                        });
                    }
                    for turned in idle.beats().filter(|t| (0. ..0.6).contains(t)) {
                        let part = turned / 0.6;
                        let soft = part * part * (3. - 2. * part);
                        let angle = 0.5 + soft * (PI - 1.);
                        out.solid.push(Shape {
                            root: &self.page,
                            base: at * Mat4::from_rotation_y(-angle),
                            texture,
                        });
                    }
                }
            }
        }
    }

    fn scraps<'a>(
        &'a self,
        texture: &'a Texture,
        from: Vec3,
        since: f32,
        count: u32,
        [wide, up]: [f32; 2],
        dot: f32,
    ) -> impl Iterator<Item = Shape<'a>> {
        (0..count).map(move |i| {
            let chance = |k: u32| crate::rain::hash(i * 7 + k);
            let thrown = Vec3::new(
                (chance(1) - 0.5) * 2. * wide,
                -chance(2) * up,
                (chance(3) - 0.5) * 2. * wide,
            );
            let mut at = from + thrown * since + Vec3::Y * GRAVITY * since * since / 2.;
            at.y = at.y.min(GROUND);
            let size = dot * (0.6 + 0.8 * chance(4)) * (1. - since / FALLS).sqrt();
            Shape {
                root: &self.scrap,
                base: Mat4::from_translation(at / 16.) * Mat4::from_scale(Vec3::splat(size)),
                texture,
            }
        })
    }
}

pub(super) fn held<'a>(
    (part, texture): (&'a Part, &'a Texture),
    base: Mat4,
    grown: f32,
) -> Shape<'a> {
    let middle = Mat4::from_translation(Vec3::splat(-0.5));
    let base = base * Mat4::from_scale(Vec3::splat(grown)) * middle;
    Shape {
        root: part,
        base,
        texture,
    }
}

fn grip() -> Mat4 {
    Mat4::from_rotation_x(-FRAC_PI_2)
        * Mat4::from_rotation_y(PI)
        * Mat4::from_translation(Vec3::new(0.0625, 0.125, -0.625))
}

pub(super) fn tool() -> Mat4 {
    grip()
        * Mat4::from_translation(Vec3::new(0., 4., 0.5) / 16.)
        * Mat4::from_euler(EulerRot::XYZ, 0., -FRAC_PI_2, 55f32.to_radians())
        * Mat4::from_scale(Vec3::splat(0.85))
}

pub(super) fn small() -> Mat4 {
    grip()
        * Mat4::from_translation(Vec3::new(0., 3., 1.) / 16.)
        * Mat4::from_scale(Vec3::splat(0.55))
}

pub(super) fn quad(
    normal: [f32; 3],
    at: Vec3,
    along: Vec3,
    down: Vec3,
    [u0, v0, u1, v1]: [f32; 4],
) -> Face {
    let corner = |p: Vec3, u: f32, v: f32| [p.x, p.y, p.z, u, v];
    Face {
        normal,
        vertices: [
            corner(at, u0, v0),
            corner(at + along, u1, v0),
            corner(at + along + down, u1, v1),
            corner(at + down, u0, v1),
        ],
    }
}

pub(super) fn part(faces: Vec<Face>) -> Part {
    Part {
        name: "prop".into(),
        pose: [0., 0., 0., 0., 0., 0., 1., 1., 1.],
        faces,
        children: Vec::new(),
    }
}

pub(super) fn cube([w, h, d]: [f32; 3], side: [f32; 4], top: [f32; 4]) -> Part {
    let (x, z) = (w / 2., d / 2.);
    let (across, deep, down) = (Vec3::X * w, Vec3::Z * d, Vec3::Y * h);
    let back = Vec3::new(-x, -h, z);
    let front = Vec3::new(-x, -h, -z);
    let other = Vec3::new(x, -h, -z);
    part(vec![
        quad([0., 0., -1.], front, across, down, side),
        quad([0., 0., 1.], back, across, down, side),
        quad([-1., 0., 0.], front, deep, down, side),
        quad([1., 0., 0.], other, deep, down, side),
        quad([0., -1., 0.], front, across, deep, top),
        quad([0., 1., 0.], front + down, across, deep, top),
    ])
}

fn slab([x, y, z]: [f32; 3], [w, h, d]: [f32; 3], colour: f32) -> Part {
    let uv = [colour, 0.5, colour, 0.5];
    let mut slab = cube([w, h, d], uv, uv);
    for corner in slab.faces.iter_mut().flat_map(|f| &mut f.vertices) {
        corner[0] += x;
        corner[1] += y + h / 2.;
        corner[2] += z;
    }
    slab
}

fn anvil() -> Part {
    let blocks = [
        ([2., 0., 2.], [14., 4., 14.]),
        ([4., 4., 3.], [12., 5., 13.]),
        ([6., 5., 4.], [10., 10., 12.]),
        ([3., 10., 0.], [13., 16., 16.]),
    ];
    let faces = blocks.map(|([x0, y0, z0], [x1, y1, z1])| {
        let side = [x0 / 32., 1. - y1 / 16., x1 / 32., 1. - y0 / 16.];
        let top = [0.5 + x0 / 32., z0 / 16., 0.5 + x1 / 32., z1 / 16.];
        let mut block = cube([x1 - x0, y1 - y0, z1 - z0], side, top);
        for corner in block.faces.iter_mut().flat_map(|f| &mut f.vertices) {
            corner[0] += (x0 + x1) / 2. - 8.;
            corner[1] -= y0;
            corner[2] += (z0 + z1) / 2. - 8.;
        }
        block.faces
    });
    part(faces.concat())
}

fn creeper() -> Part {
    let sheet = [64., 32.];
    let mut faces = skinned(sheet, [0., 0.], [-4., -26., -4.], [8., 8., 8.]);
    faces.extend(skinned(sheet, [16., 16.], [-4., -18., -2.], [8., 12., 4.]));
    for (x, z) in [(-4., 2.), (0., 2.), (-4., -6.), (0., -6.)] {
        faces.extend(skinned(sheet, [0., 16.], [x, -6., z], [4., 6., 4.]));
    }
    part(faces)
}

pub(super) fn skinned(
    [wide, tall]: [f32; 2],
    [u, v]: [f32; 2],
    at: [f32; 3],
    [w, h, d]: [f32; 3],
) -> Vec<Face> {
    let at = Vec3::from_array(at);
    let (across, down, deep) = (Vec3::X * w, Vec3::Y * h, Vec3::Z * d);
    let on = |x: f32, y: f32, w: f32, h: f32| {
        [
            (u + x) / wide,
            (v + y) / tall,
            (u + x + w) / wide,
            (v + y + h) / tall,
        ]
    };
    vec![
        quad([0., 0., -1.], at, across, down, on(d, d, w, h)),
        quad([-1., 0., 0.], at + deep, -deep, down, on(0., d, d, h)),
        quad([1., 0., 0.], at + across, deep, down, on(d + w, d, d, h)),
        quad(
            [0., 0., 1.],
            at + across + deep,
            -across,
            down,
            on(2. * d + w, d, w, h),
        ),
        quad([0., -1., 0.], at + deep, across, -deep, on(d, 0., w, d)),
        quad([0., 1., 0.], at + down, across, deep, on(d + w, 0., w, d)),
    ]
}

fn half(side: f32) -> Part {
    let mut cover = slab([side * 2.5, 0., -0.5], [5., 7., 0.5], COVER);
    cover
        .faces
        .extend(slab([side * 2.2, 0., 0.1], [4.4, 6.2, 0.7], PAGES).faces);
    cover
}

fn paper() -> Texture {
    Texture {
        width: 2,
        height: 1,
        rgba: vec![128, 74, 42, 255, 236, 228, 204, 255],
    }
}

pub(super) fn sprite(texture: &Texture) -> Part {
    let side = texture.width as i32;
    let dot = 16. / side as f32;
    let inked = |x: i32, y: i32| {
        let inside = (0..side).contains(&x) && (0..side).contains(&y);
        inside && texture.rgba[((y * side + x) * 4 + 3) as usize] >= 128
    };
    let (near, far) = (7.5, 8.5);
    let (across, down, deep) = (Vec3::X * 16., Vec3::Y * -16., Vec3::Z);
    let whole = [0., 0., 1., 1.];
    let mut faces = vec![
        quad([0., 0., -1.], Vec3::new(0., 16., near), across, down, whole),
        quad([0., 0., 1.], Vec3::new(0., 16., far), across, down, whole),
    ];
    for (x, y) in (0..side).flat_map(|y| (0..side).map(move |x| (x, y))) {
        if !inked(x, y) {
            continue;
        }
        let (u, v) = (
            (x as f32 + 0.5) / side as f32,
            (y as f32 + 0.5) / side as f32,
        );
        let uv = [u, v, u, v];
        let at = Vec3::new(x as f32 * dot, 16. - y as f32 * dot, near);
        let (wide, tall) = (Vec3::X * dot, Vec3::Y * -dot);
        if !inked(x - 1, y) {
            faces.push(quad([-1., 0., 0.], at, deep, tall, uv));
        }
        if !inked(x + 1, y) {
            faces.push(quad([1., 0., 0.], at + wide, deep, tall, uv));
        }
        if !inked(x, y - 1) {
            faces.push(quad([0., 1., 0.], at, wide, deep, uv));
        }
        if !inked(x, y + 1) {
            faces.push(quad([0., -1., 0.], at + tall, wide, deep, uv));
        }
    }
    part(faces)
}

fn cracked(block: &Texture, crack: &Texture) -> Option<Texture> {
    if (block.width, block.height) != (crack.width, crack.height) {
        return None;
    }
    let mut out = block.clone();
    let marks = crack.rgba.as_chunks::<4>().0;
    for (p, c) in out.rgba.as_chunks_mut::<4>().0.iter_mut().zip(marks) {
        if c[3] > FAINT {
            for (p, c) in p[..3].iter_mut().zip(c) {
                *p = (u32::from(*p) * u32::from(*c) * 2 / 255).min(255) as u8;
            }
        }
    }
    Some(out)
}

pub(super) fn strip(tiles: &[&Texture]) -> Option<Texture> {
    let (width, height) = (tiles[0].width, tiles[0].height);
    if tiles.iter().any(|t| (t.width, t.height) != (width, height)) {
        return None;
    }
    let row = width as usize * 4;
    let rows =
        (0..height as usize).flat_map(|y| tiles.iter().map(move |t| &t.rgba[y * row..][..row]));
    Some(Texture {
        width: width * tiles.len() as u32,
        height,
        rgba: rows.flatten().copied().collect(),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn plain(_: &str) -> Option<Texture> {
        Some(Texture {
            width: 16,
            height: 16,
            rgba: vec![180; 16 * 16 * 4],
        })
    }

    pub(crate) fn props() -> Props {
        Props::from(plain).unwrap()
    }

    #[test]
    fn a_missing_texture_means_no_props() {
        for gone in [
            "item/apple",
            "block/destroy_stage_7",
            "block/anvil_top",
            "entity/wolf/wolf",
            "particle/sweep_3",
        ] {
            assert!(
                Props::from(|name| plain(name).filter(|_| name != gone)).is_none(),
                "{gone}"
            );
        }
    }

    #[test]
    fn without_effects_nothing_flies_off_and_the_props_stay() {
        let props = props();
        let shown = |effects: bool| {
            let hands = Hands {
                body: Mat4::IDENTITY,
                right: Mat4::IDENTITY,
                festive: false,
                effects,
                walked: 0.,
            };
            let (mut bits, mut whole) = (0, 0);
            for action in 0..crate::clean_idle::COUNT {
                for part in 1..100 {
                    let idle = Idle::showing(action, part as f32 / 100.);
                    let mut out = Out {
                        solid: Vec::new(),
                        air: Vec::new(),
                    };
                    props.shapes(&idle, &hands, &mut out);
                    for shape in &out.solid {
                        if std::ptr::eq(shape.root, &props.scrap) {
                            bits += 1;
                        } else {
                            whole += 1;
                        }
                    }
                }
            }
            (bits, whole)
        };
        let ((some, with), (none, without)) = (shown(true), shown(false));
        assert!(some > 0 && with > 0);
        assert_eq!((none, without), (0, with));
    }

    #[test]
    fn a_sprite_has_an_edge_all_the_way_round() {
        let mut texture = plain("").unwrap();
        texture.rgba.fill(0);
        for (x, y) in [(3, 3), (4, 3), (4, 4)] {
            texture.rgba[(y * 16 + x) * 4 + 3] = 255;
        }
        assert_eq!(sprite(&texture).faces.len(), 2 + 8);
    }

    #[test]
    fn cracks_darken_the_block_where_they_are() {
        let block = plain("").unwrap();
        let mut crack = plain("").unwrap();
        crack.rgba.fill(0);
        crack.rgba[..4].copy_from_slice(&[64, 64, 64, 255]);
        let both = cracked(&block, &crack).unwrap();
        assert!(both.rgba[0] < 100 && both.rgba[4] == 180);
    }
}
