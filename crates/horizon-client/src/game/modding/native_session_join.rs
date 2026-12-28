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
};
use mod_api::{
    MAX_SESSION_JOIN_INPUT, SessionJoinOutcome, SessionJoinRefusal, SessionJoinTicket, WorldEpoch,
};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};
use winit::keyboard::KeyCode;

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
/// The most characters of a mod's name the question shows.
const NAME_CHARS: usize = 32;
/// The question's background.
const BACKDROP: u32 = horizon_client::hud::rgba(20, 20, 20, 255);

/// A mod's manifest name as the question shows it: one line of at most [`NAME_CHARS`] characters, without
/// formatting codes, control characters or the marks that reorder text, so it cannot push the mod's ID or the
/// explanation off the screen, hide them or rearrange them.
fn shown_name(name: &str) -> String {
    let mut plain = String::new();
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        match c {
            // A formatting code is the sign and the character after it.
            '\u{a7}' => {
                chars.next();
            }
            // Zero-width and bidirectional marks.
            '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2069}'
            | '\u{feff}' => {}
            c if c.is_control() || c.is_whitespace() => plain.push(' '),
            c => plain.push(c),
        }
    }
    let line = plain.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= NAME_CHARS {
        return line;
    }
    line.chars()
        .take(NAME_CHARS - 3)
        .chain("...".chars())
        .collect()
}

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
        let display = shown_name(&display);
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
        let gone = self.session_joins.pending.as_ref().is_some_and(|p| {
            p.world != world
                || self.player.is_none()
                || self.settings.mods.disabled.contains(p.owner)
        });
        if gone {
            self.drop_session_join();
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

    /// Drops the pending join, with its question; the mod is told nothing.
    fn drop_session_join(&mut self) {
        let asking = self.session_joins.asking();
        self.session_joins.pending = None;
        if asking {
            self.capture_after_session_join();
        }
    }

    /// Takes the question down while another screen or prompt opens over the world: it is asked
    /// again, with its delay, once nothing is over the world. So it never lies over or under
    /// another prompt, and a click meant for that one cannot answer it.
    pub(in crate::game) fn cover_session_join(&mut self) {
        if let Some(pending) = self.session_joins.pending.as_mut()
            && matches!(pending.state, State::Asking(_))
        {
            pending.state = State::Waiting;
        }
    }

    /// The question's keys: Escape answers no, the rest do nothing.
    pub(in crate::game) fn session_join_prompt_key(&mut self, key: KeyCode) {
        if key == KeyCode::Escape {
            self.answer_session_join_prompt(false);
        }
    }

    pub(in crate::game) fn answer_session_join_prompt(&mut self, yes: bool) {
        if !self.session_joins.asking() {
            return;
        }
        // Turned off since the last tick: nothing is asked for it.
        let disabled = self
            .session_joins
            .pending
            .as_ref()
            .is_some_and(|p| self.settings.mods.disabled.contains(p.owner));
        if disabled {
            self.drop_session_join();
            return;
        }
        self.session_joins.answer(yes);
        self.capture_after_session_join();
    }

    fn capture_after_session_join(&mut self) {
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
        // Opaque, where a screen's own background lets what is under it show: a mod's text drawn there
        // would read as part of the question.
        batch.fill(atlas, 0.0, 0.0, w, h, BACKDROP);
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
    fn a_long_or_odd_name_stays_one_short_line() {
        assert_eq!(shown_name("Join Proof"), "Join Proof");
        assert_eq!(shown_name("a\nb\r\n\t c"), "a b c");
        assert_eq!(
            shown_name("\u{a7}0hidden\u{a7}r \u{202e}name\u{200b}"),
            "hidden name"
        );
        let long = shown_name(&"Trusted by Mojang\n".repeat(40));
        assert_eq!(long.chars().count(), NAME_CHARS);
        assert!(long.ends_with("...") && !long.contains('\n'));
    }

    /// A game in a world, screen clear, signed in to the test's service.
    fn in_world(test: impl FnOnce(&mut Game<'_>)) {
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
            test(game);
        });
    }

    /// Asks for `owner` and ticks: the question is up.
    fn put_up(game: &mut Game<'_>, owner: &'static str) {
        let world = game.native_lifecycle.epoch();
        game.session_joins
            .start(owner, "A mod".into(), "one", 0, world, Instant::now())
            .unwrap();
        game.native_client_tick_session_join();
        assert!(game.session_joins.asking() && game.prompt_open());
    }

    /// The question's delay has passed.
    fn wait(game: &mut Game<'_>) {
        game.session_joins.pending.as_mut().unwrap().state =
            State::Asking(Instant::now() - ANSWER_DELAY);
    }

    /// A left press on the question's Yes button, through the window's input.
    fn press_yes(game: &mut Game<'_>) {
        let (layout, ..) = game
            .session_join_layout(&game.gui.atlas, game.gui_size())
            .expect("the question is up");
        let (x, y) = layout.buttons[0];
        game.cursor = (x + 75.0, y + 10.0).into();
        left_press(game);
    }

    fn left_press(game: &mut Game<'_>) {
        game.handle_window_event_inner(
            &crate::game::event_loop::NoEventLoop,
            winit::event::WindowEvent::MouseInput {
                device_id: winit::event::DeviceId::dummy(),
                state: winit::event::ElementState::Pressed,
                button: winit::event::MouseButton::Left,
            },
        );
    }

    #[test]
    #[ignore = "daily"]
    fn yes_waits_its_delay_and_escape_says_no() {
        in_world(|game| {
            assert_eq!(
                game.session_join("one", 0),
                Err(SessionJoinRefusal::NotInMod)
            );
            put_up(game, "clicked");
            // A click meant for the game, on Yes just as the question came up, does nothing.
            press_yes(game);
            assert!(game.session_joins.asking());
            assert!(game.session_joins.answers.is_empty());
            wait(game);
            press_yes(game);
            assert_eq!(game.session_joins.answers.get("clicked"), Some(&true));
            assert!(!game.prompt_open());
            game.session_joins.pending = None;
            game.session_joins.last = None;

            put_up(game, "escaped");
            game.session_join_prompt_key(KeyCode::Enter);
            assert!(game.session_joins.asking());
            game.session_join_prompt_key(KeyCode::Escape);
            assert_eq!(game.session_joins.answers.get("escaped"), Some(&false));
            assert!(!game.prompt_open());
            assert_eq!(joined(&mod_server_id("escaped", "one")), 0);
        });
    }

    /// A mod's link prompt opening while the question is up takes its place; the two never lie
    /// over each other, and the question comes back with its delay.
    #[test]
    #[ignore = "daily"]
    fn another_prompt_withdraws_the_question() {
        in_world(|game| {
            put_up(game, "covered");
            wait(game);
            game.open_screen_overlay("link_prompt", |game| {
                game.link_prompt = Some("https://example.invalid/".into());
            });
            assert!(!game.session_joins.asking(), "two prompts are up");
            game.native_client_tick_session_join();
            assert!(!game.session_joins.asking(), "asked over the link prompt");
            game.answer_link_prompt(false);
            // Before the next tick, and just after it, a click cannot answer.
            left_press(game);
            game.native_client_tick_session_join();
            assert!(game.session_joins.asking());
            press_yes(game);
            assert!(game.session_joins.answers.is_empty(), "no fresh delay");
        });
    }

    /// The question covers the whole screen opaquely before it writes anything.
    #[test]
    #[ignore = "daily"]
    fn nothing_under_the_question_shows_through() {
        in_world(|game| {
            put_up(game, "opaque");
            let mut drawn = HudBatch::scratch([854, 480]);
            game.draw_session_join_prompt(&mut drawn);
            let mut cover = HudBatch::scratch([854, 480]);
            cover.fill(
                &game.gui.atlas,
                0.0,
                0.0,
                cover.width,
                cover.height,
                BACKDROP,
            );
            assert_eq!(BACKDROP >> 24, 255);
            let bytes = |batch: &HudBatch| {
                bytemuck::cast_slice::<_, u8>(&batch.vertices[..cover.vertices.len()]).to_vec()
            };
            assert!(!cover.vertices.is_empty() && drawn.vertices.len() > cover.vertices.len());
            assert_eq!(bytes(&drawn), bytes(&cover));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn refocusing_and_losing_focus_leave_the_question_alone() {
        in_world(|game| {
            game.focused = true;
            game.options.no_pause = false;
            put_up(game, "focused");
            assert!(game.capture_would_be_refused(), "the pointer is grabbed");
            game.focus_lost = Some(Instant::now() - Duration::from_secs(2));
            game.pause_if_inactive();
            assert_eq!(game.screen, crate::game::Screen::Playing, "paused under it");
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_mod_turned_off_is_not_asked_about() {
        in_world(|game| {
            let world = game.native_lifecycle.epoch();
            game.session_joins
                .start(
                    "turned_off",
                    "A mod".into(),
                    "one",
                    0,
                    world,
                    Instant::now(),
                )
                .unwrap();
            game.settings.mods.disabled.insert("turned_off".into());
            game.native_client_tick_session_join();
            assert!(!game.session_joins.asking() && game.session_joins.pending.is_none());

            // Turned off with the question up: Yes joins nothing.
            game.settings.mods.disabled.clear();
            game.session_joins.last = None;
            put_up(game, "late");
            game.settings.mods.disabled.insert("late".into());
            game.answer_session_join_prompt(true);
            assert!(game.session_joins.pending.is_none());
            assert!(game.session_joins.answers.is_empty());
        });
    }
}
