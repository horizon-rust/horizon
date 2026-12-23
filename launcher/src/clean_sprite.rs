use glam::{Mat3, Mat4, Vec3};
use horizon_cosmetics::{pose_matrix, Part, Texture};

pub(super) const FINE: usize = 2;
const TIE: f32 = 0.02;

pub(super) struct Shape<'a> {
    pub(super) root: &'a Part,
    pub(super) base: Mat4,
    pub(super) texture: &'a Texture,
}

#[derive(Default)]
pub(super) struct Canvas {
    colour: Vec<[u8; 4]>,
    depth: Vec<f32>,
    pub(super) out: Vec<[f32; 4]>,
    size: (usize, usize),
    used: (usize, usize),
}

struct Quad<'a> {
    at: Vec3,
    along: Vec3,
    down: Vec3,
    uv: [[f32; 2]; 3],
    light: u32,
    texture: &'a Texture,
}

impl Canvas {
    pub(super) fn begin(&mut self, (w, h): (usize, usize)) {
        let all = w * h * FINE * FINE;
        if self.colour.len() < all {
            self.colour.resize(all, [0; 4]);
            self.depth.resize(all, f32::INFINITY);
        }
        self.out.clear();
        self.out.resize(w * h, [0.; 4]);
        self.size = (w, h);
        self.used = (h, 0);
    }

    pub(super) fn add(&mut self, shapes: &[Shape], view: Mat4, gain: f32) {
        let (w, h) = self.size;
        let (fw, fh) = (w * FINE, h * FINE);
        let mut quads = Vec::with_capacity(128);
        for shape in shapes {
            gather(
                shape.root,
                view * shape.base,
                shape.texture,
                gain,
                &mut quads,
            );
        }
        let (mut top, mut end) = (fh, 0);
        for quad in &quads {
            let (from, to) = rows(quad, fh);
            (top, end) = (top.min(from), end.max(to));
            fill(quad, (from, to), fw, self);
        }
        let (top, end) = (top / FINE, end.div_ceil(FINE));
        let share = 1. / (FINE * FINE) as f32;
        for y in top..end {
            let fine = &self.colour[y * FINE * fw..][..FINE * fw];
            let (upper, lower) = fine.split_at(fw);
            let row = &mut self.out[y * w..][..w];
            for ((p, a), b) in row
                .iter_mut()
                .zip(upper.as_chunks::<2>().0)
                .zip(lower.as_chunks::<2>().0)
            {
                let four = [a[0], a[1], b[0], b[1]];
                if four == [[0; 4]; 4] {
                    continue;
                }
                let sum = |k: usize| four.iter().map(|c| u32::from(c[k])).sum::<u32>() as f32;
                let cover = sum(3) * share / 255.;
                let over = [sum(0) * share, sum(1) * share, sum(2) * share, cover];
                for (p, over) in p.iter_mut().zip(over) {
                    *p = over + *p * (1. - cover);
                }
            }
        }
        if top < end {
            self.colour[top * FINE * fw..end * FINE * fw].fill([0; 4]);
            self.used = (self.used.0.min(top), self.used.1.max(end));
        }
    }

    pub(super) fn finish(&mut self) -> &[[f32; 4]] {
        let (top, end) = self.used;
        if top < end {
            let row = self.size.0 * FINE * FINE;
            self.depth[top * row..end * row].fill(f32::INFINITY);
        }
        &self.out
    }
}

pub(super) fn reach<'a>(shapes: impl Iterator<Item = &'a Shape<'a>>, view: Mat4) -> [f32; 2] {
    fn widen(part: &Part, parent: Mat4, ends: &mut [f32; 2]) {
        let m = parent * pose_matrix(part.pose);
        for v in part.faces.iter().flat_map(|face| &face.vertices) {
            let x = m.transform_point3(Vec3::new(v[0], v[1], v[2]) / 16.).x;
            *ends = [ends[0].min(x), ends[1].max(x)];
        }
        for child in &part.children {
            widen(child, m, ends);
        }
    }
    let mut ends = [0.; 2];
    for shape in shapes {
        widen(shape.root, view * shape.base, &mut ends);
    }
    ends
}

fn gather<'a>(part: &Part, parent: Mat4, texture: &'a Texture, gain: f32, out: &mut Vec<Quad<'a>>) {
    let m = parent * pose_matrix(part.pose);
    let turn = Mat3::from_mat4(m);
    for face in &part.faces {
        let n = (turn * Vec3::from_array(face.normal)).normalize_or_zero();
        let light = (0.55 + 0.25 * (-n.y).max(0.) + 0.2 * (-n.z).max(0.)).min(1.);
        let v = |i: usize| {
            let v = face.vertices[i];
            m.transform_point3(Vec3::new(v[0], v[1], v[2]) / 16.)
        };
        let uv = |i: usize| {
            let v = face.vertices[i];
            [v[3] * texture.width as f32, v[4] * texture.height as f32]
        };
        let at = v(0);
        out.push(Quad {
            at,
            along: v(1) - at,
            down: v(3) - at,
            uv: [uv(0), uv(1), uv(3)],
            light: (light * gain * 256.) as u32,
            texture,
        });
    }
    for child in &part.children {
        gather(child, m, texture, gain, out);
    }
}

fn span(from: f32, step: f32, lo: &mut f32, hi: &mut f32) {
    if step.abs() < 1e-9 {
        if !(0. ..=1.).contains(&from) {
            *hi = f32::NEG_INFINITY;
        }
        return;
    }
    let (a, b) = (-from / step, (1. - from) / step);
    *lo = lo.max(a.min(b));
    *hi = hi.min(a.max(b));
}

fn rows(q: &Quad, h: usize) -> (usize, usize) {
    let ends = [0., q.along.y, q.down.y, q.along.y + q.down.y].map(|y| y + q.at.y);
    let top = ends.iter().copied().fold(f32::INFINITY, f32::min);
    let end = ends.iter().copied().fold(0., f32::max);
    let end = (end.ceil() as usize).min(h);
    ((top.floor().max(0.) as usize).min(end), end)
}

fn fill(q: &Quad, (top, end): (usize, usize), w: usize, canvas: &mut Canvas) {
    let (a, d) = (q.along, q.down);
    let area = a.x * d.y - a.y * d.x;
    if area.abs() < 1e-4 {
        return;
    }
    let (sx, sy) = (d.y / area, -d.x / area);
    let (tx, ty) = (-a.y / area, a.x / area);
    let mix =
        |k: usize, s: f32, t: f32| s * (q.uv[1][k] - q.uv[0][k]) + t * (q.uv[2][k] - q.uv[0][k]);
    let (du, dv, dz) = (mix(0, sx, tx), mix(1, sx, tx), sx * a.z + tx * d.z);
    let (tw, th) = (q.texture.width as usize, q.texture.height as usize);
    for y in top..end {
        let (px, py) = (0.5 - q.at.x, y as f32 + 0.5 - q.at.y);
        let (s, t) = (px * sx + py * sy, px * tx + py * ty);
        let (mut lo, mut hi) = (0f32, (w - 1) as f32);
        span(s, sx, &mut lo, &mut hi);
        span(t, tx, &mut lo, &mut hi);
        if hi < lo {
            continue;
        }
        let (x0, x1) = (lo.ceil() as usize, hi.floor() as usize);
        if x0 > x1 {
            continue;
        }
        let u0 = q.uv[0][0] + mix(0, s, t);
        let v0 = q.uv[0][1] + mix(1, s, t);
        let z0 = q.at.z + s * a.z + t * d.z;
        let colour = &mut canvas.colour[y * w + x0..=y * w + x1];
        let depth = &mut canvas.depth[y * w + x0..=y * w + x1];
        for (i, (c, near)) in colour.iter_mut().zip(depth).enumerate() {
            let x = (x0 + i) as f32;
            let z = z0 + x * dz;
            if z + TIE >= *near {
                continue;
            }
            let (u, v) = ((u0 + x * du) as usize, (v0 + x * dv) as usize);
            let at = (v.min(th - 1) * tw + u.min(tw - 1)) * 4;
            let texel = &q.texture.rgba[at..at + 4];
            if texel[3] < 128 {
                continue;
            }
            *near = z;
            let lit = |k: usize| ((u32::from(texel[k]) * q.light) >> 8).min(255) as u8;
            *c = [lit(0), lit(1), lit(2), 255];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_cosmetics::preview::{self, Draw};

    #[test]
    fn a_second_layer_covers_the_first_but_not_what_stands_before_it() {
        use crate::clean_props::cube;
        let plain = |c: u8| Texture {
            width: 1,
            height: 1,
            rgba: vec![c, c, c, 255],
        };
        let (dark, bright) = (plain(40), plain(200));
        let block = cube([16.; 3], [0., 0., 1., 1.], [0., 0., 1., 1.]);
        let view =
            Mat4::from_translation(Vec3::new(20., 30., 0.)) * Mat4::from_scale(Vec3::splat(20.));
        let at = |x: f32, z: f32, texture| Shape {
            root: &block,
            base: Mat4::from_translation(Vec3::new(x, 0., z)),
            texture,
        };
        let mut canvas = Canvas::default();
        for (z, seen) in [(-2., true), (2., false)] {
            canvas.begin((20, 20));
            canvas.add(&[at(0., 0., &dark)], view, 1.);
            canvas.add(&[at(0., z, &bright)], view, 1.);
            assert_eq!(canvas.finish()[10 * 20 + 10][0] > 100., seen);
        }
        canvas.begin((20, 20));
        canvas.add(&[at(0., 50., &dark)], view, 1.);
        assert!(canvas.finish()[10 * 20 + 10][3] > 0.99);
    }

    #[test]
    fn it_draws_what_the_wardrobes_renderer_draws() {
        let rgba = (0..64 * 64 * 4u32)
            .map(|i| match (i % 4, i / 4 % 11) {
                (3, 0) => 0,
                (3, _) => 255,
                _ => (i.wrapping_mul(2_654_435_761) >> 24) as u8,
            })
            .collect();
        let skin = Texture {
            width: 64,
            height: 64,
            rgba,
        };
        let mut model = preview::player_model(true);
        for part in &mut model.children {
            part.children.clear();
            if part.pose[0] != 0. {
                part.pose[0] += part.pose[0].signum() * 0.5;
            }
        }
        let (w, h) = (96, 120);
        let view = Mat4::from_translation(Vec3::new(96., 231.3, 0.))
            * Mat4::from_scale(Vec3::splat(93.))
            * Mat4::from_translation(Vec3::new(0., -1.5, 0.));
        let mut canvas = Canvas::default();
        for turn in [-1., -0.3, 0.32, 1.2] {
            let base = Mat4::from_rotation_y(turn);
            let draw = Draw {
                base,
                ..Draw::model(&model, &skin)
            };
            let fine = preview::render_view(&[draw], w as u32 * 2, h as u32 * 2, view).rgba;
            let shape = Shape {
                root: &model,
                base,
                texture: &skin,
            };
            canvas.begin((w, h));
            canvas.add(&[shape], view, 1.);
            let ours = canvas.finish();
            let off = (0..w * h).filter(|i| {
                let (x, y) = (i % w * 2, i / w * 2);
                let at = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
                (0..4).any(|k| {
                    let sum: u32 = at
                        .iter()
                        .map(|(x, y)| u32::from(fine[(y * w * 2 + x) * 4 + k]))
                        .sum();
                    let whole = if k == 3 { 255. } else { 1. };
                    (sum as f32 / 4. - ours[*i][k] * whole).abs() > 6.
                })
            });
            let off = off.count();
            assert!(off < w * h / 500, "{off} pixels differ at {turn}");
        }
    }
}
