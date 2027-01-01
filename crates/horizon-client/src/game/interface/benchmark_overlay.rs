//! The panel over a graphics benchmark worker's window: what it is doing, and how to stop it.
//! A scripted run drops the person's input, so the panel reads it before that.

use super::Game;
use horizon_client::{
    benchmark,
    hud::{HudBatch, rgba},
    lang,
    text::Text,
    ui,
};
use std::sync::Mutex;
use winit::{
    event::{ElementState, MouseButton, WindowEvent},
    keyboard::{KeyCode, PhysicalKey},
};

const BUTTON_WIDTH: f32 = 100.0;
const BUTTON_TOP: f32 = 34.0;

/// Where the person's pointer is, in window pixels.
static POINTER: Mutex<(f64, f64)> = Mutex::new((-1.0, -1.0));

fn over_button((x, y): (f32, f32), width: f32) -> bool {
    let left = (width - BUTTON_WIDTH) / 2.0;
    (left..left + BUTTON_WIDTH).contains(&x) && (BUTTON_TOP..BUTTON_TOP + 20.0).contains(&y)
}

impl Game<'_> {
    /// The pointer in the GUI's coordinates, `size` GUI pixels wide and high.
    fn benchmark_pointer(&self, size: (f32, f32)) -> (f32, f32) {
        let (x, y) = *POINTER.lock().unwrap();
        let window = self
            .renderer
            .as_ref()
            .map_or([1280, 720], |r| [r.config.width, r.config.height]);
        (
            x as f32 * size.0 / window[0].max(1) as f32,
            y as f32 * size.1 / window[1].max(1) as f32,
        )
    }

    /// The person's Stop click or Escape ends the worker. True: the event was the panel's.
    pub(in crate::game) fn benchmark_overlay_input(&mut self, event: &WindowEvent) -> bool {
        if self.preview_capturing() {
            let escape = matches!(event, WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape));
            if escape {
                self.abandon_preview(None);
            }
            return escape;
        }
        if benchmark::step().is_none() {
            return false;
        }
        let stop = match event {
            WindowEvent::CursorMoved { position, .. } => {
                *POINTER.lock().unwrap() = (position.x, position.y);
                return true;
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let size = self.gui_size();
                over_button(self.benchmark_pointer(size), size.0)
            }
            WindowEvent::KeyboardInput { event, .. } => {
                event.state == ElementState::Pressed
                    && event.physical_key == PhysicalKey::Code(KeyCode::Escape)
            }
            _ => false,
        };
        if stop {
            self.stop_benchmark();
        }
        stop
    }

    pub(in crate::game) fn stop_benchmark(&self) {
        if super::graphics_tuning::worker() {
            // The trial folder and everything in it is thrown away by the supervisor.
            std::process::exit(benchmark::STOPPED_EXIT);
        }
        benchmark::cancel();
    }

    /// Over the world while a setting's pictures are taken, and left out of them.
    pub(super) fn draw_preview_note(&mut self, batch: &mut HudBatch) {
        if self
            .renderer
            .as_ref()
            .is_some_and(|r| r.screenshot.is_some())
        {
            return;
        }
        let w = batch.width;
        ui::centered_text(
            batch,
            &self.gui.atlas,
            &Text::literal(lang::get("Taking pictures… (Esc to stop)")),
            0.0,
            8.0,
            w,
            u32::MAX,
        );
    }

    /// Drawn after everything, F1's hidden HUD included, and left out of the pictures.
    pub(super) fn draw_benchmark_overlay(&mut self, batch: &mut HudBatch) {
        let Some(step) = benchmark::step() else {
            return;
        };
        if self
            .renderer
            .as_ref()
            .is_some_and(|r| r.screenshot.is_some())
        {
            return;
        }
        let (w, h) = (batch.width, batch.height);
        let atlas = &self.gui.atlas;
        let panel = w.min(280.0);
        batch.fill(
            atlas,
            (w - panel) / 2.0,
            4.0,
            panel,
            54.0,
            rgba(0, 0, 0, 200),
        );
        for (line, y) in [(lang::get("Graphics benchmark running"), 8.0), (step, 20.0)] {
            ui::centered_text(batch, atlas, &Text::literal(line), 0.0, y, w, u32::MAX);
        }
        let hover = over_button(self.benchmark_pointer((w, h)), w);
        ui::button(
            batch,
            atlas,
            (w - BUTTON_WIDTH) / 2.0,
            BUTTON_TOP,
            BUTTON_WIDTH,
            20.0,
            &Text::literal(lang::get("Stop (Esc)")),
            true,
            hover,
        );
    }
}
