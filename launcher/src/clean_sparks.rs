use crate::clean_props::{part, quad, FALLS, GROUND};
use crate::clean_sprite::Shape;
use crate::rain::hash;
use glam::{Mat4, Vec3};
use horizon_cosmetics::{Part, Texture};

const GRAVITY: f32 = 150.;
const PUFF: f32 = 0.9;
const SMOKE: f32 = 0.8;
const EVERY: f32 = 0.09;
const BLAST: f32 = 0.34;
const SWEEP: f32 = 0.2;
const CRIT: f32 = 0.45;
const HEART: f32 = 1.1;

pub(super) struct Out<'a> {
    pub solid: Vec<Shape<'a>>,
    pub air: Vec<Shape<'a>>,
}

pub(super) struct Sparks {
    flat: Part,
    bits: Vec<Part>,
    white: [Vec<Texture>; 2],
    dark: [Vec<Texture>; 2],
    blast: [Vec<Texture>; 3],
    sweep: Vec<Texture>,
    crit: [Texture; 2],
    damage: Texture,
    heart: Texture,
}

pub(super) fn tinted(texture: &Texture, colour: [f32; 3], share: f32) -> Texture {
    let mut out = texture.clone();
    for p in out.rgba.as_chunks_mut::<4>().0 {
        for (c, to) in p[..3].iter_mut().zip(colour) {
            *c = (f32::from(*c) * (1. - share) + to * share) as u8;
        }
    }
    out
}

fn tile(uv: [f32; 4]) -> Part {
    part(vec![quad(
        [0., 0., -1.],
        Vec3::new(-0.5, -0.5, 0.),
        Vec3::X,
        Vec3::Y,
        uv,
    )])
}

fn frame(frames: &[Texture], part: f32) -> &Texture {
    &frames[((part * frames.len() as f32) as usize).min(frames.len() - 1)]
}

impl Sparks {
    pub(super) fn from(read: &impl Fn(&str) -> Option<Texture>) -> Option<Self> {
        let one = |name: &str| read(&format!("particle/{name}"));
        let run = |name: &str, count: usize| {
            (0..count)
                .map(|i| one(&format!("{name}_{i}")))
                .collect::<Option<Vec<_>>>()
        };
        let mut cloud = run("generic", 8)?;
        cloud.reverse();
        let burst = run("explosion", 16)?;
        let grey = |frames: &[Texture], shade: f32| -> Vec<Texture> {
            frames.iter().map(|t| tinted(t, [shade; 3], 1.)).collect()
        };
        let crit = one("critical_hit")?;
        Some(Self {
            flat: tile([0., 0., 1., 1.]),
            bits: (0..16u8)
                .map(|i| {
                    let [u, v] = [i % 4, i / 4].map(|k| f32::from(k) / 4.);
                    tile([u, v, u + 0.25, v + 0.25])
                })
                .collect(),
            white: [grey(&cloud, 236.), grey(&cloud, 196.)],
            dark: [grey(&cloud, 92.), grey(&cloud, 64.)],
            blast: [240., 206., 172.].map(|shade| grey(&burst, shade)),
            sweep: run("sweep", 8)?,
            crit: [tinted(&crit, [255., 236., 170.], 0.8), crit],
            damage: one("damage")?,
            heart: one("heart")?,
        })
    }

    fn put<'a>(&'a self, mut at: Vec3, size: f32, texture: &'a Texture, out: &mut Out<'a>) {
        at.y = at.y.min(GROUND - size / 2.);
        let base = Mat4::from_translation(at / 16.) * Mat4::from_scale(Vec3::splat(size));
        out.air.push(Shape {
            root: &self.flat,
            base,
            texture,
        });
    }

    pub(super) fn bits<'a>(
        &'a self,
        texture: &'a Texture,
        from: Vec3,
        since: f32,
        count: u32,
        [wide, up]: [f32; 2],
        out: &mut Out<'a>,
    ) {
        if !(0. ..FALLS).contains(&since) {
            return;
        }
        for i in 0..count {
            let chance = |k: u32| hash(i * 7 + k);
            let thrown = Vec3::new(
                (chance(1) - 0.5) * 2. * wide,
                -chance(2) * up,
                (chance(3) - 0.5) * 2. * wide,
            );
            let mut at = from + thrown * since + Vec3::Y * GRAVITY * since * since / 2.;
            at.y = at.y.min(GROUND - 1.);
            let size = (1.6 + 1.6 * chance(4)) * (1. - since / FALLS).sqrt();
            let base = Mat4::from_translation(at / 16.) * Mat4::from_scale(Vec3::splat(size));
            let root = &self.bits[(chance(5) * 16.) as usize % 16];
            out.air.push(Shape {
                root,
                base,
                texture,
            });
        }
    }

    pub(super) fn puff<'a>(
        &'a self,
        from: Vec3,
        since: f32,
        count: u32,
        wide: f32,
        out: &mut Out<'a>,
    ) {
        self.cloud(&self.white, from, since, count, wide, out);
    }

    pub(super) fn soot<'a>(
        &'a self,
        from: Vec3,
        since: f32,
        count: u32,
        wide: f32,
        out: &mut Out<'a>,
    ) {
        self.cloud(&self.dark, from, since, count, wide, out);
    }

    fn cloud<'a>(
        &'a self,
        shades: &'a [Vec<Texture>; 2],
        from: Vec3,
        since: f32,
        count: u32,
        wide: f32,
        out: &mut Out<'a>,
    ) {
        for i in 0..count {
            let chance = |k: u32| hash(i * 11 + k);
            let part = since / (PUFF * (0.55 + 0.45 * chance(5)));
            if !(0. ..1.).contains(&part) {
                continue;
            }
            let way =
                Vec3::new(chance(1) - 0.5, (chance(2) - 0.55) * 0.5, chance(3) - 0.5) * 2. * wide;
            let at =
                from + way * (0.35 + 0.65 * (1. - (1. - part) * (1. - part))) - Vec3::Y * 5. * part;
            let size = 3.6 + 6.4 * chance(4) * chance(6);
            self.put(at, size, frame(&shades[i as usize % 2], part), out);
        }
    }

    pub(super) fn smoulder<'a>(&'a self, from: Vec3, since: f32, burned: f32, out: &mut Out<'a>) {
        let last = (since.min(burned) / EVERY) as i32;
        for k in (0..=last).rev().take((SMOKE / EVERY) as usize + 1) {
            let part = (since - k as f32 * EVERY) / SMOKE;
            if !(0. ..1.).contains(&part) {
                continue;
            }
            let chance = |n: u32| hash(k as u32 * 5 + n) - 0.5;
            let at = from + Vec3::new(chance(1) * 4., -13. * part, chance(2) * 4.);
            self.put(at, 4.4, frame(&self.dark[k as usize % 2], part), out);
        }
    }

    pub(super) fn blast<'a>(&'a self, from: Vec3, since: f32, out: &mut Out<'a>) {
        for i in 0..20u32 {
            let part = (since - 0.018 * i as f32) / BLAST;
            if !(0. ..1.).contains(&part) {
                continue;
            }
            let chance = |k: u32| hash(i * 13 + k) - 0.5;
            let wide = 1. + 0.09 * i as f32;
            let at = from
                + Vec3::new(
                    chance(1) * 24. * wide,
                    chance(2) * 13. * wide - 5.,
                    -14. + chance(3) * 12.,
                );
            self.put(
                at,
                18. + 12. * chance(4),
                frame(&self.blast[i as usize % 3], part),
                out,
            );
        }
    }

    pub(super) fn sweep<'a>(&'a self, at: Vec3, since: f32, out: &mut Out<'a>) {
        if (0. ..SWEEP).contains(&since) {
            self.put(at, 26., frame(&self.sweep, since / SWEEP), out);
        }
    }

    pub(super) fn crits<'a>(&'a self, from: Vec3, since: f32, out: &mut Out<'a>) {
        if !(0. ..CRIT).contains(&since) {
            return;
        }
        for i in 0..14u32 {
            let chance = |k: u32| hash(i * 9 + k) - 0.5;
            let way = Vec3::new(chance(1), chance(2), chance(3)) * 44.;
            let at = from + way * (1. - (-7. * since).exp()) + Vec3::Y * 40. * since * since;
            let size = 3.4 * (1. - since / CRIT).sqrt();
            self.put(at, size, &self.crit[i as usize % 2], out);
        }
        for i in 0..3 {
            let side = [-4., 3., 0.][i];
            let at = from
                + Vec3::new(
                    side * (1. + 3. * since),
                    -8. - 14. * since + 40. * since * since,
                    -6.,
                );
            self.put(at, 3.8, &self.damage, out);
        }
    }

    pub(super) fn hearts<'a>(&'a self, from: Vec3, since: f32, out: &mut Out<'a>) {
        for i in 0..5 {
            let part = (since - 0.16 * i as f32) / HEART;
            if !(0. ..1.).contains(&part) {
                continue;
            }
            let side = [-6., 5., -1., 8., -9.][i];
            let size = 5. * (part * 8.).min(1.) * ((1. - part) * 5.).min(1.);
            self.put(
                from + Vec3::new(side, -11. * part, -5.),
                size,
                &self.heart,
                out,
            );
        }
    }
}
