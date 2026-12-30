//! A client mod's reads of the chat under a point, and writes of the open chat box.
use crate::text::{TextClick, TextHover};
use crate::*;

/// The open chat under a point, read with `ClientSession::client_chat_at`.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct ClientChatHit {
    /// The wrapped line under the point, styled as drawn.
    pub line: Text,
    /// The plain text of the whole message the line is part of, without its time or
    /// repeat count.
    pub message: String,
    /// What a click there does, if anything.
    pub click: Option<TextClick>,
    /// What hovering there shows, if anything.
    pub hover: Option<TextHover>,
}

impl ClientChatHit {
    /// A hit on `line` of `message`, with nothing to click or hover.
    pub fn new(line: Text, message: String) -> Self {
        Self {
            line,
            message,
            click: None,
            hover: None,
        }
    }
}

/// Why `ClientHost::set_chat_input` changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum ChatInputError {
    /// The chat screen is not open.
    NotOpen,
}

impl crate::NoBackend for ChatInputError {
    /// No game: no chat screen.
    fn no_backend() -> Self {
        Self::NotOpen
    }
}
