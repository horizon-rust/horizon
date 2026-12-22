//! A graphics API the player chose counts only once they have said its picture shows (#11686):
//! a window can stay black while the game believes it presents frames. The first window start on
//! an unconfirmed API notes it in [`FILE`] and asks; a next start that still finds the note goes
//! back to the last confirmed API. Automatic needs no confirmation. Offscreen, scripted, server
//! and split-screen guest starts neither ask nor revert, and neither do starts whose API an
//! environment variable or a watchdog hold picked.
use crate::graphics::GraphicsApi;
use std::path::Path;

/// Beside `horizon-graphics.txt`: `accepted:<api>`, and `trying:<api>` while one is unconfirmed.
pub const FILE: &str = "horizon-graphics-api.txt";

/// An unconfirmed API and the one to go back to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trial {
    pub tried: GraphicsApi,
    pub previous: GraphicsApi,
}

/// What a start does with the player's chosen API.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// Nothing to confirm.
    Settled,
    /// Run it and ask the player.
    Ask(Trial),
    /// It was asked about and never confirmed: run `previous` and say so.
    Reverted(Trial),
}

/// The start's outcome, for the title screen to show once the game has loaded.
static NOTICE: std::sync::Mutex<Option<Start>> = std::sync::Mutex::new(None);

pub fn announce(start: Start) {
    if let Ok(mut notice) = NOTICE.lock() {
        *notice = Some(start);
    }
}

pub fn take_notice() -> Option<Start> {
    NOTICE.lock().ok()?.take()
}

/// The confirmed API and the one on trial.
pub fn read(dir: &Path) -> (GraphicsApi, Option<GraphicsApi>) {
    let text = std::fs::read_to_string(dir.join(FILE)).unwrap_or_default();
    let field = |key: &str| {
        text.lines()
            .find_map(|line| GraphicsApi::from_name(line.strip_prefix(key)?))
    };
    (field("accepted:").unwrap_or_default(), field("trying:"))
}

fn write(dir: &Path, accepted: GraphicsApi, trying: Option<GraphicsApi>) -> std::io::Result<()> {
    let mut text = format!("accepted:{}\n", accepted.name());
    if let Some(api) = trying {
        text += &format!("trying:{}\n", api.name());
    }
    std::fs::write(dir.join(FILE), text)
}

/// Takes `chosen`, the API the settings in `dir` ask for, into this start.
pub fn start(dir: &Path, chosen: GraphicsApi) -> Start {
    let (accepted, trying) = read(dir);
    if chosen == GraphicsApi::Auto {
        if dir.join(FILE).exists() {
            settle(dir, chosen);
        }
        return Start::Settled;
    }
    let trial = Trial {
        tried: chosen,
        previous: accepted,
    };
    if chosen == accepted {
        if trying.is_some() {
            settle(dir, accepted);
        }
        Start::Settled
    } else if trying == Some(chosen) {
        settle(dir, accepted);
        Start::Reverted(trial)
    } else if write(dir, accepted, Some(chosen)).is_ok() {
        Start::Ask(trial)
    } else {
        // A folder that can't be written would be asked about at every start.
        Start::Settled
    }
}

/// `accepted` is the confirmed API and nothing is on trial: the player chose Keep, or went back.
pub fn settle(dir: &Path, accepted: GraphicsApi) {
    if let Err(e) = write(dir, accepted, None) {
        log::warn!("Horizon renderer: {FILE} can't be written ({e})");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unconfirmed_graphics_api_goes_back_at_the_next_start() {
        let dir = std::env::temp_dir().join(format!("horizon-api-trial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (auto, gl, vk) = (GraphicsApi::Auto, GraphicsApi::OpenGl, GraphicsApi::Vulkan);
        let trial = |tried, previous| Trial { tried, previous };
        assert_eq!(start(&dir, auto), Start::Settled);
        // Asked once; closed without an answer: the next start goes back.
        assert_eq!(start(&dir, gl), Start::Ask(trial(gl, auto)));
        assert_eq!(start(&dir, gl), Start::Reverted(trial(gl, auto)));
        // Chosen again, it is asked about again; kept, it stays.
        assert_eq!(start(&dir, gl), Start::Ask(trial(gl, auto)));
        settle(&dir, gl);
        assert_eq!(start(&dir, gl), Start::Settled);
        // The next one goes back to the confirmed one, not to Automatic.
        assert_eq!(start(&dir, vk), Start::Ask(trial(vk, gl)));
        assert_eq!(start(&dir, vk), Start::Reverted(trial(vk, gl)));
        // Automatic is never asked about, and becomes what to go back to.
        assert_eq!(start(&dir, auto), Start::Settled);
        assert_eq!(start(&dir, gl), Start::Ask(trial(gl, auto)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
