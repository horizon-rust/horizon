//! `session_join`: a client mod has Mojang's session service record a join of a server ID of the mod's own, so
//! its web service can check with `hasJoined` that the player owns the account. The access token stays with the
//! game: the mod gets the account's name, the server ID and whether the join was accepted.
//!
//! The server ID is derived from the mod's ID and the mod's input under a fixed prefix, never taken as given.
//! A server's hash is SHA-1 over its server ID, a secret the client picks and the server's public key, so a mod
//! that could choose the value joined could finish a login to that server as the player.
//!
//! A native mod runs unsandboxed and could reach the account without this call: the declaration and the
//! question say which mods do this openly, they do not contain a hostile one.
use super::Game;
use horizon_client::{
    confirm_screen::Confirm,
    hud::{HudAtlas, HudBatch},
    text::Text,
    ui,
};
use mod_api::{
    MAX_SESSION_JOIN_INPUT, SessionJoinOutcome, SessionJoinRefusal, SessionJoinTicket, WorldEpoch,
};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

/// The prefix of the hashed bytes. It is longer than the 16-byte secret a login hashes first, and its
/// seventeenth byte is not the one a DER public key starts with (`0x30`), so no login to a server with the
/// empty server ID vanilla sends can hash the same bytes.
const DOMAIN: &[u8] = b"horizon-mod-session-join/v1\0";
/// The least time between one mod's joins.
const MOD_INTERVAL: Duration = Duration::from_secs(30);
/// The least time between any two joins: the session service limits how often an account may join.
const ANY_INTERVAL: Duration = Duration::from_secs(10);
/// How long the question ignores clicks, so one meant for the game does not answer it.
const ANSWER_DELAY: Duration = Duration::from_secs(1);

/// The server ID joined for the mod `mod_id` and its `input`: SHA-1 over [`DOMAIN`], the ID, a zero byte and
/// the input, written as a server hash. A mod ID has no zero byte, so no two pairs hash the same bytes.
pub(in crate::game) fn mod_server_id(mod_id: &str, input: &str) -> String {
    let bytes = [DOMAIN, mod_id.as_bytes(), b"\0", input.as_bytes()].concat();
    horizon_protocol::crypto::server_hash("", &bytes, &[])
}

/// The signed-in account, as much of it as a join needs: its name, and the call that joins a server ID as it.
pub(in crate::game) struct Account {
    name: String,
    join: Box<dyn FnOnce(&str) -> bool + Send>,
}

/// The account the game signed in with, joining through Mojang's session service.
fn signed_in() -> Option<Account> {
    let session = horizon_client::auth::current()?;
    Some(Account {
        name: session.name.clone(),
        // The error's text is the service's: nothing of it reaches the mod or the log from here.
        join: Box::new(move |id| horizon_client::auth::join_server(&session, id).is_ok()),
    })
}

enum State {
    /// Waiting for a frame with nothing over the world, to ask.
    Waiting,
    /// The question is up since then.
    Asking(Instant),
    Declined,
    Joining(Receiver<bool>),
}

struct Pending {
    owner: &'static str,
    /// The mod's manifest name, for the question.
    display: String,
    ticket: SessionJoinTicket,
    token: u64,
    name: String,
    server_id: String,
    world: Option<WorldEpoch>,
    state: State,
}

/// The joins of this game. The answers and the rate limit last until it closes, worlds or not.
pub(in crate::game) struct SessionJoins {
    account: fn() -> Option<Account>,
    next: u64,
    pending: Option<Pending>,
    /// What the player answered, by mod ID.
    answers: HashMap<&'static str, bool>,
    started: HashMap<&'static str, Instant>,
    last: Option<Instant>,
}

impl Default for SessionJoins {
    fn default() -> Self {
        Self {
            account: signed_in,
            next: 0,
            pending: None,
            answers: HashMap::new(),
            started: HashMap::new(),
            last: None,
        }
    }
}

/// Starts the join off the game thread.
fn join_on_thread(account: Account, server_id: String) -> Receiver<bool> {
    let (send, receive) = channel();
    let join = account.join;
    // A thread that cannot start drops `send`, which reads as a failed join.
    let _ = std::thread::Builder::new()
        .name("mod-session-join".into())
        .spawn(move || {
            let _ = send.send(join(&server_id));
        });
    receive
}

impl SessionJoins {
    fn rate_limited(&self, owner: &str, now: Instant) -> bool {
        let within = |at: &Instant, wait| now.saturating_duration_since(*at) < wait;
        self.started
            .get(owner)
            .is_some_and(|at| within(at, MOD_INTERVAL))
            || self.last.is_some_and(|at| within(&at, ANY_INTERVAL))
    }

    /// Takes a request whose caller is allowed to ask, in a world.
    fn start(
        &mut self,
        owner: &'static str,
        display: String,
        input: &str,
        token: u64,
        world: Option<WorldEpoch>,
        now: Instant,
    ) -> Result<SessionJoinTicket, SessionJoinRefusal> {
        if input.is_empty() || input.len() > MAX_SESSION_JOIN_INPUT {
            return Err(SessionJoinRefusal::InvalidInput);
        }
        let Some(account) = (self.account)() else {
            return Err(SessionJoinRefusal::NotSignedIn);
        };
        let answer = self.answers.get(owner).copied();
        if answer == Some(false) {
            return Err(SessionJoinRefusal::Declined);
        }
        if self.pending.is_some() {
            return Err(SessionJoinRefusal::Busy);
        }
        if self.rate_limited(owner, now) {
            return Err(SessionJoinRefusal::RateLimited);
        }
        self.started.insert(owner, now);
        self.last = Some(now);
        self.next += 1;
        let ticket = SessionJoinTicket(self.next);
        let name = account.name.clone();
        let server_id = mod_server_id(owner, input);
        let state = match answer {
            Some(_) => State::Joining(join_on_thread(account, server_id.clone())),
            None => State::Waiting,
        };
        self.pending = Some(Pending {
            owner,
            display,
            ticket,
            token,
            name,
            server_id,
            world,
            state,
        });
        Ok(ticket)
    }

    /// The player's answer to the question on screen. Yes joins with the account signed in now, which is
    /// the one the question was asked for: a game signs in once.
    fn answer(&mut self, yes: bool) {
        let Some(pending) = self.pending.as_mut() else {
            return;
        };
        if !matches!(pending.state, State::Asking(_)) {
            return;
        }
        self.answers.insert(pending.owner, yes);
        log::info!(
            "mod {}: session_join: the player answered {}",
            pending.owner,
            if yes { "Yes" } else { "No" }
        );
        pending.state = match (yes, (self.account)()) {
            (true, Some(account)) => {
                State::Joining(join_on_thread(account, pending.server_id.clone()))
            }
            // Signed out since: dropping the sender reads as a failed join.
            (true, None) => State::Joining(channel().1),
            (false, _) => State::Declined,
        };
    }

    pub(in crate::game) fn asking(&self) -> bool {
        matches!(
            self.pending,
            Some(Pending {
                state: State::Asking(_),
                ..
            })
        )
    }

    /// The finished join, taken once.
    fn take_finished(&mut self) -> Option<(Pending, SessionJoinOutcome)> {
        let pending = self.pending.as_ref()?;
        let outcome = match &pending.state {
            State::Waiting | State::Asking(_) => return None,
            State::Declined => SessionJoinOutcome::Declined,
            State::Joining(receive) => match receive.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Ok(true) => SessionJoinOutcome::Joined {
                    name: pending.name.clone(),
                    server_id: pending.server_id.clone(),
                },
                Ok(false) | Err(TryRecvError::Disconnected) => SessionJoinOutcome::Failed,
            },
        };
        self.pending.take().map(|p| (p, outcome))
    }
}

/// The question's title and message.
fn question(display: &str, mod_id: &str) -> (String, String) {
    (
        horizon_client::lang::tr("horizon.session_join.title", &[]),
        horizon_client::lang::tr("horizon.session_join.message", &[&display, &mod_id]),
    )
}

impl Game<'_> {
    /// `session_join` for the mod whose hook is running.
    pub(in crate::game) fn session_join(
        &mut self,
        input: &str,
        token: u64,
    ) -> Result<SessionJoinTicket, SessionJoinRefusal> {
        let owner =
            mod_api::content::crash::current_native_mod().ok_or(SessionJoinRefusal::NotInMod)?;
        let display = self
            .native_grant(|native| native.session_join)
            .filter(|_| self.options.execution_role.is_client() && !self.options.split_guest);
        let result = match display {
            None => Err(SessionJoinRefusal::NotPermitted),
            Some(_) if self.player.is_none() => Err(SessionJoinRefusal::NotInWorld),
            Some(display) => {
                let world = self.native_lifecycle.epoch();
                self.session_joins
                    .start(owner, display, input, token, world, Instant::now())
            }
        };
        if let Err(refusal) = &result {
            log::debug!("mod {owner}: session_join: refused ({refusal:?})");
        }
        result
    }

    /// The client tick's turn: drops a join whose world is gone, puts a waiting question up once nothing is
    /// over the world, and tells a finished join to the mod that asked.
    pub(super) fn native_client_tick_session_join(&mut self) {
        let world = self.native_lifecycle.epoch();
        let gone = self
            .session_joins
            .pending
            .as_ref()
            .is_some_and(|p| p.world != world || self.player.is_none());
        if gone {
            self.session_joins.pending = None;
            return;
        }
        let clear = self.screen == super::Screen::Playing && !self.screen_over_playing();
        if clear
            && let Some(pending) = self.session_joins.pending.as_mut()
            && matches!(pending.state, State::Waiting)
        {
            pending.state = State::Asking(Instant::now());
            // Gui.setScreen: KeyMapping.releaseAll, so nothing goes on behind the question.
            self.keys.clear();
            self.capture(false);
        }
        if let Some((done, outcome)) = self.session_joins.take_finished() {
            if outcome == SessionJoinOutcome::Failed {
                log::warn!("mod {}: session_join: the join failed", done.owner);
            }
            self.native_client_session_joined(done.owner, done.ticket, done.token, &outcome);
        }
    }

    pub(in crate::game) fn answer_session_join_prompt(&mut self, yes: bool) {
        if !self.session_joins.asking() {
            return;
        }
        self.session_joins.answer(yes);
        if self.screen == super::Screen::Playing
            && !self.screen_over_playing()
            && self.player.is_some()
        {
            self.capture(true);
        }
    }

    fn session_join_layout(
        &self,
        atlas: &HudAtlas,
        size: (f32, f32),
    ) -> Option<(Confirm, String, String, Instant)> {
        let pending = self.session_joins.pending.as_ref()?;
        let State::Asking(since) = pending.state else {
            return None;
        };
        let (title, message) = question(&pending.display, pending.owner);
        let layout = Confirm::new(
            &atlas.font,
            size,
            &Text::literal(&title),
            &Text::literal(&message),
        );
        Some((layout, title, message, since))
    }

    pub(in crate::game) fn draw_session_join_prompt(&self, batch: &mut HudBatch) {
        let atlas = &self.gui.atlas;
        let (w, h) = (batch.width, batch.height);
        let Some((mut layout, title, message, since)) = self.session_join_layout(atlas, (w, h))
        else {
            return;
        };
        horizon_client::widgets::cover_frame();
        horizon_client::widgets::begin_screen(|| {
            super::screen_info::confirm("session_join_prompt", &title, &message)
        });
        ui::menu_background(batch, atlas, 0.0, 0.0, w, h, true);
        let labels = [
            Text::translate("gui.yes", &[]),
            Text::translate("gui.no", &[]),
        ];
        layout.declare_no();
        layout.draw_active(
            batch,
            atlas,
            self.cursor.pixel(),
            [&labels[0], &labels[1]],
            since.elapsed() >= ANSWER_DELAY,
        );
    }

    pub(in crate::game) fn session_join_prompt_click(&mut self) {
        let Some((layout, _, _, since)) =
            self.session_join_layout(&self.gui.atlas, self.gui_size())
        else {
            return;
        };
        if since.elapsed() < ANSWER_DELAY {
            return;
        }
        if let Some(yes) = layout.answer_at(self.cursor.input()) {
            self.audio.play_button_click();
            self.answer_session_join_prompt(yes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The server IDs the fake session service was asked to join, with the thread that asked.
    static JOINED: Mutex<Vec<(String, std::thread::ThreadId)>> = Mutex::new(Vec::new());

    /// A signed-in account whose session service is this test's: it accepts, and remembers.
    fn fake() -> Option<Account> {
        Some(Account {
            name: "Alex".into(),
            join: Box::new(|id| {
                JOINED
                    .lock()
                    .unwrap()
                    .push((id.to_owned(), std::thread::current().id()));
                true
            }),
        })
    }

    fn refusing() -> Option<Account> {
        Some(Account {
            name: "Alex".into(),
            join: Box::new(|_| false),
        })
    }

    fn joins(account: fn() -> Option<Account>) -> SessionJoins {
        SessionJoins {
            account,
            ..Default::default()
        }
    }

    fn start(
        joins: &mut SessionJoins,
        owner: &'static str,
        input: &str,
        now: Instant,
    ) -> Result<SessionJoinTicket, SessionJoinRefusal> {
        joins.start(owner, "A mod".into(), input, 7, None, now)
    }

    fn ask(joins: &mut SessionJoins) {
        joins.pending.as_mut().unwrap().state = State::Asking(Instant::now());
    }

    fn finish(joins: &mut SessionJoins) -> SessionJoinOutcome {
        for _ in 0..2000 {
            if let Some((_, outcome)) = joins.take_finished() {
                return outcome;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("the join did not finish");
    }

    fn joined(id: &str) -> usize {
        JOINED
            .lock()
            .unwrap()
            .iter()
            .filter(|(j, _)| j == id)
            .count()
    }

    #[test]
    fn the_server_id_is_the_mods_own() {
        // SHA-1 over the prefix, the ID, a zero byte and the input, computed apart from this code.
        assert_eq!(
            mod_server_id("alpha", "nonce"),
            "-5e7e7a2bb3c762dbb79f1752e35b90ab03fcb192"
        );
        assert_ne!(
            mod_server_id("alpha", "nonce"),
            mod_server_id("beta", "nonce")
        );
        // The zero byte keeps the ID and the input apart.
        assert_ne!(mod_server_id("ab", "c"), mod_server_id("a", "bc"));
        // A login to a server hashes a 16-byte secret, then a DER key, which starts with 0x30: with the
        // prefix longer than the secret and another byte there, no choice of secret gives these bytes.
        assert!(DOMAIN.len() > 16);
        assert_ne!(DOMAIN[16], 0x30);
    }

    #[test]
    fn nothing_is_joined_before_the_player_says_yes() {
        let mut joins = joins(fake);
        let id = mod_server_id("asks", "one");
        start(&mut joins, "asks", "one", Instant::now()).unwrap();
        assert!(joins.take_finished().is_none());
        // An answer before the question is up counts for nothing.
        joins.answer(true);
        assert!(!joins.asking() && joins.answers.is_empty());
        ask(&mut joins);
        assert_eq!(joined(&id), 0);
        joins.answer(true);
        assert_eq!(
            finish(&mut joins),
            SessionJoinOutcome::Joined {
                name: "Alex".into(),
                server_id: id.clone(),
            }
        );
        assert_eq!(joined(&id), 1);
        let asked_on = JOINED
            .lock()
            .unwrap()
            .iter()
            .find(|(j, _)| *j == id)
            .unwrap()
            .1;
        assert_ne!(asked_on, std::thread::current().id(), "off the game thread");
    }

    #[test]
    fn no_holds_and_sends_nothing() {
        let mut joins = joins(fake);
        let now = Instant::now();
        start(&mut joins, "refused", "one", now).unwrap();
        ask(&mut joins);
        joins.answer(false);
        assert_eq!(finish(&mut joins), SessionJoinOutcome::Declined);
        assert_eq!(
            start(
                &mut joins,
                "refused",
                "two",
                now + Duration::from_secs(3600)
            ),
            Err(SessionJoinRefusal::Declined)
        );
        assert_eq!(joined(&mod_server_id("refused", "one")), 0);
    }

    #[test]
    fn yes_is_asked_once_and_joins_are_rate_limited() {
        let mut joins = joins(fake);
        let now = Instant::now();
        let at = |s| now + Duration::from_secs(s);
        start(&mut joins, "often", "one", now).unwrap();
        assert_eq!(
            start(&mut joins, "other", "one", at(60)),
            Err(SessionJoinRefusal::Busy)
        );
        ask(&mut joins);
        joins.answer(true);
        finish(&mut joins);
        for (owner, after) in [("other", 9), ("often", 29)] {
            assert_eq!(
                start(&mut joins, owner, "two", at(after)),
                Err(SessionJoinRefusal::RateLimited)
            );
        }
        start(&mut joins, "often", "two", at(30)).unwrap();
        assert!(matches!(
            joins.pending.as_ref().unwrap().state,
            State::Joining(_)
        ));
        assert!(matches!(
            finish(&mut joins),
            SessionJoinOutcome::Joined { .. }
        ));
    }

    #[test]
    fn nothing_starts_offline_or_with_a_bad_input() {
        let now = Instant::now();
        let mut offline = joins(|| None);
        assert_eq!(
            start(&mut offline, "mod", "one", now),
            Err(SessionJoinRefusal::NotSignedIn)
        );
        let mut joins = joins(fake);
        for input in [String::new(), "x".repeat(MAX_SESSION_JOIN_INPUT + 1)] {
            assert_eq!(
                start(&mut joins, "mod", &input, now),
                Err(SessionJoinRefusal::InvalidInput)
            );
        }
        assert!(joins.pending.is_none() && joins.last.is_none());
    }

    #[test]
    fn a_refused_join_is_a_failure_without_the_services_words() {
        let mut joins = joins(refusing);
        start(&mut joins, "mod", "one", Instant::now()).unwrap();
        ask(&mut joins);
        joins.answer(true);
        assert_eq!(finish(&mut joins), SessionJoinOutcome::Failed);
    }

    #[test]
    #[ignore = "daily"]
    fn the_question_holds_the_input_until_answered() {
        super::super::native_entity_refs::tests::with_client_game(|game| {
            game.screen = crate::game::Screen::Playing;
            game.player = Some(
                horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    horizon_core::geometry::Vec3::new(0.5, 64.0, 0.5),
                )
                .unwrap(),
            );
            game.session_joins.account = fake;
            assert_eq!(
                game.session_join("one", 0),
                Err(SessionJoinRefusal::NotInMod)
            );
            let world = game.native_lifecycle.epoch();
            game.session_joins
                .start("held", "A mod".into(), "one", 0, world, Instant::now())
                .unwrap();
            assert!(!game.prompt_open());
            game.native_client_tick_session_join();
            assert!(game.session_joins.asking() && game.prompt_open());
            // A click meant for the game, just as the question came up, does nothing.
            game.session_join_prompt_click();
            assert!(game.session_joins.asking());
            game.answer_session_join_prompt(false);
            assert!(!game.prompt_open());
            assert_eq!(joined(&mod_server_id("held", "one")), 0);
            game.native_client_tick_session_join();
            assert!(game.session_joins.pending.is_none());
        });
    }
}
