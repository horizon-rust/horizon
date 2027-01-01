//! Two pictures of a setting over each other, with a slider that moves the line between them:
//! before on the left, after on the right. The graphics benchmark's suggestions and the settings
//! screen's middle click both show their pictures here.

use std::sync::{
    Arc,
    mpsc::{self, Receiver, TryRecvError},
};

use winit::keyboard::KeyCode;

use crate::{
    hud::{Blend, HudAtlas, HudBatch, rgba},
    lang,
    text::Text,
    ui,
};

/// The closest a picture zooms in.
const MAX_ZOOM: f32 = 16.0;
/// How much one notch of the wheel zooms.
const ZOOM_STEP: f32 = 1.25;
/// How far a Left or Right press moves the line.
const STEP: f32 = 0.05;

/// A picture and its halvings, so any part of it can be drawn at the screen's size without
/// shimmering, however much finer than the screen it is.
pub struct Picture {
    /// Sizes and RGB pixels, the whole picture first.
    levels: Vec<([u32; 2], Vec<u8>)>,
}

impl Picture {
    pub fn new(size: [u32; 2], rgb: Vec<u8>) -> Self {
        let mut levels = vec![(size, rgb)];
        while let Some(([w, h], pixels)) = levels.last()
            && *w >= 2
            && *h >= 2
        {
            let (w, h) = (*w as usize, *h as usize);
            let mut half = Vec::with_capacity(w / 2 * (h / 2) * 3);
            for y in 0..h / 2 {
                for x in 0..w / 2 {
                    let at = (y * 2 * w + x * 2) * 3;
                    for i in 0..3 {
                        let sum = [at, at + 3, at + w * 3, at + w * 3 + 3]
                            .iter()
                            .map(|&p| u16::from(pixels[p + i]))
                            .sum::<u16>();
                        half.push(((sum + 2) / 4) as u8);
                    }
                }
            }
            levels.push(([w as u32 / 2, h as u32 / 2], half));
        }
        Self { levels }
    }

    pub fn size(&self) -> [u32; 2] {
        self.levels[0].0
    }

    /// The part from `origin`, in fractions of the picture, `1 / zoom` of it across and down,
    /// as `out` RGBA pixels.
    fn part(&self, origin: [f32; 2], zoom: f32, out: [u32; 2]) -> Vec<u8> {
        // The coarsest level that still has a pixel for each one drawn.
        let ([w, h], pixels) = self
            .levels
            .iter()
            .rev()
            .find(|(size, _)| size[0] as f32 / zoom >= out[0] as f32)
            .unwrap_or(&self.levels[0]);
        let (w, h) = (*w as usize, *h as usize);
        // Past the picture's own pixels they show as they are, not smeared into each other.
        let magnified = w as f32 / zoom < out[0] as f32;
        // Each drawn pixel's two source columns or rows and how far it is between them.
        let taps = |count: u32, side: usize, from: f32| -> Vec<(usize, usize, f32)> {
            (0..count)
                .map(|i| {
                    let at = (from + (i as f32 + 0.5) / count as f32 / zoom) * side as f32 - 0.5;
                    let at = at.clamp(0.0, (side - 1) as f32);
                    let at = if magnified { at.round() } else { at };
                    let low = at as usize;
                    (low, (low + 1).min(side - 1), at - low as f32)
                })
                .collect()
        };
        let columns = taps(out[0], w, origin[0]);
        let mut part = Vec::with_capacity(out[0] as usize * out[1] as usize * 4);
        for (top, bottom, down) in taps(out[1], h, origin[1]) {
            for &(left, right, across) in &columns {
                for i in 0..3 {
                    let at = |x: usize, y: usize| f32::from(pixels[(y * w + x) * 3 + i]);
                    let upper = at(left, top) + (at(right, top) - at(left, top)) * across;
                    let lower = at(left, bottom) + (at(right, bottom) - at(left, bottom)) * across;
                    part.push((upper + (lower - upper) * down + 0.5) as u8);
                }
                part.push(255);
            }
        }
        part
    }
}

/// What a press in the comparison asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Nothing,
    Done,
    /// The setting's button was pressed: its next value goes on the right.
    Step,
    /// The setting's slider was moved; [`Compare::release`] says when it is let go.
    Slide {
        position: f32,
    },
}

/// The setting's own control, which picks the value on the right.
#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    /// `text` is the whole caption, "Render Distance: 28 chunks".
    Slider { position: f32, text: String },
    /// A tick box or a cycling value, pressed for the next one.
    Button { text: String },
}

pub struct Compare {
    /// The dynamic textures holding the shown part of each picture, without and with the change.
    pub textures: [u32; 2],
    /// The textures' size in pixels.
    pub size: [u32; 2],
    pictures: [Arc<Picture>; 2],
    /// The zoom and origin the textures were last filled for, or are being.
    filled: Option<(f32, [f32; 2])>,
    /// The parts being resampled for a zoom.
    filling: Option<Receiver<[Vec<u8>; 2]>>,
    pub title: String,
    /// What each side is called: "Before" and "After", or each with the setting's value.
    pub names: [String; 2],
    /// The setting's control, where its value can be changed here.
    pub control: Option<Control>,
    pub split: f32,
    pub dragging: bool,
    /// The setting's slider is held.
    sliding: bool,
    zoom: f32,
    /// The shown part's top left corner, in fractions of the picture.
    origin: [f32; 2],
}

struct Layout {
    /// The picture: x, y, width, height.
    picture: [f32; 4],
    slider: (f32, f32, f32),
    done: (f32, f32, f32),
    /// The setting's control, left of Done.
    control: (f32, f32, f32),
}

impl Compare {
    /// `textures` must be `size` pixels; [`Self::refill`] says what goes in them.
    pub fn new(pictures: [Picture; 2], textures: [u32; 2], size: [u32; 2], title: String) -> Self {
        Self {
            textures,
            size,
            pictures: pictures.map(Arc::new),
            filled: None,
            filling: None,
            title,
            names: [lang::get("Before"), lang::get("After")],
            control: None,
            split: 0.5,
            dragging: false,
            sliding: false,
            zoom: 1.0,
            origin: [0.0; 2],
        }
    }

    /// Puts another picture on the right, keeping the zoom and the line where they are.
    pub fn set_after(&mut self, picture: Picture, name: String) {
        self.pictures[1] = Arc::new(picture);
        self.names[1] = name;
        self.filled = None;
        self.filling = None;
    }

    /// The textures' new pixels, when they are ready. The first fill of a picture is made at
    /// once; a zoom's is resampled on a thread, as it takes longer than a frame.
    pub fn refill(&mut self) -> Option<[Vec<u8>; 2]> {
        if let Some(filling) = &self.filling {
            match filling.try_recv() {
                Err(TryRecvError::Empty) => return None,
                done => {
                    self.filling = None;
                    if let Ok(parts) = done {
                        return Some(parts);
                    }
                }
            }
        }
        let now = (self.zoom, self.origin);
        let filled = self.filled.replace(now);
        if filled == Some(now) {
            return None;
        }
        let (pictures, size) = (self.pictures.clone(), self.size);
        let parts = move || pictures.map(|picture| picture.part(now.1, now.0, size));
        if filled.is_none() {
            return Some(parts());
        }
        let (done, filling) = mpsc::channel();
        std::thread::spawn(move || done.send(parts()));
        self.filling = Some(filling);
        None
    }

    fn layout(&self, (w, h): (f32, f32)) -> Layout {
        let [pw, ph] = self.size.map(|v| v.max(1) as f32);
        // The whole window, with the controls over it: pictures taken at the window's shape
        // show pixel for pixel.
        let scale = (w / pw).min(h / ph);
        let (iw, ih) = (pw * scale, ph * scale);
        let sw = (w - 20.0).min(200.0);
        Layout {
            picture: [(w - iw) / 2.0, (h - ih) / 2.0, iw, ih],
            slider: ((w - sw) / 2.0, h - 46.0, sw),
            done: (
                if self.control.is_some() {
                    w / 2.0 + 54.0
                } else {
                    (w - 100.0) / 2.0
                },
                h - 23.0,
                100.0,
            ),
            control: (w / 2.0 - 154.0, h - 23.0, 204.0),
        }
    }

    /// Zooms by `notches` of the wheel, keeping what is under `cursor` where it is.
    pub fn scroll(&mut self, cursor: (f32, f32), size: (f32, f32), notches: f32) {
        let [x, y, w, h] = self.layout(size).picture;
        let at = [(cursor.0 - x) / w, (cursor.1 - y) / h].map(|v| v.clamp(0.0, 1.0));
        self.zoom_at(at, notches);
    }

    fn zoom_at(&mut self, at: [f32; 2], notches: f32) {
        let zoom = (self.zoom * ZOOM_STEP.powf(notches)).clamp(1.0, MAX_ZOOM);
        for (origin, at) in self.origin.iter_mut().zip(at) {
            let under = *origin + at / self.zoom;
            *origin = (under - at / zoom).clamp(0.0, 1.0 - 1.0 / zoom);
        }
        self.zoom = zoom;
    }

    pub fn draw(&self, batch: &mut HudBatch, atlas: &HudAtlas, cursor: (f32, f32)) {
        let (w, h) = (batch.width, batch.height);
        let l = self.layout((w, h));
        batch.fill(atlas, 0.0, 0.0, w, h, rgba(0, 0, 0, 255));
        let [x, y, iw, ih] = l.picture;
        // Each picture's part: the columns from `from` to `to`, as fractions of its width.
        for (texture, from, to) in [
            (self.textures[0], 0.0, self.split),
            (self.textures[1], self.split, 1.0),
        ] {
            let (left, right) = (x + iw * from, x + iw * to);
            let corners = [[left, y], [right, y], [right, y + ih], [left, y + ih]];
            // The textures hold just the shown part.
            let uvs = [[from, 0.0], [to, 0.0], [to, 1.0], [from, 1.0]];
            let start = batch.vertices.len();
            for [a, b, c] in [[0, 1, 2], [0, 2, 3]] {
                batch.textured_triangle(
                    [corners[a], corners[b], corners[c]],
                    [uvs[a], uvs[b], uvs[c]],
                    [u32::MAX; 3],
                );
            }
            batch.blend_since(start, Blend::DynamicTexture(texture));
        }
        // Between the shaded strips, clear of the title and the controls.
        let line = x + iw * self.split - 0.5;
        batch.fill(atlas, line, 30.0, 1.0, h - 80.0, u32::MAX);
        // Shade behind the text and the controls, to read them over the picture.
        for (top, height) in [(0.0, 30.0), (h - 50.0, 50.0)] {
            batch.fill(atlas, 0.0, top, w, height, rgba(0, 0, 0, 128));
        }
        ui::centered_text(
            batch,
            atlas,
            &Text::literal(lang::tr("%s (scroll to zoom)", &[&self.title])),
            0.0,
            5.0,
            w,
            u32::MAX,
        );
        for (name, at) in self.names.iter().zip([0.0, w - 140.0]) {
            ui::centered_text(
                batch,
                atlas,
                &Text::literal(name.clone()),
                at,
                18.0,
                140.0,
                u32::MAX,
            );
        }
        let (sx, sy, sw) = l.slider;
        ui::slider(
            batch,
            atlas,
            sx,
            sy,
            sw,
            &Text::literal(lang::get("Before and after")),
            self.split,
            over(cursor, l.slider) || self.dragging,
            true,
            self.dragging,
        );
        let (dx, dy, dw) = l.done;
        crate::widgets::declare_action(crate::widgets::Action::Back, [dx, dy, dw, 20.0], true);
        ui::button(
            batch,
            atlas,
            dx,
            dy,
            dw,
            20.0,
            &Text::literal(lang::get_or("gui.done", "Done")),
            true,
            over(cursor, l.done),
        );
        let (x, y, cw) = l.control;
        let hover = over(cursor, l.control);
        match &self.control {
            Some(Control::Slider { position, text }) => ui::slider(
                batch,
                atlas,
                x,
                y,
                cw,
                &Text::literal(text.clone()),
                *position,
                hover || self.sliding,
                true,
                self.sliding,
            ),
            Some(Control::Button { text }) => ui::button(
                batch,
                atlas,
                x,
                y,
                cw,
                20.0,
                &Text::literal(text.clone()),
                true,
                hover,
            ),
            None => {}
        }
    }

    /// Lets go of the sliders. True: the setting's was held, so its value is picked.
    pub fn release(&mut self) -> bool {
        self.dragging = false;
        std::mem::take(&mut self.sliding)
    }

    /// A press, or a drag with `drag`, at `cursor`.
    pub fn click(&mut self, cursor: (f32, f32), size: (f32, f32), drag: bool) -> Click {
        let l = self.layout(size);
        let (x, _, sw) = l.slider;
        if !drag {
            if over(cursor, l.done) {
                return Click::Done;
            }
            self.sliding = false;
            if over(cursor, l.control) {
                match self.control {
                    Some(Control::Button { .. }) => return Click::Step,
                    Some(Control::Slider { .. }) => self.sliding = true,
                    None => {}
                }
            }
            self.dragging = over(cursor, l.slider);
        }
        if self.sliding {
            let (x, _, cw) = l.control;
            return Click::Slide {
                position: ui::slider_value(x, cw, cursor.0),
            };
        }
        let [px, py, iw, ih] = l.picture;
        // The line follows the slider, or the pointer dragged across the picture.
        if self.dragging {
            self.split = ui::slider_value(x, sw, cursor.0);
        } else if (px..=px + iw).contains(&cursor.0) && (py..=py + ih).contains(&cursor.1) {
            self.split = ((cursor.0 - px) / iw).clamp(0.0, 1.0);
        }
        Click::Nothing
    }

    /// True: the key closes the comparison.
    pub fn key(&mut self, key: KeyCode) -> bool {
        match key {
            KeyCode::ArrowLeft => self.split = (self.split - STEP).max(0.0),
            KeyCode::ArrowRight => self.split = (self.split + STEP).min(1.0),
            KeyCode::ArrowUp => self.zoom_at([0.5; 2], 1.0),
            KeyCode::ArrowDown => self.zoom_at([0.5; 2], -1.0),
            KeyCode::Escape | KeyCode::Enter => return true,
            _ => {}
        }
        false
    }
}

fn over(cursor: (f32, f32), (x, y, w): (f32, f32, f32)) -> bool {
    (x..x + w).contains(&cursor.0) && (y..y + 20.0).contains(&cursor.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compare() -> Compare {
        let picture = || Picture::new([16, 9], vec![0; 16 * 9 * 3]);
        Compare::new([picture(), picture()], [1, 2], [16, 9], String::new())
    }

    #[test]
    fn a_zoomed_part_shows_the_fine_pixels_and_the_whole_their_mean() {
        // Four by four: columns alternate black and white.
        let pixels = (0..16).flat_map(|i| [if i % 2 == 0 { 0 } else { 255 }; 3]);
        let picture = Picture::new([4, 4], pixels.collect());
        assert_eq!(
            picture.part([0.0; 2], 1.0, [2, 2]),
            [128, 128, 128, 255].repeat(4)
        );
        let part = picture.part([0.0; 2], 2.0, [2, 2]);
        assert_eq!((&part[..3], &part[4..7]), (&[0; 3][..], &[255; 3][..]));
    }

    #[test]
    fn zoomed_past_its_pixels_a_picture_shows_them_unmixed() {
        let pixels = [[0; 3], [255; 3], [0; 3], [255; 3]].concat();
        let picture = Picture::new([2, 2], pixels);
        let part = picture.part([0.0; 2], 2.0, [4, 4]);
        assert!(part.iter().all(|&v| v == 0 || v == 255));
    }

    #[test]
    fn a_zoom_is_resampled_off_the_calling_thread_and_arrives_later() {
        let mut compare = compare();
        assert!(compare.refill().is_some());
        compare.zoom_at([0.5; 2], 2.0);
        assert!(compare.refill().is_none());
        let parts = (0..1000).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            compare.refill()
        });
        assert_eq!(parts.map(|[before, _]| before.len()), Some(16 * 9 * 4));
        assert!(compare.refill().is_none());
    }

    #[test]
    fn dragging_across_the_picture_moves_the_line_and_done_closes() {
        let mut compare = compare();
        let size = (320.0, 246.0);
        // The picture is 320 by 180, from y 33.
        assert_eq!(compare.click((80.0, 100.0), size, false), Click::Nothing);
        assert!((compare.split - 0.25).abs() < 1e-6);
        assert_eq!(compare.click((240.0, 100.0), size, true), Click::Nothing);
        assert!((compare.split - 0.75).abs() < 1e-6);
        assert_eq!(compare.click((160.0, 233.0), size, false), Click::Done);
    }

    #[test]
    fn the_settings_control_presses_or_slides_only_where_it_is() {
        let mut compare = compare();
        let size = (320.0, 246.0);
        // Left of Done, from x 6 to 210.
        let at = (108.0, 233.0);
        assert_eq!(compare.click(at, size, false), Click::Nothing);
        compare.control = Some(Control::Button {
            text: String::new(),
        });
        assert_eq!(compare.click(at, size, false), Click::Step);
        compare.control = Some(Control::Slider {
            position: 0.0,
            text: String::new(),
        });
        assert_eq!(
            compare.click(at, size, false),
            Click::Slide { position: 0.5 }
        );
        // Held, it follows the pointer off the track, and letting go picks the value once.
        assert_eq!(
            compare.click((400.0, 100.0), size, true),
            Click::Slide { position: 1.0 }
        );
        assert!(compare.release());
        assert!(!compare.release());
    }

    #[test]
    fn the_wheel_zooms_about_the_pointer_and_back_out_to_the_whole_picture() {
        let mut compare = compare();
        let size = (320.0, 246.0);
        // A quarter across and halfway down: that spot of the picture stays under the pointer.
        compare.scroll((80.0, 123.0), size, 3.0);
        let under = [0, 1].map(|i| compare.origin[i] + [0.25, 0.5][i] / compare.zoom);
        assert!((under[0] - 0.25).abs() < 1e-6 && (under[1] - 0.5).abs() < 1e-6);
        compare.scroll((300.0, 20.0), size, -20.0);
        assert_eq!((compare.zoom, compare.origin), (1.0, [0.0; 2]));
    }
}
