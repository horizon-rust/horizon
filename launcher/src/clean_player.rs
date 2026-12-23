use crate::clean_festive;
use crate::clean_idle::{Idle, Joint, TREAD};
use crate::clean_props::{Hands, Props};
use crate::clean_sound::Speaker;
use crate::clean_sparks::Out;
use crate::clean_sprite::{self, Canvas, Shape, FINE};
use crate::clean_tag;
use crate::glass_ui::{self as ui, PAPER};
use glam::{Mat4, Vec3};
use gpui::{
    canvas, div, img, prelude::*, px, rgba, size, Bounds, ClickEvent, Context, Div, Pixels, Point,
    RenderImage, SharedString, Subscription, Window,
};
use horizon_cosmetics::preview;
use horizon_cosmetics::{pose_matrix, Part, Texture};
use std::cell::Cell;
use std::f32::consts::PI;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const REST: f32 = 0.12;
const LINE_UP: f32 = 0.94;
const SPEED: f32 = 0.34;
const STRIDE: f32 = 13.3;
const TURNED: f32 = 1.05;
const WAVE: f32 = 2.2;
pub(super) const UNITS: f32 = 41.1;
const EDGE: f32 = 12.3;
const ROOM: f32 = 110.;
const BRISK: f32 = 30.;
const SLOW: f32 = 3.;
const PAN: f32 = 0.6;
const PER_UNIT: f32 = 0.22;
const TALL: f32 = 46.;
const JUMP: f32 = 2.4;
const AWAY: Duration = Duration::from_secs(60);
const FEET: f32 = 1.5;
const FEET_UP: f32 = 1.5 / TALL;
const GAIN: f32 = 1.28;
const HEAD_TOP: f32 = 34.3;
const SHOULDERS: f32 = 24.;
const LYING: f32 = 22.;
const MIDDLE: f32 = 1.;
const HAT_TOP: f32 = 39.7;
const PLATE_WIDE: f32 = 320.;
const PLATE_TALL: f32 = 26.;
const PLATE_GAP: f32 = 4.;
const TAG_PIXEL: f32 = 0.2;
const DRESSING: f32 = 0.5;
const RESTING: Duration = Duration::from_millis(50);

type Track = &'static [[f32; 3]];
const RIGHT_ARM: Track = &[
    [0., 0., 0.],
    [0.35, -12., 150.],
    [0.6, -14., 128.],
    [0.85, -12., 162.],
    [1.1, -14., 128.],
    [1.35, -12., 162.],
    [1.6, -14., 128.],
    [1.8, -12., 150.],
    [2.2, 0., 0.],
];
const LEFT_ARM: Track = &[[0., 0., 0.], [0.4, 0., -6.], [1.8, 0., -6.], [2.2, 0., 0.]];
const HEAD: Track = &[
    [0., 0., 0.],
    [0.4, -6., -9.],
    [0.7, 4., -11.],
    [1.1, -4., -9.],
    [1.8, -4., -8.],
    [2.2, 0., 0.],
];
const BODY: Track = &[[0., 0., 0.], [0.4, 0., -3.], [1.8, 0., -3.], [2.2, 0., 0.]];

fn at(track: Track, time: f32) -> [f32; 2] {
    let next = track
        .iter()
        .position(|k| k[0] >= time)
        .unwrap_or(track.len() - 1)
        .max(1);
    let ([t0, x0, z0], [t1, x1, z1]) = (track[next - 1], track[next]);
    let p = ((time - t0) / (t1 - t0)).clamp(0., 1.);
    let soft = p * p * (3. - 2. * p);
    [
        (x0 + (x1 - x0) * soft).to_radians(),
        (z0 + (z1 - z0) * soft).to_radians(),
    ]
}

pub(super) fn sole(height: f32) -> f32 {
    height / UNITS * FEET
}

fn ease(now: f32, goal: f32, speed: f32, dt: f32) -> f32 {
    now + (goal - now) * (1. - (-speed * dt).exp())
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(super) enum Act {
    #[default]
    Home,
    Preparing(Option<f32>),
    Playing,
}

#[derive(Clone)]
pub(super) struct Skin {
    pub texture: Arc<Texture>,
    pub slim: bool,
}

impl PartialEq for Skin {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.texture, &other.texture) && self.slim == other.slim
    }
}

#[derive(Clone)]
pub(super) struct Plate {
    pub name: SharedString,
    pub logo: Option<Arc<RenderImage>>,
    pub font: Option<Arc<image::RgbaImage>>,
}

impl PartialEq for Scene {
    fn eq(&self, other: &Self) -> bool {
        let props = |scene: &Self| scene.props.as_ref().map(Arc::as_ptr);
        self.skin == other.skin
            && self.act == other.act
            && self.still == other.still
            && self.festive == other.festive
            && self.plate == other.plate
            && self.unit == other.unit
            && (self.stories, self.effects) == (other.stories, other.effects)
            && self.sounds == other.sounds
            && props(self) == props(other)
    }
}

impl PartialEq for Plate {
    fn eq(&self, other: &Self) -> bool {
        let id = |plate: &Self| {
            let font = plate.font.as_ref().map(Arc::as_ptr);
            (plate.logo.as_ref().map(|logo| logo.id), font)
        };
        self.name == other.name && id(self) == id(other)
    }
}

struct Tag {
    of: (Plate, u32),
    image: Option<Arc<RenderImage>>,
    wide: f32,
    middle: f32,
}

impl Tag {
    fn new(plate: &Plate, pixel: u32) -> Self {
        let font = plate.font.as_ref();
        let made = font.and_then(|font| clean_tag::tag(font, &plate.name, pixel));
        let (wide, middle) = made
            .as_ref()
            .map_or((0., 0.), |tag| (tag.picture.width() as f32, tag.middle));
        Self {
            of: (plate.clone(), pixel),
            image: made.map(|t| Arc::new(RenderImage::new([image::Frame::new(t.picture)]))),
            wide,
            middle,
        }
    }
}

#[derive(Clone)]
pub(super) struct Scene {
    pub skin: Skin,
    pub act: Act,
    pub still: bool,
    pub festive: bool,
    pub plate: Option<Plate>,
    pub props: Option<Arc<Props>>,
    pub unit: f32,
    pub stories: bool,
    pub effects: bool,
    pub sounds: Option<PathBuf>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Body {
    x: f32,
    unit: f32,
    running: f32,
    facing: f32,
    stride: f32,
    waving: Option<f32>,
    greet: bool,
    look: [f32; 2],
    time: f32,
    idle: Idle,
    shoulder: f32,
    trod: bool,
}

impl Body {
    fn arriving(unit: f32) -> Self {
        Self {
            x: -unit * EDGE,
            unit,
            running: 1.,
            facing: TURNED,
            stride: 0.,
            waving: None,
            greet: true,
            look: [0.; 2],
            time: 0.,
            idle: Idle::new(),
            shoulder: 2.5,
            trod: false,
        }
    }

    fn shown(&self) -> f32 {
        let past = (-self.x).max(self.x - 1.).max(0.);
        (1. - past / (self.unit * EDGE)).clamp(0., 1.)
    }

    fn gone(&self) -> f32 {
        1. + self.unit * EDGE
    }

    fn goal(&self, act: Act) -> f32 {
        match act {
            Act::Home => REST,
            Act::Preparing(Some(p)) => (REST + (LINE_UP - REST) * p.clamp(0., 1.)).max(self.x),
            Act::Preparing(None) => LINE_UP,
            Act::Playing => self.gone(),
        }
    }

    fn step(&mut self, act: Act, pointer: Option<[f32; 2]>, dt: f32) -> bool {
        let home = act == Act::Home;
        let held = home && self.waving.is_some();
        let tale = self.idle.walk().filter(|_| home && !held);
        let mut away = self.goal(act) - self.x;
        let mut running = false;
        let mut pace = 0.;
        if let Some([at, speed]) = tale {
            self.x = REST + at * self.unit;
            (away, pace) = (speed, speed);
        } else if !held {
            self.x += away.signum() * away.abs().min(SPEED * dt);
            running = (self.goal(act) - self.x).abs() > 0.001 || matches!(act, Act::Preparing(_));
        }
        let legs = if running {
            1.
        } else {
            (pace.abs() / BRISK).min(1.)
        };
        self.running = ease(self.running, legs, 12., dt);
        if !running && self.greet && home {
            self.greet = false;
            self.waving = Some(0.);
        }
        self.waving = self
            .waving
            .map(|t| t + dt)
            .filter(|t| *t < WAVE && !running);
        let side = if away < 0. { -TURNED } else { TURNED };
        let facing = match (running || pace.abs() > SLOW, self.waving) {
            (true, _) => side,
            (false, Some(_)) => 0.12,
            (false, None) => 0.32,
        };
        if self.idle.value(Joint::Fall) == 0. && self.idle.value(Joint::Flip) == 0. {
            self.facing = ease(self.facing, facing, 9., dt);
        }
        let foot = (self.stride / PI).floor();
        self.stride += dt
            * if running {
                STRIDE
            } else {
                pace.abs() * PER_UNIT
            };
        let down = self.idle.value(Joint::Fall) == 0. && self.idle.value(Joint::Lift) == 0.;
        self.trod = tale.is_some() && down && (self.stride / PI).floor() != foot;
        self.time += dt;
        let look = match (running, pointer) {
            (true, _) => [if away < 0. { 0.25 } else { -0.25 }, 0.],
            (false, Some([x, y])) if !self.idle.busy() => {
                [(x - self.facing).clamp(-0.65, 0.3), y.clamp(-0.25, 0.16)]
            }
            (false, _) => [0., 0.],
        };
        self.look = [
            ease(self.look[0], look[0], 8., dt),
            ease(self.look[1], look[1], 8., dt),
        ];
        let free = home && !running && !self.greet && self.waving.is_none();
        let acting = self.idle.step(free, dt);
        running
            || acting
            || self.waving.is_some()
            || self.running > 0.01
            || (self.facing - facing).abs() > 0.01
            || (0..2).any(|i| (self.look[i] - look[i]).abs() > 0.01)
    }

    fn pose(&self, model: &mut Part) {
        let r = self.running;
        let swing = self.stride.cos();
        let key = |track| self.waving.map_or([0.; 2], |t| at(track, t));
        let (right, left, head, body) = (key(RIGHT_ARM), key(LEFT_ARM), key(HEAD), key(BODY));
        let breath = (self.time * 1.8).cos() * 0.04 + 0.05;
        let sway = (self.time * 1.35).sin() * 0.04 * (1. - r);
        let idle = |joint| self.idle.angle(joint);
        let low = self.idle.value(Joint::Crouch);
        for part in &mut model.children {
            let turn = match part.name.as_str() {
                "head" => {
                    part.pose[1] = self.dip();
                    part.pose[6..9].fill(1. + self.idle.value(Joint::HeadSize));
                    [
                        head[0] + self.look[1] - 0.08 * r + idle(Joint::HeadPitch),
                        idle(Joint::HeadYaw) - self.look[0],
                        head[1] + idle(Joint::HeadRoll),
                    ]
                }
                "body" => {
                    part.pose[1] = 3.2 * low;
                    [0.5 * low, 0., body[1]]
                }
                "right_arm" => {
                    part.pose[1] = self.shoulder + 3.2 * low;
                    let forward = right[0] - swing * r + sway + 0.4 * low;
                    let out = right[1] + breath + idle(Joint::RightOut);
                    [forward + idle(Joint::RightArm), idle(Joint::RightYaw), out]
                }
                "left_arm" => {
                    part.pose[1] = self.shoulder + 3.2 * low;
                    let forward = left[0] + swing * r - sway + 0.4 * low;
                    let out = left[1] - breath + idle(Joint::LeftOut);
                    [forward + idle(Joint::LeftArm), idle(Joint::LeftYaw), out]
                }
                "right_leg" => {
                    part.pose[2] = 4. * low;
                    [swing * 1.15 * r + idle(Joint::RightLeg), 0., 0.]
                }
                "left_leg" => {
                    part.pose[2] = 4. * low;
                    [idle(Joint::LeftLeg) - swing * 1.15 * r, 0., 0.]
                }
                _ => continue,
            };
            part.pose[3..6].copy_from_slice(&turn);
        }
    }

    fn lift(&self) -> f32 {
        JUMP * self.idle.value(Joint::Lift).max(0.).sqrt()
    }

    fn above(&self, top: f32) -> f32 {
        let grown = (top - SHOULDERS) * self.idle.value(Joint::HeadSize);
        let tall = (top + grown - self.dip()) * (1. - self.idle.value(Joint::Squash));
        let up = self.idle.angle(Joint::Fall).cos();
        tall * up + LYING * (1. - up) + self.lift()
    }

    fn aside(&self) -> f32 {
        let way = (self.facing - self.idle.angle(Joint::Turn)).sin();
        self.idle.value(Joint::Slide) + SHOULDERS * way * self.idle.angle(Joint::Fall).sin()
    }

    fn dip(&self) -> f32 {
        4.2 * self.idle.value(Joint::Crouch)
    }

    fn base(&self) -> Mat4 {
        let fall = self.idle.angle(Joint::Fall);
        let bob =
            (self.stride.sin().abs() * 0.9 * self.running + self.lift() + 3. * fall.sin().abs())
                / 16.;
        let flat = self.idle.value(Joint::Squash);
        let wide = 1. + 0.35 * flat.max(0.);
        Mat4::from_translation(Vec3::new(
            self.idle.value(Joint::Slide) / 16.,
            FEET - bob,
            0.,
        )) * Mat4::from_scale(Vec3::new(wide, 1. - flat, wide))
            * Mat4::from_rotation_z(self.idle.angle(Joint::Lean))
            * Mat4::from_rotation_y(self.idle.angle(Joint::Turn) - self.facing)
            * Mat4::from_rotation_x(0.1 * self.running + fall)
            * Mat4::from_translation(Vec3::Y * -MIDDLE)
            * Mat4::from_rotation_x(self.idle.angle(Joint::Flip))
            * Mat4::from_translation(Vec3::Y * MIDDLE)
            * Mat4::from_translation(Vec3::new(0., -FEET, 0.))
    }
}

struct Picture {
    image: Arc<RenderImage>,
    left: f32,
    size: [f32; 2],
}

fn draw(
    canvas: &mut Canvas,
    body: &Body,
    model: &mut Part,
    skin: &Texture,
    hat: Option<&mut (Part, Texture)>,
    props: Option<(&Props, bool)>,
    height: usize,
) -> Picture {
    body.pose(model);
    let unit = height as f32 / UNITS;
    let h = (unit * TALL).round() as usize;
    let fh = (h * FINE) as f32;
    let scale = fh / TALL * 16.;
    let view = |x: f32| {
        Mat4::from_translation(Vec3::new(x, fh * (1. - FEET_UP), 0.))
            * Mat4::from_scale(Vec3::splat(scale))
            * Mat4::from_rotation_x(0.05)
            * Mat4::from_translation(Vec3::new(0., -FEET, 0.))
    };
    let base = body.base();
    let mut drawn = Out {
        solid: vec![Shape {
            root: model,
            base,
            texture: skin,
        }],
        air: Vec::new(),
    };
    let bone = |name: &str| model.children.iter().find(|p| p.name == name);
    if let (Some((props, effects)), Some(arm)) = (props, bone("right_arm")) {
        let hands = Hands {
            body: base,
            right: base * pose_matrix(model.pose) * pose_matrix(arm.pose),
            festive: hat.is_some(),
            effects,
            walked: (body.x - REST) / body.unit,
        };
        props.shapes(&body.idle, &hands, &mut drawn);
    }
    if let (Some((hat, texture)), Some(head)) = (hat, bone("head")) {
        hat.pose = head.pose;
        drawn.solid.push(Shape {
            root: hat,
            base,
            texture,
        });
    }
    let every = drawn.solid.iter().chain(&drawn.air);
    let [least, most] = clean_sprite::reach(every, view(0.)).map(|x| x / FINE as f32);
    let left = least.floor() as i32 - 2;
    let w = (most.ceil() as i32 + 2 - left) as usize;
    let view = view(-(left * FINE as i32) as f32);
    canvas.begin((w, h));
    canvas.add(&drawn.solid, view, GAIN);
    outline(&mut canvas.out, w, h);
    canvas.add(&drawn.air, view, GAIN);
    let out = canvas.finish();
    let mut buf = image::RgbaImage::new(w as u32, h as u32);
    for (p, [r, g, b, a]) in buf.pixels_mut().zip(out.iter().copied()) {
        *p = image::Rgba([b as u8, g as u8, r as u8, (a * 255.).round() as u8]);
    }
    let image = Arc::new(RenderImage::new([image::Frame::new(buf)]));
    Picture {
        image,
        left: left as f32,
        size: [w as f32, h as f32],
    }
}

fn outline(out: &mut [[f32; 4]], w: usize, h: usize) {
    let cover: Vec<f32> = out.iter().map(|p| p[3]).collect();
    for y in 0..h {
        for x in 0..w {
            let i = y * w + x;
            if cover[i] >= 1. {
                continue;
            }
            let mut near = 0f32;
            for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1)] {
                let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                    near = near.max(cover[ny as usize * w + nx as usize]);
                }
            }
            under(&mut out[i], [255.; 3], near * 0.45);
        }
    }
}

fn under(p: &mut [f32; 4], c: [f32; 3], a: f32) {
    let left = (1. - p[3]) * a;
    for k in 0..3 {
        p[k] += c[k] * left;
    }
    p[3] += left;
}

pub(super) struct Player {
    scene: Option<(Scene, Arc<Texture>, Part)>,
    body: Body,
    last: Option<Instant>,
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    pointer: Option<Point<Pixels>>,
    image: Option<Picture>,
    gone: Vec<Arc<RenderImage>>,
    waking: bool,
    activation: Option<Subscription>,
    away: Option<Instant>,
    hat: Option<(Part, Texture)>,
    worn: f32,
    drawn: Option<(Instant, usize, bool)>,
    canvas: Canvas,
    tag: Option<Tag>,
    speaker: Option<Speaker>,
    loud: bool,
}

impl Player {
    pub(super) fn new() -> Self {
        Self {
            scene: None,
            body: Body::arriving(0.01),
            last: None,
            area: Rc::default(),
            pointer: None,
            image: None,
            gone: Vec::new(),
            waking: false,
            activation: None,
            away: None,
            hat: None,
            worn: 0.,
            drawn: None,
            canvas: Canvas::default(),
            tag: None,
            speaker: None,
            loud: false,
        }
    }

    pub(super) fn set(&mut self, scene: Scene, cx: &mut Context<Self>) {
        let was = self.scene.as_ref().map(|(s, _, _)| s.clone());
        if was.as_ref() == Some(&scene) {
            return;
        }
        if scene.act == Act::Home && was.as_ref().is_some_and(|s| s.act != Act::Home) {
            if self.body.x > 0.9 {
                self.body.x = -scene.unit * EDGE;
            }
            self.body.greet = true;
        }
        let (texture, model) = match self.scene.take() {
            Some((s, texture, model)) if s.skin == scene.skin => (texture, model),
            _ => (
                lifted(&scene.skin.texture),
                preview::player_model(scene.skin.slim),
            ),
        };
        self.body.shoulder = if scene.skin.slim { 2.5 } else { 2. };
        self.body.idle.arm(
            scene.props.is_some(),
            scene.stories && scene.unit * ROOM < 1.,
        );
        let sounds = was.as_ref().and_then(|s| s.sounds.as_ref());
        if sounds != scene.sounds.as_ref() {
            self.speaker = scene.sounds.clone().and_then(Speaker::new);
        }
        if was.is_none() {
            self.body.x = -scene.unit * EDGE;
        }
        self.body.unit = scene.unit;
        if scene.festive {
            self.hat.get_or_insert_with(clean_festive::hat);
            if was.is_none() {
                self.worn = 1.;
            }
        }
        self.scene = Some((scene, texture, model));
        self.drawn = None;
        cx.notify();
    }

    pub(super) fn look_at(&mut self, at: Point<Pixels>) {
        self.pointer = Some(at);
    }

    fn wave(&mut self, cx: &mut Context<Self>) {
        let home = self
            .scene
            .as_ref()
            .is_some_and(|(s, _, _)| s.act == Act::Home && !s.still);
        if home {
            self.body.waving = Some(0.);
            self.body.greet = false;
            self.drawn = None;
            cx.notify();
        }
    }

    fn hush(&mut self) {
        if let Some(speaker) = self.speaker.as_ref().filter(|_| self.loud) {
            speaker.hush();
        }
        self.loud = false;
    }

    fn sound(&mut self, front: bool, dt: f32) {
        let (body, idle) = (&self.body, &self.body.idle);
        if !front || idle.share() < 1. {
            return self.hush();
        }
        let Some(speaker) = self.speaker.as_ref().filter(|_| idle.audible()) else {
            return;
        };
        if !std::mem::replace(&mut self.loud, true) {
            speaker.ready();
        }
        for cue in idle.heard(dt).chain(body.trod.then_some(TREAD)) {
            let x = if cue.theirs {
                REST + idle.track(Joint::MobX) * body.unit
            } else {
                body.x
            };
            speaker.play(cue.event, cue.gain, PAN * (2. * x - 1.).clamp(-1., 1.));
        }
    }

    fn wake(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.waking, true) {
            return;
        }
        let timer = cx.background_executor().timer(RESTING);
        cx.spawn(async move |this, cx| {
            timer.await;
            let _ = this.update(cx, |this, cx| {
                this.waking = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn pointer_from(&self, area: Bounds<Pixels>) -> Option<[f32; 2]> {
        let p = self.pointer?;
        let x = f32::from(area.origin.x) + self.body.x * f32::from(area.size.width);
        let y = f32::from(area.origin.y) + 0.28 * f32::from(area.size.height);
        Some([(f32::from(p.x) - x) / 420., (f32::from(p.y) - y) / 420.])
    }

    fn advance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(area) = self.area.get().filter(|a| a.size.height > px(1.)) else {
            window.request_animation_frame();
            return;
        };
        let height = (f32::from(area.size.height) * window.scale_factor()).round() as usize;
        let fresh = |(at, tall, moving): (Instant, usize, bool)| {
            !moving && tall == height && at.elapsed() < RESTING
        };
        if self.waking && self.drawn.is_some_and(fresh) {
            return;
        }
        let pointer = self.pointer_from(area);
        let Some((scene, texture, model)) = self.scene.as_mut() else {
            return;
        };
        let now = Instant::now();
        let dt = self
            .last
            .replace(now)
            .map_or(0.016, |t| (now - t).as_secs_f32().min(0.1));
        let moving = if scene.still {
            self.body = Body {
                x: if scene.act == Act::Playing {
                    self.body.gone()
                } else {
                    REST
                },
                running: 0.,
                facing: 0.32,
                greet: false,
                ..Body::arriving(scene.unit)
            };
            false
        } else {
            self.body.step(scene.act, pointer, dt)
        };
        let worn = if scene.festive { 1. } else { 0. };
        let most = if scene.still { 1. } else { dt / DRESSING };
        let moving = moving || self.worn != worn;
        self.worn += (worn - self.worn).clamp(-most, most);
        if self.worn == 0. {
            self.hat = None;
        }
        if let Some((hat, _)) = &mut self.hat {
            clean_festive::wear(hat, self.worn);
        }
        let shown = self.body.x < self.body.gone() - 0.001;
        if let Some(old) = self.image.take() {
            self.gone.push(old.image);
        }
        if shown {
            self.image = Some(draw(
                &mut self.canvas,
                &self.body,
                model,
                texture,
                self.hat.as_mut(),
                scene.props.as_deref().map(|props| (props, scene.effects)),
                height,
            ));
        }
        self.drawn = Some((now, height, moving));
        let front = window.is_window_active() || crate::sky::motion() == crate::sky::Motion::Always;
        let still = scene.still;
        self.sound(window.is_window_active(), dt);
        if still || !shown || !(front || moving) {
            self.last = None;
            return;
        }
        if moving {
            window.request_animation_frame();
        } else {
            self.wake(cx);
        }
    }
}

fn lifted(skin: &Texture) -> Arc<Texture> {
    let mut out = skin.clone();
    for p in out.rgba.as_chunks_mut::<4>().0 {
        for c in &mut p[..3] {
            *c = (f32::from(*c) * 0.94 + 15.3).min(255.) as u8;
        }
    }
    Arc::new(out)
}

fn own_plate(plate: &Plate) -> Div {
    let line = ui::words(15., PAPER)
        .flex()
        .items_center()
        .gap(px(7.))
        .h(px(PLATE_TALL))
        .px(px(8.))
        .bg(rgba(0x0000_003f))
        .children(
            plate
                .logo
                .clone()
                .map(|logo| img(logo).size(px(18.)).flex_none()),
        )
        .child(plate.name.clone());
    div()
        .absolute()
        .w(px(PLATE_WIDE))
        .flex()
        .justify_center()
        .child(line)
}

impl Render for Player {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for old in self.gone.drain(..) {
            let _ = window.drop_image(old);
        }
        if self.activation.is_none() {
            let seen = cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.away = Some(Instant::now());
                    this.hush();
                } else if this.away.take().is_some_and(|since| since.elapsed() > AWAY) {
                    this.wave(cx);
                }
                cx.notify();
            });
            self.activation = Some(seen);
        }
        self.advance(window, cx);
        let area = self.area.clone();
        let strip = div().relative().size_full().child(
            canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        );
        let scale = window.scale_factor();
        let picture = self.image.as_ref().map(|p| {
            (
                p.image.clone(),
                p.left / scale,
                p.size.map(|s| px(s / scale)),
            )
        });
        let (Some((image, left, [wide, tall])), Some(area)) = (picture, self.area.get()) else {
            return strip;
        };
        let (w, h) = (f32::from(area.size.width), f32::from(area.size.height));
        let unit = h / UNITS;
        let centre = self.body.x * w;
        let plate = self.scene.as_ref().and_then(|(scene, _, _)| {
            let top = HEAD_TOP + (HAT_TOP - HEAD_TOP) * clean_festive::soft(self.worn);
            let plate = scene.plate.as_ref()?;
            let above = h - unit * self.body.above(top) - PLATE_GAP;
            let pixel = (unit * scale * TAG_PIXEL).round().max(2.) as u32;
            let of = (plate.clone(), pixel);
            if self.tag.as_ref().is_none_or(|tag| tag.of != of) {
                let old = self.tag.replace(Tag::new(plate, pixel));
                self.gone.extend(old.and_then(|tag| tag.image));
            }
            let tag = self.tag.as_ref()?;
            let Some(image) = tag.image.clone() else {
                let shown = own_plate(plate).top(px(above - PLATE_TALL));
                return Some(shown.left(px(centre - PLATE_WIDE / 2.)));
            };
            let tall = (clean_tag::TALL * pixel) as f32 / scale;
            let taken = size(px(tag.wide / scale), px(tall));
            let shown = div()
                .absolute()
                .top(px(above - tall))
                .left(px(centre + unit * self.body.aside() - tag.middle / scale))
                .w(taken.width)
                .h(taken.height);
            Some(shown.child(img(image).size_full()))
        });
        strip.opacity(self.body.shown()).children(plate).child(
            div()
                .id("player")
                .absolute()
                .bottom_0()
                .left(px(centre + left))
                .w(wide)
                .h(tall)
                .cursor_pointer()
                .child(img(image).size_full())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.wave(cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(body: &mut Body, act: Act, seconds: f32) {
        for _ in 0..(seconds * 60.) as usize {
            body.step(act, None, 1. / 60.);
        }
    }

    #[test]
    fn runs_in_waves_once_then_rests() {
        let mut body = Body::arriving(0.01);
        run(&mut body, Act::Home, 0.5);
        assert!(body.x < REST && body.waving.is_none());
        run(&mut body, Act::Home, 0.6);
        assert!((body.x - REST).abs() < 0.001 && body.waving.is_some());
        run(&mut body, Act::Home, 3.);
        assert!(body.waving.is_none() && !body.greet && body.running < 0.01);
    }

    #[test]
    fn preparing_follows_the_progress_and_never_runs_back() {
        let mut body = Body::arriving(0.01);
        run(&mut body, Act::Preparing(Some(0.5)), 5.);
        let half = body.x;
        assert!((half - 0.53).abs() < 0.01, "{half}");
        run(&mut body, Act::Preparing(Some(0.1)), 2.);
        assert_eq!(body.x, half);
        run(&mut body, Act::Preparing(None), 5.);
        assert!((body.x - LINE_UP).abs() < 0.001 && body.running > 0.99);
        run(&mut body, Act::Playing, 2.);
        assert!((body.x - body.gone()).abs() < 0.001);
    }

    #[test]
    fn stands_upright_inside_its_picture() {
        let skin = Texture {
            width: 64,
            height: 64,
            rgba: vec![200; 64 * 64 * 4],
        };
        let mut body = Body::arriving(0.01);
        run(&mut body, Act::Home, 6.);
        let mut model = preview::player_model(true);
        let mut canvas = Canvas::default();
        let image = draw(&mut canvas, &body, &mut model, &skin, None, None, 200).image;
        let size = image.size(0);
        let (w, h) = (size.width.0 as usize, size.height.0 as usize);
        let bytes = image.as_bytes(0).unwrap();
        let row = |y: usize| (0..w).filter(|x| bytes[(y * w + x) * 4 + 3] > 128).count();
        let (top, bottom) = (
            (0..h).find(|y| row(*y) > 0).unwrap(),
            (0..h).rev().find(|y| row(*y) > 0).unwrap(),
        );
        assert!(top > h / 20 && bottom < h, "{top} {bottom} of {h}");
        assert!(bottom - top > h * 7 / 10, "{top} {bottom} of {h}");
        let mut hat = crate::clean_festive::hat();
        let image = draw(
            &mut canvas,
            &body,
            &mut model,
            &skin,
            Some(&mut hat),
            None,
            200,
        )
        .image;
        let w = image.size(0).width.0 as usize;
        let bytes = image.as_bytes(0).unwrap();
        let row = |y: usize| (0..w).filter(|x| bytes[(y * w + x) * 4 + 3] > 128).count();
        let worn = (0..h).find(|y| row(*y) > 0).unwrap();
        assert!(worn > 0 && worn < top, "{worn} above {top}");
    }

    #[test]
    fn no_idle_action_leaves_its_picture() {
        const ANVIL: usize = 20;
        let skin = Texture {
            width: 64,
            height: 64,
            rgba: vec![200; 64 * 64 * 4],
        };
        let mut hat = crate::clean_festive::hat();
        let mut canvas = Canvas::default();
        let props = crate::clean_props::tests::props();
        for (action, slim) in (0..crate::clean_idle::COUNT).flat_map(|n| [(n, true), (n, false)]) {
            let mut model = preview::player_model(slim);
            for part in 0..=20 {
                let mut body = Body::arriving(0.01);
                (body.running, body.facing) = (0., 0.32);
                body.idle = Idle::showing(action, part as f32 / 20.);
                let hat = Some(&mut hat);
                let image = draw(
                    &mut canvas,
                    &body,
                    &mut model,
                    &skin,
                    hat,
                    Some((&props, true)),
                    120,
                )
                .image;
                let size = image.size(0);
                let (w, h) = (size.width.0 as usize, size.height.0 as usize);
                let bytes = image.as_bytes(0).unwrap();
                let drawn = |x: usize, y: usize| bytes[(y * w + x) * 4 + 3] > 0;
                let side = (0..h).any(|y| drawn(0, y) || drawn(w - 1, y));
                let top = action != ANVIL && (0..w).any(|x| drawn(x, 0));
                assert!(
                    !side && !top,
                    "action {action} at {part}/20: side {side}, top {top}"
                );
            }
        }
    }

    #[test]
    fn a_story_is_told_along_the_line_and_ends_at_home() {
        for tale in crate::clean_idle::TALES {
            let mut body = Body {
                x: REST,
                running: 0.,
                greet: false,
                ..Body::arriving(0.004)
            };
            body.idle = Idle::showing(tale, 0.);
            let mut before = body.x;
            for _ in 0..60 * 20 {
                body.step(Act::Home, None, 1. / 60.);
                assert!(
                    (body.x - before).abs() < 0.02,
                    "{tale} jumps from {before} to {}",
                    body.x
                );
                before = body.x;
                if body.idle.time() == 0. && (body.x - REST).abs() < 0.001 {
                    break;
                }
            }
            assert!(
                body.idle.time() == 0. && (body.x - REST).abs() < 0.001,
                "{tale} never ends"
            );
        }
    }

    #[test]
    fn a_click_or_play_in_a_story_starts_from_where_they_stand() {
        let boom = crate::clean_idle::TALES.start + 3;
        let mut body = Body {
            x: REST,
            running: 0.,
            greet: false,
            ..Body::arriving(0.004)
        };
        body.idle = Idle::showing(boom, 0.);
        run(&mut body, Act::Home, 4.5);
        let there = body.x;
        assert!(there > REST + 0.25);
        let mut playing = body;
        run(&mut playing, Act::Preparing(None), 0.1);
        assert!(playing.x > there);
        body.waving = Some(0.);
        run(&mut body, Act::Home, 1.);
        assert!(body.x == there && body.waving.is_some() && body.idle.time() == 0.);
        run(&mut body, Act::Home, 3.);
        assert!((body.x - REST).abs() < 0.001 && body.waving.is_none());
    }
}
