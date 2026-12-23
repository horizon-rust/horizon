use chrono::Datelike;
use gpui::{
    canvas, div, point, prelude::*, px, size, Bounds, Context, Corners, Pixels, RenderImage,
    Subscription, Window,
};
use horizon_cosmetics::{Face, Part, Texture};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use crate::rain::hash;
use crate::sky::{motion, Motion};

const LAST_DAY: u32 = 4;
const AREA_EACH: f32 = 9_000.;
const FEWEST: f32 = 60.;
const MOST: f32 = 420.;
const BEHIND_TEXT: f32 = 0.3;
const FADE_IN: f32 = 1.6;
const FADE_OUT: f32 = 0.7;
const PHASES: usize = 4;
const BRIM: f32 = -7.;
const DROP: f32 = 6.;

type Shape = &'static [(u8, u8, u8, u8)];

const SHAPES: [Shape; 4] = [
    &[(1, 1, 1, 1)],
    &[(1, 0, 1, 1), (0, 1, 3, 1), (1, 2, 1, 1)],
    &[
        (0, 0, 1, 1),
        (2, 0, 1, 1),
        (1, 1, 1, 1),
        (0, 2, 1, 1),
        (2, 2, 1, 1),
    ],
    &[(1, 0, 1, 1), (0, 1, 1, 1), (2, 1, 1, 1), (1, 2, 1, 1)],
];

struct Kind {
    speed: f32,
    dot: f32,
    alpha: f32,
}

const KINDS: [Kind; 3] = [
    Kind {
        speed: 78.,
        dot: 3.,
        alpha: 0.95,
    },
    Kind {
        speed: 56.,
        dot: 2.,
        alpha: 0.8,
    },
    Kind {
        speed: 38.,
        dot: 1.5,
        alpha: 0.6,
    },
];

const RED: f32 = 0.25;
const WHITE: f32 = 0.75;

pub(super) fn season(today: chrono::NaiveDate) -> bool {
    today.month() == 12 || (today.month() == 1 && today.day() <= LAST_DAY)
}

pub(super) fn hat() -> (Part, Texture) {
    let tip = piece([1.5, -1.5, 0.], 1.45, [3., 3.2, 3.2], RED);
    let tip = holding(tip, piece([0., -2.8, 0.], 0.35, [2.8, 2.8, 2.8], WHITE));
    let bend = piece([0.5, -1.8, 0.4], 0.24, [6., 2.4, 6.], RED);
    let crown = piece([0., -2.1, 0.], 0.05, [8.4, 2.2, 8.4], RED);
    let crown = holding(crown, holding(bend, tip));
    let brim = piece([0., BRIM, 0.], 0., [9.8, 2.3, 9.8], WHITE);
    let head = Part {
        name: "head".into(),
        pose: posed([0.; 3], 0.),
        faces: Vec::new(),
        children: vec![holding(brim, crown)],
    };
    let texture = Texture {
        width: 2,
        height: 1,
        rgba: vec![190, 32, 38, 255, 235, 236, 240, 255],
    };
    (head, texture)
}

pub(super) fn soft(share: f32) -> f32 {
    share * share * (3. - 2. * share)
}

pub(super) fn wear(hat: &mut Part, share: f32) {
    let left = (1. - share).powi(3);
    for brim in &mut hat.children {
        brim.pose[1] = BRIM - DROP * left;
        brim.pose[6..9].fill((1. - left).max(0.05));
    }
}

fn posed([x, y, z]: [f32; 3], lean: f32) -> [f32; 9] {
    [x, y, z, 0., 0., lean, 1., 1., 1.]
}

fn holding(mut part: Part, child: Part) -> Part {
    part.children.push(child);
    part
}

fn piece(at: [f32; 3], lean: f32, [w, h, d]: [f32; 3], colour: f32) -> Part {
    let (x, z) = (w / 2., d / 2.);
    let corner =
        |sx: f32, up: bool, sz: f32| [sx * x, if up { -h } else { 0. }, sz * z, colour, 0.5];
    let side = |normal: [f32; 3], vertices: [[f32; 5]; 4]| Face { normal, vertices };
    let faces = vec![
        side(
            [0., -1., 0.],
            [
                corner(-1., true, -1.),
                corner(1., true, -1.),
                corner(1., true, 1.),
                corner(-1., true, 1.),
            ],
        ),
        side(
            [0., 1., 0.],
            [
                corner(-1., false, -1.),
                corner(1., false, -1.),
                corner(1., false, 1.),
                corner(-1., false, 1.),
            ],
        ),
        side(
            [0., 0., -1.],
            [
                corner(-1., true, -1.),
                corner(1., true, -1.),
                corner(1., false, -1.),
                corner(-1., false, -1.),
            ],
        ),
        side(
            [0., 0., 1.],
            [
                corner(-1., true, 1.),
                corner(1., true, 1.),
                corner(1., false, 1.),
                corner(-1., false, 1.),
            ],
        ),
        side(
            [-1., 0., 0.],
            [
                corner(-1., true, -1.),
                corner(-1., true, 1.),
                corner(-1., false, 1.),
                corner(-1., false, -1.),
            ],
        ),
        side(
            [1., 0., 0.],
            [
                corner(1., true, -1.),
                corner(1., true, 1.),
                corner(1., false, 1.),
                corner(1., false, -1.),
            ],
        ),
    ];
    Part {
        name: "hat".into(),
        pose: posed(at, lean),
        faces,
        children: Vec::new(),
    }
}

thread_local! {
    static CLOCK: Cell<(f32, Option<Instant>)> = const { Cell::new((0., None)) };
}

fn clock(runs: bool) -> [f32; 2] {
    let now = Instant::now();
    let (time, last) = CLOCK.get();
    let passed = last
        .filter(|_| runs)
        .map_or(0., |t| (now - t).as_secs_f32());
    let passed = passed.min(0.1);
    CLOCK.set((time + passed, runs.then_some(now)));
    [time + passed, passed]
}

fn runs(window: &Window) -> bool {
    match motion() {
        Motion::Still => false,
        Motion::Always => true,
        _ => window.is_window_active(),
    }
}

struct Flake {
    x: f32,
    y: f32,
    kind: usize,
    shape: usize,
}

fn near(h: f32) -> f32 {
    (h / 900.).clamp(1., 1.4)
}

fn flake(i: u32, time: f32, w: f32, h: f32) -> Flake {
    let kind = match i % 6 {
        0 => 0,
        1 | 2 => 1,
        _ => 2,
    };
    let wide = KINDS[kind].dot * near(h) * 3.;
    let speed = KINDS[kind].speed * near(h) * (0.8 + 0.4 * hash(i * 5 + 1));
    let travel = h + wide;
    let sway = (time * (0.3 + 0.4 * hash(i * 5 + 3)) + i as f32).sin() * 16.;
    Flake {
        x: (hash(i * 5 + 4) * w + sway).rem_euclid(w),
        y: (time * speed / travel + hash(i * 5 + 2)).fract() * travel - wide,
        kind,
        shape: (hash(i * 5 + 5) * SHAPES.len() as f32) as usize % SHAPES.len(),
    }
}

struct Sprites {
    dots: [u32; KINDS.len()],
    images: Vec<Arc<RenderImage>>,
}

impl Sprites {
    fn dots(h: f32, scale: f32) -> [u32; KINDS.len()] {
        KINDS.map(|kind| (kind.dot * near(h) * scale).round().max(1.) as u32)
    }

    fn new(dots: [u32; KINDS.len()]) -> Self {
        let mut images = Vec::with_capacity(SHAPES.len() * KINDS.len() * PHASES * PHASES);
        for (dot, kind) in dots.into_iter().zip(&KINDS) {
            for shape in SHAPES {
                for phase in 0..PHASES * PHASES {
                    let by = [phase % PHASES, phase / PHASES].map(|p| p as f32 / PHASES as f32);
                    let frame = image::Frame::new(melted(shape, dot, by, kind.alpha * BEHIND_TEXT));
                    images.push(Arc::new(RenderImage::new([frame])));
                }
            }
        }
        Self { dots, images }
    }

    fn at(&self, flake: &Flake, across: usize, down: usize) -> Arc<RenderImage> {
        let which = (flake.kind * SHAPES.len() + flake.shape) * PHASES * PHASES;
        self.images[which + down * PHASES + across].clone()
    }
}

fn melted(shape: Shape, dot: u32, [across, down]: [f32; 2], alpha: f32) -> image::RgbaImage {
    let side = dot * 3 + 1;
    let covers = |pixel: u32, from: u8, long: u8, by: f32| {
        let from = f32::from(from) * dot as f32 + by;
        let to = from + f32::from(long) * dot as f32;
        (to.min(pixel as f32 + 1.) - from.max(pixel as f32)).max(0.)
    };
    image::RgbaImage::from_fn(side, side, |x, y| {
        let parts = shape.iter();
        let part = |&(left, top, wide, tall): &(u8, u8, u8, u8)| {
            covers(x, left, wide, across) * covers(y, top, tall, down)
        };
        let cover: f32 = parts.map(part).sum();
        image::Rgba([255, 255, 255, (cover.min(1.) * alpha * 255.).round() as u8])
    })
}

fn fall(area: Bounds<Pixels>, time: f32, sprites: &Sprites, window: &mut Window) {
    let whole = window.viewport_size();
    let (w, h) = (f32::from(whole.width), f32::from(whole.height));
    let scale = window.scale_factor();
    let count = (w * h / AREA_EACH).clamp(FEWEST, MOST) as u32;
    for i in 0..count {
        let flake = flake(i, time, w, h);
        let (x, y) = (flake.x * scale, flake.y * scale);
        let phase = |v: f32| ((v - v.floor()) * PHASES as f32) as usize % PHASES;
        let side = px((sprites.dots[flake.kind] * 3 + 1) as f32 / scale);
        let whole = Bounds::new(
            point(px(x.floor() / scale), px(y.floor() / scale)),
            size(side, side),
        );
        if !whole.intersects(&area) {
            continue;
        }
        let image = sprites.at(&flake, phase(x), phase(y));
        if let Err(e) = window.paint_image(whole, whole, Corners::default(), image, 0, false) {
            eprintln!("The snow stopped: {e}");
            return;
        }
    }
}

#[derive(Default)]
pub(super) struct Snow {
    activation: Option<Subscription>,
    falls: bool,
    shown: f32,
    sprites: Option<Rc<Sprites>>,
}

impl Snow {
    pub(super) fn set(&mut self, falls: bool, cx: &mut Context<Self>) {
        if self.falls != falls {
            self.falls = falls;
            cx.notify();
        }
    }

    fn fade(&mut self, runs: bool, passed: f32) -> bool {
        self.shown = match (self.falls, runs) {
            (true, _) => (self.shown + passed / FADE_IN).min(1.),
            (false, true) => (self.shown - passed / FADE_OUT).max(0.),
            (false, false) => 0.,
        };
        self.falls || self.shown > 0.
    }

    fn sprites(&mut self, window: &mut Window) -> Rc<Sprites> {
        let dots = Sprites::dots(
            f32::from(window.viewport_size().height),
            window.scale_factor(),
        );
        if let Some(kept) = self.sprites.as_ref().filter(|kept| kept.dots == dots) {
            return kept.clone();
        }
        for old in self.sprites.iter().flat_map(|old| &old.images) {
            let _ = window.drop_image(old.clone());
        }
        self.sprites.insert(Rc::new(Sprites::new(dots))).clone()
    }
}

impl Render for Snow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.activation.is_none() {
            self.activation = Some(cx.observe_window_activation(window, |_, _, cx| cx.notify()));
        }
        let runs = runs(window);
        let [time, passed] = clock(runs && (self.falls || self.shown > 0.));
        let sky = div().absolute().top_0().left_0().size_full();
        if !self.fade(runs, passed) {
            return sky;
        }
        if runs {
            window.request_animation_frame();
        }
        let sprites = self.sprites(window);
        let falls = canvas(
            |_, _, _| {},
            move |area, _, window, _| fall(area, time, &sprites, window),
        );
        sky.opacity(soft(self.shown)).child(falls.size_full())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_holidays_end_after_the_fourth_of_january() {
        let day = |m, d| chrono::NaiveDate::from_ymd_opt(2026, m, d).unwrap();
        assert!(!season(day(11, 30)));
        assert!(season(day(12, 1)) && season(day(12, 31)));
        assert!(season(day(1, 1)) && season(day(1, 4)));
        assert!(!season(day(1, 5)) && !season(day(7, 4)));
    }

    #[test]
    fn snow_keeps_falling_inside_the_window() {
        for i in 0..MOST as u32 {
            let before = flake(i, 10., 2560., 1392.);
            let after = flake(i, 10.033, 2560., 1392.);
            assert!((0. ..2560.).contains(&after.x));
            let wide = KINDS[after.kind].dot * near(1392.) * 3.;
            assert!((-wide..=1392.).contains(&after.y));
            assert!(
                after.y > before.y || before.y > 1370.,
                "{i}: {} {}",
                before.y,
                after.y
            );
        }
    }

    #[test]
    fn every_shape_of_flake_falls() {
        let drawn = |shape: usize| {
            (0..MOST as u32)
                .filter(|i| flake(*i, 0., 2560., 1392.).shape == shape)
                .count()
        };
        assert!((0..SHAPES.len()).all(|shape| drawn(shape) > MOST as usize / 8));
    }

    #[test]
    fn a_flake_between_pixels_is_as_bright_and_only_moves() {
        for shape in SHAPES {
            let weigh = |by| {
                let flake = melted(shape, 3, by, 1.);
                let sum = |along: fn(u32, u32) -> f32| -> f32 {
                    flake
                        .enumerate_pixels()
                        .map(|(x, y, p)| along(x, y) * f32::from(p[3]) / 255.)
                        .sum()
                };
                let all = sum(|_, _| 1.);
                [all, sum(|x, _| x as f32) / all, sum(|_, y| y as f32) / all]
            };
            let [bright, x, y] = weigh([0., 0.]);
            let moved = weigh([0.25, 0.75]);
            let close = |a: f32, b: f32| (a - b).abs() < 0.03;
            assert!(
                close(moved[0], bright) && close(moved[1], x + 0.25) && close(moved[2], y + 0.75),
                "{moved:?}"
            );
        }
    }

    #[test]
    fn the_snow_comes_and_goes_little_by_little() {
        let mut snow = Snow {
            falls: true,
            ..Snow::default()
        };
        let mut before = 0.;
        for _ in 0..160 {
            assert!(snow.fade(true, 0.01) && soft(snow.shown) - before < 0.02);
            before = soft(snow.shown);
        }
        assert!(before > 0.99);
        snow.falls = false;
        assert!(snow.fade(true, 0.01) && snow.shown > 0.9);
        assert!((0..80).any(|_| !snow.fade(true, 0.01)));
        let mut hidden = Snow {
            shown: 1.,
            ..Snow::default()
        };
        assert!(!hidden.fade(false, 0.));
    }
}
