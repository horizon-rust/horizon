//! `host.set_window_icon(png)` and `host.set_window_title(title)`: a mod puts its brand on the game
//! window, as `Window.setIcon` and `Window.setTitle` do.
use super::*;
use std::sync::{Mutex, PoisonError};

static MOD_TITLE: Mutex<Option<String>> = Mutex::new(None);

impl Game<'_> {
    pub(in crate::game) fn set_window_icon(&mut self, png: &[u8]) -> bool {
        let Some(window) = self.window.as_ref() else {
            return false;
        };
        let Some(icon) = horizon_client::window::decode_icon(png) else {
            return false;
        };
        #[cfg(target_os = "windows")]
        winit::platform::windows::WindowExtWindows::set_taskbar_icon(&**window, Some(icon.clone()));
        window.set_window_icon(Some(icon));
        true
    }

    pub(in crate::game) fn set_window_title(&mut self, title: Option<&str>) {
        let title = title.filter(|t| !t.is_empty()).map(str::to_owned);
        let mut current = MOD_TITLE.lock().unwrap_or_else(PoisonError::into_inner);
        // A mod may call every tick: leave the window, and splitscreen's names on it, alone.
        if *current == title {
            return;
        }
        *current = title;
        drop(current);
        // Splitscreen puts its names back on the next frame, as the name it builds on changed.
        if let Some(window) = self.window.as_ref() {
            window.set_title(&window_title());
        }
    }
}

/// The window's name before anything splitscreen adds: a mod's, else "Horizon". One for the
/// process, as vanilla's one window is: splitscreen's players share it.
pub(super) fn window_title() -> String {
    MOD_TITLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .unwrap_or_else(|| "Horizon".to_owned())
}
