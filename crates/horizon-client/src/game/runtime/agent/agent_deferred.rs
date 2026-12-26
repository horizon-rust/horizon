//! Control commands that go the way a player's keys and chat box do, so their packets leave in a
//! player's order. Their replies wait for the client tick that takes them.
use super::{Game, Screen, TaskKind};
use crate::game::chat::{ChatDraft, ChatExit};
use horizon_client::Result;
use serde_json::{Value, json};
use std::{
    sync::mpsc::Sender,
    time::{Duration, Instant},
};
use winit::keyboard::KeyCode;

/// A client that takes this long to tick is stalled.
const TICK_WAIT: Duration = Duration::from_secs(5);

/// A `drop` whose key press waits for the tick's `handleKeybinds`.
pub(super) struct PendingDrop {
    before: Option<Value>,
    reply: Sender<String>,
    deadline: Instant,
}

/// A line to send from the chat box, oldest first.
pub(super) struct PendingChat {
    text: String,
    value: Value,
    reply: Sender<String>,
    /// A client mod has already turned the command down.
    mods_passed: bool,
    deadline: Instant,
    /// The tick count when its turn came.
    since: Option<u64>,
    /// Set while the chat screen this message opened is up: the draft put aside for it.
    opened: Option<Option<ChatDraft>>,
}

fn answer(reply: &Sender<String>, value: &Value) {
    let _ = reply.send(value.to_string());
}

impl Game<'_> {
    /// `drop [all]`: the Q key, with Control for the whole stack.
    pub(super) fn agent_drop(
        &mut self,
        all: bool,
        reply: &Sender<String>,
    ) -> Result<Option<Value>> {
        if self.agent.drop.is_some() {
            return Err("a drop is already waiting for its tick".into());
        }
        let before = self.held().map(|s| self.stack_value(s));
        self.agent.drop_stack = all;
        let pressed = self.key_pressed(KeyCode::KeyQ, KeyCode::KeyQ);
        self.agent.drop_stack = false;
        pressed?;
        if !self.drop_queued() {
            return Ok(Some(self.drop_reply(before)));
        }
        self.agent.drop = Some(PendingDrop {
            before,
            reply: reply.clone(),
            deadline: Instant::now() + TICK_WAIT,
        });
        Ok(None)
    }

    fn drop_queued(&self) -> bool {
        self.remote.as_ref().is_some_and(|r| {
            r.pending_keys
                .entries()
                .iter()
                .any(|(key, _)| *key == KeyCode::KeyQ)
        })
    }

    fn drop_reply(&self, before: Option<Value>) -> Value {
        json!({ "ok": true, "dropped_from": before, "held": self.held().map(|s| self.stack_value(s)) })
    }

    pub(super) fn advance_drop(&mut self) {
        let Some(drop) = self.agent.drop.take() else {
            return;
        };
        let value = if self.remote.is_none() {
            json!({ "error": "disconnected before the drop" })
        } else if !self.drop_queued() {
            self.drop_reply(drop.before)
        } else if Instant::now() >= drop.deadline {
            json!({ "error": format!("no client tick has taken the drop key yet (screen: {})", self.screen_label()) })
        } else {
            self.agent.drop = Some(drop);
            return;
        };
        answer(&drop.reply, &value);
    }

    /// Send `text` as a player does: open the chat (`KeyMapping.releaseAll`), let a tick tell
    /// the server the keys are up, then submit; closing the chat holds the keys down again
    /// (`MouseHandler.grabMouse`, `KeyMapping.setAll`). A screen already open has released
    /// them, so the line goes after the tick without touching it.
    pub(in crate::game) fn chat_as_typed(
        &mut self,
        text: String,
        value: Value,
        mods_passed: bool,
        reply: &Sender<String>,
    ) {
        self.agent.chats.push_back(PendingChat {
            text,
            value,
            reply: reply.clone(),
            mods_passed,
            deadline: Instant::now(),
            since: None,
            opened: None,
        });
        if self.agent.chats.len() == 1 {
            self.advance_chat();
        }
    }

    /// The chat screen a pending message opened is up.
    pub(super) fn agent_chat_open(&self) -> bool {
        self.screen == Screen::Chat && self.agent.chats.front().is_some_and(|c| c.opened.is_some())
    }

    pub(super) fn advance_chat(&mut self) {
        let Some(mut chat) = self.agent.chats.pop_front() else {
            return;
        };
        if self.remote.is_none() {
            let value = json!({ "error": "disconnected before the message was sent" });
            answer(&chat.reply, &value);
            self.advance_chat();
            return;
        }
        // Someone closed the chat before it was sent: open it again.
        if self.screen == Screen::Playing
            && let Some(draft) = chat.opened.take()
        {
            self.ui.chat_draft = draft;
            chat.since = None;
        }
        let Some(since) = chat.since else {
            // A turn in flight ends first: a player does not turn and type at once.
            if self.agent.glide.is_none() {
                chat.since = Some(self.ticks);
                chat.deadline = Instant::now() + TICK_WAIT;
                if self.screen == Screen::Playing
                    && self.player.is_some()
                    && !self.screen_over_playing()
                {
                    let draft = self.ui.chat_draft.take();
                    let pressed = self.key_pressed(KeyCode::KeyT, KeyCode::KeyT);
                    if pressed.is_err() || self.screen != Screen::Chat {
                        self.ui.chat_draft = draft;
                        let value = json!({ "error": "the chat screen did not open" });
                        answer(&chat.reply, &value);
                        self.advance_chat();
                        return;
                    }
                    chat.opened = Some(draft);
                }
            }
            self.agent.chats.push_front(chat);
            return;
        };
        // A paused game does not tick, and nothing in it moves.
        if self.ticks <= since && !self.pause {
            if Instant::now() < chat.deadline {
                self.agent.chats.push_front(chat);
                return;
            }
            if let Some(draft) = chat.opened {
                self.close_chat(ChatExit::Done);
                self.ui.chat_draft = draft;
            }
            let value = json!({ "error": "game ticks are not advancing; nothing was sent" });
            answer(&chat.reply, &value);
            self.advance_chat();
            return;
        }
        let screen = if chat.opened.is_some() && self.screen == Screen::Chat {
            self.ui.chat_screen.take()
        } else {
            None
        };
        self.agent.mods_passed = chat.mods_passed;
        match screen {
            // Enter in the chat box.
            Some(screen) => self.submit_chat_line(screen, &chat.text),
            None => self.handle_chat_input(&chat.text),
        }
        self.agent.mods_passed = false;
        if let Some(draft) = chat.opened {
            self.ui.chat_draft = draft;
        }
        answer(&chat.reply, &chat.value);
        self.advance_chat();
    }

    /// The running action waits while a pending message has the chat open, as the player's
    /// own hands would.
    pub(super) fn pause_for_chat(&self, kind: &mut TaskKind) -> bool {
        if !self.agent_chat_open() {
            return false;
        }
        match kind {
            // Standing still here is not being stuck.
            TaskKind::Goto(goto) => goto.progress_tick = self.ticks,
            TaskKind::Break(b) if b.collect_until.is_none() => {}
            TaskKind::Click {
                sneak: Some(sneak), ..
            } if sneak.click_tick.is_some() => sneak.click_tick = Some(self.ticks + 2),
            _ => return false,
        }
        true
    }

    pub(super) fn cancel_deferred(&mut self, reply: &Value) {
        if let Some(drop) = self.agent.drop.take() {
            answer(&drop.reply, reply);
        }
        for chat in self.agent.chats.drain(..) {
            answer(&chat.reply, reply);
        }
    }
}
