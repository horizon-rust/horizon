//! The Legacy UI style's look (hs-engine `legacy-ui`), drawn from plain rectangles (no console
//! artwork): a framed panel behind a container screen, and a large focus cursor round the slot or
//! control the pad is on.
use super::Game;
use horizon_client::hud::{HudBatch, rgba};

/// Palette: all original, flat colours.
const FRAME_DARK: u32 = rgba(18, 22, 34, 255);
const FRAME_MID: u32 = rgba(74, 92, 128, 255);
const FRAME_LIGHT: u32 = rgba(132, 156, 198, 255);
const FRAME_SHADE: u32 = rgba(40, 50, 76, 255);
const FOCUS_GOLD: u32 = rgba(255, 214, 72, 255);
const FOCUS_GOLD_DIM: u32 = rgba(200, 150, 30, 255);
const FOCUS_WASH: u32 = rgba(255, 236, 150, 70);

impl Game<'_> {
    /// A framed panel round the window `[x, y, w, h]` (GUI px), drawn before the screen's own
    /// background so that only its rim shows: a dark outline, a light bevel on the top and left,
    /// a shaded one on the bottom and right, and corner studs.
    pub(in crate::game) fn draw_legacy_frame(&self, batch: &mut HudBatch, [x, y, w, h]: [f32; 4]) {
        let atlas = &self.gui.atlas;
        let rim = 7.0;
        let (fx, fy, fw, fh) = (x - rim, y - rim, w + 2.0 * rim, h + 2.0 * rim);
        batch.fill(atlas, fx - 1.0, fy - 1.0, fw + 2.0, fh + 2.0, FRAME_DARK);
        batch.fill(atlas, fx, fy, fw, fh, FRAME_MID);
        // Bevels.
        batch.fill(atlas, fx, fy, fw, 2.0, FRAME_LIGHT);
        batch.fill(atlas, fx, fy, 2.0, fh, FRAME_LIGHT);
        batch.fill(atlas, fx, fy + fh - 2.0, fw, 2.0, FRAME_SHADE);
        batch.fill(atlas, fx + fw - 2.0, fy, 2.0, fh, FRAME_SHADE);
        // The inner lip, round the window.
        batch.fill(atlas, x - 2.0, y - 2.0, w + 4.0, h + 4.0, FRAME_DARK);
        // Corner studs.
        for (sx, sy) in [(fx + 2.0, fy + 2.0), (fx + fw - 5.0, fy + 2.0), (fx + 2.0, fy + fh - 5.0), (fx + fw - 5.0, fy + fh - 5.0)] {
            batch.fill(atlas, sx, sy, 3.0, 3.0, FRAME_LIGHT);
            batch.fill(atlas, sx + 1.0, sy + 1.0, 2.0, 2.0, FRAME_SHADE);
        }
    }

    /// The large focus cursor round `[x, y, w, h]`: a pulsing gold frame three GUI px thick, a
    /// dark outline outside it and a faint wash inside, and four corner brackets.
    pub(in crate::game) fn draw_legacy_focus(&self, batch: &mut HudBatch, [x, y, w, h]: [f32; 4]) {
        let atlas = &self.gui.atlas;
        // A slow pulse between the two golds, from the game's tick clock.
        let t = (self.ticks % 20) as f32 / 20.0;
        let pulse = 0.5 - 0.5 * (t * std::f32::consts::TAU).cos();
        let mix = |a: u32, b: u32| -> u32 {
            let ch = |s: u32| (((a >> s) & 255) as f32 * (1.0 - pulse) + ((b >> s) & 255) as f32 * pulse) as u32;
            ch(0) | (ch(8) << 8) | (ch(16) << 16) | (255 << 24)
        };
        let gold = mix(FOCUS_GOLD, FOCUS_GOLD_DIM);
        let (gx, gy, gw, gh) = (x - 3.0, y - 3.0, w + 6.0, h + 6.0);
        batch.fill(atlas, x, y, w, h, FOCUS_WASH);
        // Outline, then the gold ring.
        for (rx, ry, rw, rh, c) in [
            (gx - 1.0, gy - 1.0, gw + 2.0, 1.0, FRAME_DARK),
            (gx - 1.0, gy + gh, gw + 2.0, 1.0, FRAME_DARK),
            (gx - 1.0, gy, 1.0, gh, FRAME_DARK),
            (gx + gw, gy, 1.0, gh, FRAME_DARK),
            (gx, gy, gw, 2.0, gold),
            (gx, gy + gh - 2.0, gw, 2.0, gold),
            (gx, gy, 2.0, gh, gold),
            (gx + gw - 2.0, gy, 2.0, gh, gold),
        ] {
            batch.fill(atlas, rx, ry, rw, rh, c);
        }
        // Corner brackets, one px proud of the ring.
        for (cx, cy, dx, dy) in [(gx - 2.0, gy - 2.0, 1.0, 1.0), (gx + gw + 2.0, gy - 2.0, -1.0, 1.0), (gx - 2.0, gy + gh + 2.0, 1.0, -1.0), (gx + gw + 2.0, gy + gh + 2.0, -1.0, -1.0)] {
            let arm = 5.0;
            let (hx, vy) = (if dx > 0.0 { cx } else { cx - arm }, if dy > 0.0 { cy } else { cy - arm });
            batch.fill(atlas, hx, if dy > 0.0 { cy } else { cy - 1.0 }, arm, 1.0, FOCUS_GOLD);
            batch.fill(atlas, if dx > 0.0 { cx } else { cx - 1.0 }, vy, 1.0, arm, FOCUS_GOLD);
        }
    }

    /// The target the pad's pointer is on, for the focus cursor: a slot or control of the screen.
    pub(in crate::game) fn legacy_focus_rect(&self) -> Option<[f32; 4]> {
        let (px, py) = self.pad.menu.pos?;
        self.pad_targets()
            .into_iter()
            .map(|t| t.rect)
            .filter(|[x, y, w, h]| px >= *x && px < x + w && py >= *y && py < y + h)
            .min_by(|a, b| (a[2] * a[3]).total_cmp(&(b[2] * b[3])))
    }
}
