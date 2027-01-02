//! Play touch (Android touch input, part 11a): the landed `TouchControls`
//! state machine wired into play. The joystick and D-pad axes join the
//! `PadState` the pad path already merges; the built-in buttons fire
//! their labeled actions directly, so controller rebindings cannot
//! rename them, and pause is Escape. Camera drags turn through
//! `look_turn`, hotbar taps select a slot, and custom buttons, the player's from `horizon-touch.json` and mods'
//! through the merged feed, drain as key and action tokens.
//!
//! Last device wins: a touch press makes touch the active input and the
//! controls draw; a keyboard, mouse or pad press puts them away until the
//! next touch. Nothing draws before the first touch (the seen latch), so a
//! desktop with no touch surface sees no change.
//!
//! Out of this slice, named gaps: the custom button editor (6b), gyro aim
//! (12), and live labels for the vertical movement buttons.
use super::{Game, Screen};
use horizon_client::actions::Action;
use horizon_client::first_person::Hand;
use horizon_client::gamepad::{Button, PadState};
use horizon_client::held::Source;
use horizon_client::mobs::leash::ClickAnswer;
use horizon_client_ui::touch::{TouchControls, crosshair_aimed};
#[cfg(target_os = "android")]
use horizon_client_ui::touch::{camera_delta, hotbar_slot};
use std::collections::HashMap;
use winit::event::MouseButton;
#[cfg(target_os = "android")]
use winit::event::{Touch, TouchPhase};
use winit::keyboard::KeyCode;

/// The play-touch state: the controls, and whether touch is the device in
/// charge.
#[derive(Default)]
pub(super) struct PlayTouch {
    controls: TouchControls,
    /// A touch has landed at least once: only then may controls draw.
    seen: bool,
    /// Touch was the last device used.
    active: bool,
    /// The built-in buttons dispatched at the last poll, for their edges.
    buttons: PadState,
    /// A touch press can be followed by a release poll before movement ticks.
    jump_pending: bool,
    /// Where the current world tap or hold aims (0..1 of the surface), kept
    /// after a tap lifts until the tick consumes its queued click.
    aim: Option<[f32; 2]>,
    /// A tap click is queued: keep `aim` until `touch_aim_consumed`.
    aim_tap: bool,
    /// Field of view in degrees when `aim` was stored, so the tap ray does
    /// not recompute it (and rerun mod FOV hooks) on every pick.
    aim_fov: f32,
    /// Live aim seen while a tap click is still queued: the queued click
    /// keeps `aim` until consumed, then this takes over.
    pending_aim: Option<[f32; 2]>,
    pending_aim_fov: f32,
    /// World taps that landed while an earlier tap click was still
    /// queued, each with its own aim and field of view, dispatched in
    /// tap order as earlier clicks are consumed so no click acts at
    /// another tap's aim.
    tap_queue: std::collections::VecDeque<(usize, [f32; 2], f32)>,
    /// A committed world hold dispatched momentarily, per trigger slot
    /// (use, attack), and whether the gesture owns clearing the mapping
    /// at the last release, not only whether its press set it down.
    gesture: [bool; 2],
    gesture_set_down: [bool; 2],
    /// A deferred gesture release left a momentary clear for the last
    /// touch owner of that trigger slot to apply.
    gesture_clear_on_release: [bool; 2],
    /// Touch owners per dispatched action: a built-in button and a custom
    /// button can hold the same action, and it releases only when the last
    /// of them lets go.
    actions: HashMap<String, usize>,
    /// Touch owners per dispatched key and mouse button, as `actions`:
    /// every touch press records the same `Source::Touch`, so without
    /// this one finger's release would remove another's hold.
    keys: HashMap<KeyCode, usize>,
    mouse: [usize; 2],
    /// Of the `mouse` owners, how many came through the action route
    /// rather than a custom key token bound to the button. An action
    /// button that lets go while a gesture still owns the action never
    /// releases its mouse owner, so that owner is stale once no action
    /// owner remains and must not defer the gesture clear.
    mouse_from_action: [usize; 2],
    /// Action owners per trigger slot (use, attack) whose press did not
    /// dispatch, because another owner already held the action: their
    /// release must not dispatch either, or it would decrement a mouse
    /// owner a bound-key button registered and clear its hold early.
    action_unregistered: [usize; 2],
}

/// The labeled action each built-in touch button fires, whatever the
/// controller bindings say: a player who moves controller Jump off South
/// still jumps with the on-screen Jump. Pause has no action; it is Escape.
const TOUCH_BUTTONS: [(Button, Option<&str>); 7] = [
    (Button::South, Some("key.jump")),
    (Button::North, Some("key.inventory")),
    (Button::Start, None),
    (Button::LeftStick, Some("key.sprint")),
    (Button::RightStick, Some("key.sneak")),
    (Button::LeftTrigger, Some("key.use")),
    (Button::RightTrigger, Some("key.attack")),
];

fn touch_button_down(state: &PadState, button: Button) -> bool {
    match button {
        Button::LeftTrigger => state.triggers[0] > 0.0,
        Button::RightTrigger => state.triggers[1] > 0.0,
        _ => state.held(button),
    }
}

/// Whether a gesture press owns clearing the mapping when the trigger
/// slot is released: it set the mapping down itself, or a button already
/// owned the slot, counting a custom button bound to the mouse button,
/// while the mapping is momentary (toggle off).
fn gesture_owns_clear(was_down: bool, button_owners: usize, toggle_option: bool) -> bool {
    !was_down || (button_owners > 0 && !toggle_option)
}

/// Whether the final gesture release clears the mapping: this press
/// owned the clear, or an earlier release deferred it to the last owner.
fn release_owns_clear(set_down: bool, deferred: bool) -> bool {
    set_down || deferred
}

/// The trigger a short world tap fires: attack on a targeted entity, use
/// elsewhere unless the item holds to use.
fn tap_trigger(entity_targeted: bool, held_use: bool) -> Option<usize> {
    if entity_targeted {
        Some(1)
    } else if held_use {
        None
    } else {
        Some(0)
    }
}

/// Whether the nearest candidate entity accepts a use click.
fn nearest_accepts_use(candidates: &[(f64, bool)]) -> bool {
    candidates
        .iter()
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .is_some_and(|&(_, accepts)| accepts)
}

impl PlayTouch {
    /// A tap trigger for `slot` at `aim`: true when it may dispatch
    /// now, false when an earlier tap click is still queued and this
    /// tap waits in `tap_queue` with its own aim.
    fn queue_tap(&mut self, slot: usize, aim: [f32; 2], fov: f32) -> bool {
        if self.aim_tap {
            self.tap_queue.push_back((slot, aim, fov));
            false
        } else {
            self.aim_tap = true;
            true
        }
    }

    /// The tick consumed the queued tap click. Returns the next queued
    /// tap to dispatch now, with `aim` already moved to its point, or
    /// None when the queue is empty and live aim takes over.
    fn consumed_tap(&mut self) -> Option<(usize, [f32; 2], f32)> {
        if !self.aim_tap {
            return None;
        }
        if let Some((slot, aim, fov)) = self.tap_queue.pop_front() {
            self.aim = Some(aim);
            self.aim_fov = fov;
            return Some((slot, aim, fov));
        }
        self.aim_tap = false;
        if let Some(aim) = self.pending_aim.take() {
            self.aim = Some(aim);
            self.aim_fov = self.pending_aim_fov;
        }
        None
    }
}

impl Game<'_> {
    /// Whether play touch controls draw and act right now.
    pub(super) fn touch_play_active(&self) -> bool {
        self.touch_play.seen && self.touch_play.active
    }

    /// Touch has been used at least once (the seen latch).
    pub(super) fn touch_used(&self) -> bool {
        self.touch_play.seen
    }

    /// A touch landed somewhere (menu or play): touch is in charge.
    #[cfg(target_os = "android")]
    pub(super) fn touch_seen(&mut self) {
        // Reactivating after another device took over honors the yield's
        // deferred clear now, before this finger registers: a finger that
        // ended while touch was inactive had its release dropped, and
        // flipping active back on would cancel the next poll's clear and
        // leave its hold stuck. Clearing here drains that release, and
        // the new finger, not yet registered, is untouched by it.
        if self.touch_play.seen && !self.touch_play.active {
            self.touch_clear();
        }
        self.touch_play.seen = true;
        self.touch_play.active = true;
    }

    /// Another device acted: touch controls go away until the next touch.
    /// Held fingers are released by the next poll's clear, or by the
    /// reactivating touch if one lands first, draining their key releases
    /// either way.
    pub(super) fn touch_yield(&mut self) {
        self.touch_play.active = false;
        // Menu latches die with the takeover so F3 cannot stay held in
        // `physical_keys` or the debug modifier.
        self.release_touch_latches();
        self.touch_cancel_jump();
    }

    pub(super) fn touch_cancel_jump(&mut self) {
        self.touch_play.jump_pending = false;
    }

    /// Consume the press even when Jump is still held or a screen took the tick.
    pub(super) fn jump_for_tick(&mut self, playing: bool) -> bool {
        let tapped = std::mem::take(&mut self.touch_play.jump_pending);
        playing && (tapped || self.keys.held(Action::Jump))
    }

    /// Refresh the controls from the merged settings feed: player buttons
    /// first, then mods', deduplicated by key token, capped, never
    /// persisted. Recomputed on each use so rebinds and newly registered
    /// mod buttons are picked up without a refresh hook of our own.
    fn touch_refresh(&mut self, size: [u32; 2]) {
        let settings = self.merged_touch_settings();
        self.touch_play.controls.settings = settings;
        self.touch_play.controls.force_crosshair = false;
        self.touch_play.controls.viewport(size[0], size[1]);
    }

    fn play_touch_surface(&self) -> [u32; 2] {
        self.renderer
            .as_ref()
            .map_or([1280, 720], |r| [r.config.width, r.config.height])
    }

    /// A touch event while playing (menus are parts 9a/11b, `menu_touch`).
    #[cfg(target_os = "android")]
    pub(super) fn play_touch(&mut self, touch: Touch) {
        // A finger that landed before another device took over does not
        // keep steering: its release is the next poll's clear. A fresh
        // press was marked seen by the window handler before this call.
        if !self.touch_play_active() {
            return;
        }
        let size = self.play_touch_surface();
        self.touch_refresh(size);
        self.touch_sync_flags();
        let point = [
            (touch.location.x / f64::from(size[0].max(1))) as f32,
            (touch.location.y / f64::from(size[1].max(1))) as f32,
        ];
        if touch.phase == TouchPhase::Started
            && self.hotbar_takes_wheel()
            && !self.spectator()
            && self.touch_play.controls.control_at(point).is_none()
            && self.touch_play.controls.custom_at(point).is_none()
            && let Some(metrics) = self.pointer_metrics()
            && let Some(slot) = hotbar_slot(metrics.width, metrics.height, {
                let at = metrics.project(touch.location).input();
                [at.0, at.1]
            })
        {
            // A hotbar tap selects the slot and owns the finger, so its
            // drag does not also turn the camera.
            self.selected = slot;
            self.touch_play.controls.ignore(touch.id);
            return;
        }
        if touch.phase == TouchPhase::Cancelled {
            self.touch_play.controls.cancel(touch.id);
            return;
        }
        let (started, ended) = match touch.phase {
            TouchPhase::Started => (true, false),
            TouchPhase::Moved => (false, false),
            TouchPhase::Ended => (false, true),
            TouchPhase::Cancelled => unreachable!(),
        };
        let delta = self
            .touch_play
            .controls
            .update(touch.id, point, started, ended);
        if delta != [0.0; 2] && self.player.is_some() {
            let degrees = camera_delta(delta, size[0], size[1], &self.touch_play.controls.settings);
            // `look_turn` takes Entity.turn units: degrees over 0.15, as
            // the pad look path converts.
            self.look_turn(f64::from(degrees[0]) / 0.15, f64::from(degrees[1]) / 0.15);
        }
    }

    /// Once per poll: this tick's touch `PadState`, or nothing while a menu
    /// is open, another device is in charge, or the window lost focus.
    /// Clearing drains held custom keys so nothing sticks across screens.
    pub(super) fn touch_poll_state(&mut self) -> PadState {
        let playing = self.title.is_none()
            && self.screen == Screen::Playing
            && !self.screen_over_playing()
            && self.player.is_some();
        if !self.touch_play_active()
            || !playing
            || !self.focused
            || self.input_source.is_some()
            || self.scripted_run()
            || self.reload_overlay_shown()
            || self.loading_overlay_preview_blocks_input()
        {
            self.touch_clear();
            return PadState::default();
        }
        let size = self.play_touch_surface();
        self.touch_refresh(size);
        self.touch_sync_flags();
        let state = self.touch_play.controls.poll_state();
        let live_aim = self.touch_play.controls.aim;
        let tap_point = self.touch_play.controls.tap_point;
        let button_triggers = self.touch_play.controls.button_triggers;
        let mut pending_aim_stored = false;
        let mut poll_fov = None;
        if let Some(aim) = live_aim {
            let fov = self.eye_position().map(|eye| self.fov_degrees(1.0, eye));
            poll_fov = fov;
            if self.touch_play.aim_tap {
                self.touch_play.pending_aim = Some(aim);
                if let Some(fov) = fov {
                    self.touch_play.pending_aim_fov = fov;
                }
                pending_aim_stored = true;
            } else {
                self.touch_play.aim = Some(aim);
                if let Some(fov) = fov {
                    self.touch_play.aim_fov = fov;
                }
            }
        }
        let (holding, holding_use) = (
            self.touch_play.controls.holding,
            self.touch_play.controls.holding_use,
        );
        if holding && !holding_use {
            let swapped = self.touch_swap_pending_aim();
            let accepts = self.touch_entity_accepts_use();
            if swapped {
                self.touch_swap_pending_aim();
            }
            if accepts {
                self.touch_play.controls.latch_use();
            }
        }
        let mut tap_slot = None;
        if let Some(held_use) = self.touch_play.controls.take_tap() {
            let saved_aim = self.touch_play.aim;
            let saved_fov = self.touch_play.aim_fov;
            if let Some(point) = tap_point {
                self.touch_play.aim = Some(point);
            }
            self.ask_crosshair();
            let entity_targeted = self.entity_targeted() && self.using.is_none();
            let triggered = tap_trigger(entity_targeted, held_use);
            self.touch_play.aim = saved_aim;
            self.touch_play.aim_fov = saved_fov;
            if let Some(slot) = triggered {
                let tap_aim = tap_point
                    .or(self.touch_play.pending_aim)
                    .or(self.touch_play.aim)
                    .unwrap_or([0.5, 0.5]);
                let tap_fov = if pending_aim_stored {
                    self.touch_play.pending_aim_fov
                } else {
                    self.touch_play.aim_fov
                };
                if self.touch_play.queue_tap(slot, tap_aim, tap_fov) {
                    tap_slot = Some(slot);
                    self.touch_play.aim = Some(tap_aim);
                    // Live aim from a resting finger promotes once the
                    // tap click is consumed.
                    if let Some(live) = live_aim
                        && live != tap_aim
                    {
                        self.touch_play.pending_aim = Some(live);
                        self.touch_play.pending_aim_fov = saved_fov;
                    }
                } else if let Some(live) = live_aim
                    && live != tap_aim
                {
                    // The tap waits with its own aim; keep live aim for
                    // promotion after the queued clicks consume.
                    self.touch_play.pending_aim = Some(live);
                    if let Some(fov) = poll_fov {
                        self.touch_play.pending_aim_fov = fov;
                    }
                }
            } else if live_aim == tap_point || live_aim.is_none() {
                // The held_use tap did nothing; drop its aim, not a
                // resting finger's.
                self.touch_play.pending_aim = None;
            }
        }
        if self.touch_play.controls.aim.is_none()
            && !self.touch_play.aim_tap
            && !self.touch_play.controls.holding
        {
            self.touch_play.aim = None;
            self.touch_play.pending_aim = None;
        }
        self.touch_drain();
        let buttons = PadState {
            triggers: [
                if button_triggers[0] { 1.0 } else { 0.0 },
                if button_triggers[1] { 1.0 } else { 0.0 },
            ],
            ..state
        };
        self.touch_dispatch_buttons(&buttons);
        let desired = if self.touch_play.controls.holding {
            Some(if self.touch_play.controls.holding_use {
                0
            } else {
                1
            })
        } else {
            None
        };
        for slot in 0..2 {
            if self.touch_play.gesture[slot] && desired != Some(slot) {
                let set_down = self.touch_play.gesture_set_down[slot];
                self.touch_gesture_release(slot, set_down);
                self.touch_play.gesture[slot] = false;
                self.touch_play.gesture_set_down[slot] = false;
            }
        }
        if let Some(slot) = desired
            && !self.touch_play.gesture[slot]
        {
            self.touch_play.gesture_set_down[slot] = self.touch_gesture_press(slot);
            self.touch_play.gesture[slot] = true;
        }
        if let Some(slot) = tap_slot {
            let set_down = self.touch_gesture_press(slot);
            self.touch_gesture_release(slot, set_down);
        }
        // Only the axes join the pad merge: the buttons already fired
        // their labeled actions above, so controller rebindings cannot
        // rename them and a held finger is not a held controller button.
        PadState {
            left: state.left,
            right: state.right,
            ..PadState::default()
        }
    }

    /// The field of view in degrees the tap ray was picked with.
    pub(in crate::game) fn touch_aim_fov(&self) -> f32 {
        let fov = self.touch_play.aim_fov;
        if (1.0..=179.0).contains(&fov) {
            fov
        } else {
            self.settings.fov.clamp(1.0, 179.0)
        }
    }

    /// Whether the entity under the finger ray takes a use click rather than
    /// an attack. The nearest entity decides, so a nearer mob that would not
    /// take the click blocks a boat behind it. Passing boats, carts, and
    /// frames do not accept, matching `remote_use_entity`.
    fn touch_entity_accepts_use(&mut self) -> bool {
        let mut candidates = Vec::new();
        if let Some((i, d)) = self.boat_hit()
            && self.before_block(d)
        {
            let sneaking = self.remote_shift_down();
            let accepts = self.remote_boat_answer(i, Hand::Main, sneaking) != ClickAnswer::Pass
                || self.remote_boat_answer(i, Hand::Off, sneaking) != ClickAnswer::Pass;
            candidates.push((d, accepts));
        }
        if let Some((i, d)) = self.cart_hit()
            && self.before_block(d)
        {
            let c = &self.carts[i];
            let sneaking = self.remote_shift_down();
            let ridden =
                self.riding == Some(c.id) || self.mobs.iter().any(|m| m.extra.mount == Some(c.id));
            let accepts =
                !c.kind
                    .interact_passes(sneaking, ridden, self.can_use_game_master_blocks());
            candidates.push((d, accepts));
        }
        if let Some((_, d, _)) = self.armor_stand_hit()
            && self.before_block(d)
        {
            candidates.push((d, true));
        }
        if let Some((i, d)) = self.frame_hit()
            && self.before_block(d)
        {
            let f = &self.item_frames[i];
            let hand_has_item = self
                .inventory
                .get(self.selected)
                .and_then(Option::as_ref)
                .is_some()
                || self.offhand.is_some();
            let accepts = !f.fixed && (f.item.is_some() || hand_has_item);
            candidates.push((d, accepts));
        }
        if let Some((i, d, _)) = self.mob_hit()
            && self.before_block(d)
        {
            let accepts = self.remote_mob_would_take(i, Hand::Main)
                || self.remote_mob_would_take(i, Hand::Off);
            candidates.push((d, accepts));
        }
        nearest_accepts_use(&candidates)
    }

    /// Where a queued or active world aim sits (0..1 of the surface), only
    /// while touch is in charge.
    pub(in crate::game) fn touch_aim_point(&self) -> Option<[f32; 2]> {
        if self.touch_play_active() {
            self.touch_play.aim
        } else {
            None
        }
    }

    /// Swap the queued tap aim with the live aim seen while it was
    /// queued, so a classification reads the live finger; true when a
    /// swap happened and the caller must swap back.
    fn touch_swap_pending_aim(&mut self) -> bool {
        if self.touch_play.pending_aim.is_none() {
            return false;
        }
        std::mem::swap(&mut self.touch_play.aim, &mut self.touch_play.pending_aim);
        std::mem::swap(
            &mut self.touch_play.aim_fov,
            &mut self.touch_play.pending_aim_fov,
        );
        true
    }

    /// The tick consumed the queued tap click: a queued later tap
    /// dispatches here with its own aim, else live aim seen while it was
    /// queued promotes and `aim_tap` clears. A tap click is one-shot,
    /// and aim stays until the tick consumes the queued click so it acts
    /// where the finger tapped, then live aim takes over. The next poll
    /// drops `aim` once no tap is queued.
    pub(in crate::game) fn touch_aim_consumed(&mut self) {
        if let Some((slot, _, _)) = self.touch_play.consumed_tap() {
            // Dispatch the next tap now; its click queues for the next
            // tick and acts at its own aim, which consumed_tap kept.
            let set_down = self.touch_gesture_press(slot);
            self.touch_gesture_release(slot, set_down);
        }
    }

    /// Whether the crosshair draws: always without touch-driven play, and
    /// with touch only for crosshair schemes or crosshair-aimed items.
    pub(in crate::game) fn touch_crosshair_shown(&self) -> bool {
        !self.touch_play_active()
            || self.touch_settings.crosshair()
            || self.touch_play.controls.crosshair_aimed
    }

    /// Whether a touch button, built-in or custom, holds `action` now.
    pub(super) fn touch_holds_action(&self, action: &str) -> bool {
        self.touch_play.actions.contains_key(action)
    }

    /// One touch owner pressing or letting go of `action`: the action
    /// itself fires on the first press and the last release, so a
    /// built-in button and a custom button holding the same action do
    /// not release each other. Held routes (the creative toolbar
    /// activators) do nothing in `pad_action_from`; the count here is
    /// what `input_holds` reads for them.
    fn touch_action(&mut self, action: &str, down: bool) {
        let slot = match action {
            "key.use" => Some(0usize),
            "key.attack" => Some(1usize),
            _ => None,
        };
        let mut dispatch = true;
        let mut owner_released = false;
        let fire = if down {
            let owners = self
                .touch_play
                .actions
                .entry(action.to_owned())
                .or_default();
            *owners += 1;
            *owners == 1
        } else {
            match self.touch_play.actions.get_mut(action) {
                Some(owners) if *owners > 1 => {
                    *owners -= 1;
                    owner_released = true;
                    false
                }
                Some(_) => {
                    self.touch_play.actions.remove(action);
                    owner_released = true;
                    true
                }
                // A release with no press on record still reaches the
                // mapping, so nothing can stay held on its account.
                None => true,
            }
        };
        if down
            && let Some(s) = slot
            && !fire
        {
            self.touch_play.action_unregistered[s] += 1;
        }
        if !down
            && let Some(s) = slot
            && owner_released
            && self.touch_play.action_unregistered[s] > 0
        {
            self.touch_play.action_unregistered[s] -= 1;
            dispatch = false;
        }
        if fire
            && dispatch
            && let Err(e) = self.pad_action_from(action, down, Source::Touch)
        {
            log::warn!("Horizon: touch action {action}: {e}");
        }
        if !down
            && let Some(slot) = slot
            && !self.touch_play.actions.contains_key(action)
        {
            self.touch_apply_gesture_clear(slot, false);
        }
    }

    /// A deferred gesture release left a momentary clear for the last
    /// touch owner. `send_extras` is whether this route still owes the
    /// extras release the gesture press sent.
    fn touch_apply_gesture_clear(&mut self, slot: usize, send_extras: bool) {
        if !self.touch_play.gesture_clear_on_release[slot] {
            return;
        }
        let button = [MouseButton::Right, MouseButton::Left][slot];
        let action = ["key.use", "key.attack"][slot];
        if self.touch_bound_mouse_owners(button) > 0 || self.touch_holds_action(action) {
            return;
        }
        self.touch_consume_stale_action_mouse(button);
        self.touch_play.gesture_clear_on_release[slot] = false;
        if self.mouse_mapping_held_elsewhere(button, Source::Touch) {
            return;
        }
        if send_extras {
            self.extras_mouse(button, false);
        }
        let idx = [3usize, 2][slot];
        self.toggles.0[idx].set_down(false, false);
        self.left = self.toggles.is_down(2);
        self.right = self.toggles.is_down(3);
        if !self.right {
            self.legacy_block_suppressed = None;
        }
    }

    /// Whether a touch owner holds this mouse button now.
    pub(super) fn touch_holds_mouse(&self, button: MouseButton) -> bool {
        match button {
            MouseButton::Left => self.touch_play.mouse[0] > 0,
            MouseButton::Right => self.touch_play.mouse[1] > 0,
            _ => false,
        }
    }

    /// Touch owners of this mouse button from a custom key token bound
    /// to it, not from the action route.
    fn touch_bound_mouse_owners(&self, button: MouseButton) -> usize {
        match button {
            MouseButton::Left => {
                self.touch_play.mouse[0].saturating_sub(self.touch_play.mouse_from_action[0])
            }
            MouseButton::Right => {
                self.touch_play.mouse[1].saturating_sub(self.touch_play.mouse_from_action[1])
            }
            _ => 0,
        }
    }

    /// Drop mouse owners the action route left behind: their button let
    /// go while a gesture owned the action, so no release will come.
    /// Call only when no action owner and no bound-key owner remains.
    fn touch_consume_stale_action_mouse(&mut self, button: MouseButton) {
        let slot = match button {
            MouseButton::Left => Some(0),
            MouseButton::Right => Some(1),
            _ => None,
        };
        if let Some(slot) = slot {
            self.touch_play.mouse[slot] = 0;
            self.touch_play.mouse_from_action[slot] = 0;
        }
    }

    /// A mapped key from touch, fired on the first owner's press and
    /// the last owner's release.
    pub(super) fn touch_mapped_key(
        &mut self,
        key: KeyCode,
        down: bool,
    ) -> horizon_client::Result<()> {
        let fire = if down {
            let owners = self.touch_play.keys.entry(key).or_default();
            *owners += 1;
            *owners == 1
        } else {
            match self.touch_play.keys.get_mut(&key) {
                Some(owners) if *owners > 1 => {
                    *owners -= 1;
                    false
                }
                Some(_) => {
                    self.touch_play.keys.remove(&key);
                    true
                }
                None => true,
            }
        };
        if fire {
            self.mapped_key(key, down, false, key, Source::Touch)?;
            if down && Action::Jump.key() == Some(key) && self.keys.held_by(&key, Source::Touch) {
                self.touch_play.jump_pending = true;
            }
        }
        Ok(())
    }

    /// A mouse mapping from touch, as `touch_mapped_key`. `extras`
    /// carries the mod hook and click counters the action route sends;
    /// a custom key token bound to a mouse button never sent them.
    pub(super) fn touch_mouse_mapping(
        &mut self,
        button: MouseButton,
        down: bool,
        extras: bool,
    ) -> horizon_client::Result<()> {
        let slot = match button {
            MouseButton::Left => Some(0),
            MouseButton::Right => Some(1),
            _ => None,
        };
        let fire = match slot {
            Some(slot) if down => {
                self.touch_play.mouse[slot] += 1;
                self.touch_play.mouse[slot] == 1
            }
            Some(slot) if self.touch_play.mouse[slot] > 1 => {
                self.touch_play.mouse[slot] -= 1;
                false
            }
            Some(slot) => {
                self.touch_play.mouse[slot] = 0;
                true
            }
            None => true,
        };
        if extras && let Some(mslot) = slot {
            if down {
                self.touch_play.mouse_from_action[mslot] += 1;
            } else {
                self.touch_play.mouse_from_action[mslot] =
                    self.touch_play.mouse_from_action[mslot].saturating_sub(1);
            }
        }
        if !fire {
            // A release that only drops one of several mouse owners can
            // still be the last bound-key owner a deferred gesture clear
            // waits for, when the remaining owner is a stale action one.
            if !down {
                let gesture = match button {
                    MouseButton::Left => Some(1usize),
                    MouseButton::Right => Some(0usize),
                    _ => None,
                };
                if let Some(gslot) = gesture {
                    self.touch_apply_gesture_clear(gslot, !extras);
                }
            }
            return Ok(());
        }
        let gesture = match button {
            MouseButton::Left => Some(1usize),
            MouseButton::Right => Some(0usize),
            _ => None,
        };
        if down
            && let Some(gslot) = gesture
            && self.touch_play.gesture[gslot]
        {
            return Ok(());
        }
        let playing = self.title.is_none() && self.screen == Screen::Playing;
        if extras
            && playing
            && matches!(button, MouseButton::Left | MouseButton::Right)
            && (down || !self.mouse_mapping_held_elsewhere(button, Source::Touch))
        {
            self.extras_mouse(button, down);
        }
        if !down || playing || !extras {
            self.mouse_mapping(button, down, Source::Touch)?;
        }
        if !down && let Some(gslot) = gesture {
            self.touch_apply_gesture_clear(gslot, !extras);
        }
        Ok(())
    }

    /// Momentary world-gesture press for a trigger slot (use, attack): it
    /// bypasses the toggle and holds the mapping only while a touch owner
    /// holds it. Returns whether this press owns clearing the mapping at
    /// the last release of the slot.
    fn touch_gesture_press(&mut self, slot: usize) -> bool {
        let action = ["key.use", "key.attack"][slot];
        let button_owners = self.touch_play.actions.get(action).copied().unwrap_or(0)
            + self.touch_play.mouse[[1, 0][slot]];
        *self
            .touch_play
            .actions
            .entry(action.to_owned())
            .or_default() += 1;
        let button = [MouseButton::Right, MouseButton::Left][slot];
        self.extras_click(button);
        self.pvp_click(button);
        if self.sleeping.is_some() {
            return false;
        }
        self.extras_mouse(button, true);
        let idx = [3usize, 2][slot];
        let was_down = self.toggles.is_down(idx);
        if !was_down {
            self.toggles.0[idx].set_down(true, false);
            self.left = self.toggles.is_down(2);
            self.right = self.toggles.is_down(3);
            if !self.right {
                self.legacy_block_suppressed = None;
            }
        }
        self.mouse_mapping_click(button);
        gesture_owns_clear(
            was_down,
            button_owners,
            [self.settings.toggle_use, self.settings.toggle_attack][slot],
        )
    }

    /// Momentary world-gesture release for a trigger slot: it ends the
    /// mapping only when no touch owner remains and no other source holds
    /// it, so it never ends a hold another owner still has. A custom
    /// button bound to the mouse button still holding defers the clear to
    /// its release. `set_down` is whether the gesture owns clearing the
    /// mapping at the last release.
    fn touch_gesture_release(&mut self, slot: usize, set_down: bool) {
        let action = ["key.use", "key.attack"][slot];
        let no_owner = match self.touch_play.actions.get_mut(action) {
            Some(owners) if *owners > 1 => {
                *owners -= 1;
                false
            }
            Some(_) => {
                self.touch_play.actions.remove(action);
                true
            }
            None => true,
        };
        if !no_owner {
            if set_down {
                self.touch_play.gesture_clear_on_release[slot] = true;
            }
            return;
        }
        // A deferred clear from an earlier gesture release is this
        // release's to apply: carrying it into set_down stops a second
        // hold that joined an already-down mapping from erasing it and
        // leaving attack or use held after every finger lifts.
        let set_down = release_owns_clear(set_down, self.touch_play.gesture_clear_on_release[slot]);
        self.touch_play.gesture_clear_on_release[slot] = false;
        let button = [MouseButton::Right, MouseButton::Left][slot];
        if self.touch_bound_mouse_owners(button) > 0 {
            if set_down {
                self.touch_play.gesture_clear_on_release[slot] = true;
            }
            return;
        }
        self.touch_consume_stale_action_mouse(button);
        if self.mouse_mapping_held_elsewhere(button, Source::Touch) {
            return;
        }
        self.extras_mouse(button, false);
        if set_down {
            let idx = [3usize, 2][slot];
            self.toggles.0[idx].set_down(false, false);
            self.left = self.toggles.is_down(2);
            self.right = self.toggles.is_down(3);
            if !self.right {
                self.legacy_block_suppressed = None;
            }
        }
    }

    /// The built-in buttons' edges since the last poll, each firing its
    /// labeled action; Pause is Escape.
    fn touch_dispatch_buttons(&mut self, state: &PadState) {
        let previous = self.touch_play.buttons;
        self.touch_play.buttons = *state;
        for (button, action) in TOUCH_BUTTONS {
            let (was, now) = (
                touch_button_down(&previous, button),
                touch_button_down(state, button),
            );
            if was == now {
                continue;
            }
            match action {
                Some(action) => self.touch_action(action, now),
                None if now => {
                    if let Err(e) = self.pad_back() {
                        log::warn!("Horizon: touch pause: {e}");
                    }
                }
                None => {}
            }
        }
    }

    fn touch_clear(&mut self) {
        // Clear first, then drain exactly once: `clear` queues the held
        // custom keys' releases, and a shortcut that tested the queue
        // before clearing left those releases to be discarded by the
        // next poll, sticking the key.
        self.touch_play.controls.clear();
        self.touch_drain();
        self.touch_dispatch_buttons(&PadState::default());
        for slot in 0..2 {
            if self.touch_play.gesture[slot] {
                let set_down = self.touch_play.gesture_set_down[slot];
                self.touch_gesture_release(slot, set_down);
            }
        }
        self.touch_play.gesture = [false; 2];
        self.touch_play.gesture_set_down = [false; 2];
        self.touch_play.gesture_clear_on_release = [false; 2];
        self.touch_play.action_unregistered = [0; 2];
        self.touch_play.mouse_from_action = [0; 2];
        self.touch_cancel_jump();
        self.touch_play.aim = None;
        self.touch_play.aim_tap = false;
        self.touch_play.tap_queue.clear();
        self.touch_play.pending_aim = None;
    }

    /// Whether holding a finger on the world uses the held item (food, a
    /// bow, a shield) rather than mining. Food that cannot be eaten now
    /// does not, so the hold still mines.
    fn touch_hold_uses(&self) -> bool {
        let Some(stack) = self.inventory.get(self.selected).and_then(Option::as_ref) else {
            return false;
        };
        let can_eat = self.items().get(&stack.item).is_none_or(|info| {
            horizon_client::item_sync::food(stack, info.food).is_none()
                || self.can_eat(
                    Some(stack),
                    horizon_client::item_sync::can_always_eat(stack, info.can_always_eat),
                )
        });
        can_eat && self.use_duration(stack) > 0
    }

    /// The live facts the controls draw and hit-test by.
    fn touch_sync_flags(&mut self) {
        let stack = self.inventory.get(self.selected).and_then(Option::as_ref);
        let held = stack.map(|s| &*s.item);
        let shield = held == Some("minecraft:shield")
            || self
                .offhand
                .as_ref()
                .is_some_and(|stack| &*stack.item == "minecraft:shield");
        // Read before borrowing the controls: the predicate borrows all of self.
        let hold_uses_item = self.touch_hold_uses();
        let controls = &mut self.touch_play.controls;
        controls.shield_available = shield;
        // Use can fall through to the offhand (empty main hand, offhand
        // bucket), and the server aims that item along the view, so the
        // crosshair must show and the tap must act at the centre.
        let offhand = self.offhand.as_ref().map(|stack| &*stack.item);
        controls.crosshair_aimed =
            held.is_some_and(crosshair_aimed) || offhand.is_some_and(crosshair_aimed);
        controls.sneaking = self.keys.held(Action::Sneak);
        controls.mounted = self.riding.is_some();
        controls.swimming = self
            .player
            .as_ref()
            .is_some_and(|p| p.pose == horizon_client::pose::Pose::Swimming);
        // Flight drives the Up/Down labels and the D-pad sneak centre.
        controls.vertical_movement = self.player.as_ref().is_some_and(|p| p.flying);
        controls.auxiliary_only = false;
        controls.inventory_mode = false;
        controls.hold_uses_item = hold_uses_item;
    }

    /// Custom button tokens and the shortcut request flags, fired through
    /// the same routes a rebound key takes.
    fn touch_drain(&mut self) {
        for (token, down) in self.touch_play.controls.key_events() {
            if let Some(action) = token.strip_prefix("action:") {
                self.touch_action(action, down);
            } else if let Some(key) = horizon_client::keybinds::key_code(&token) {
                for mapped in self.settings.keys.translate_all(key) {
                    let result = match mapped {
                        Ok(k) => self.touch_mapped_key(k, down),
                        Err(button) => self.touch_mouse_mapping(button, down, false),
                    };
                    if let Err(e) = result {
                        log::warn!("Horizon: touch key {token}: {e}");
                    }
                }
            } else {
                log::warn!("Horizon: touch button token {token} names nothing");
            }
        }
        let controls = &mut self.touch_play.controls;
        let clicked = std::mem::take(&mut controls.clicked);
        let chat = std::mem::take(&mut controls.chat_requested);
        let settings = std::mem::take(&mut controls.settings_requested);
        let debug = std::mem::take(&mut controls.debug_requested);
        let perspective = std::mem::take(&mut controls.perspective_requested);
        if clicked {
            self.audio.play_button_click();
        }
        if chat {
            let _ = self.key_pressed(KeyCode::KeyT, KeyCode::KeyT);
        }
        if settings {
            self.open_touch_editor(false);
        }
        if debug {
            // F3 alone has no key_pressed arm; the debug-overlay action
            // is the route that toggles it.
            let _ = self.pad_action("key.debug.overlay", true);
        }
        if perspective {
            let _ = self.key_pressed(KeyCode::F5, KeyCode::F5);
        }
    }

    /// Draw the controls over the HUD, after the pad overlay, only while
    /// playing with touch in charge and the HUD shown.
    #[cfg(target_os = "android")]
    pub(super) fn draw_touch_controls(
        &mut self,
        size: [u32; 2],
        batch: &mut horizon_client::hud::HudBatch,
    ) {
        if !self.touch_play_active()
            || self.ui.hide_gui
            || self.title.is_some()
            || self.screen != Screen::Playing
            || self.screen_over_playing()
            || self.player.is_none()
            || self.reload_overlay_shown()
        {
            return;
        }
        self.touch_refresh(size);
        self.touch_sync_flags();
        self.touch_play.controls.draw(batch, &self.gui.atlas);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Button, PadState, PlayTouch, TOUCH_BUTTONS, gesture_owns_clear, nearest_accepts_use,
        release_owns_clear, tap_trigger, touch_button_down,
    };
    use horizon_client_ui::touch::{Settings, camera_delta, hotbar_slot};

    #[test]
    fn gesture_clear_ownership_cases() {
        assert!(gesture_owns_clear(false, 0, false));
        assert!(gesture_owns_clear(false, 0, true));
        assert!(gesture_owns_clear(true, 1, false));
        assert!(!gesture_owns_clear(true, 1, true));
        assert!(!gesture_owns_clear(true, 0, true));
        assert!(!gesture_owns_clear(true, 0, false));
        // The release decision is slot-independent (Attack and Use alike).
        assert!(release_owns_clear(true, false));
        assert!(release_owns_clear(false, true));
        assert!(release_owns_clear(true, true));
        assert!(!release_owns_clear(false, false));
    }

    #[test]
    fn tap_trigger_attacks_entities_and_uses_world() {
        assert_eq!(tap_trigger(true, true), Some(1));
        assert_eq!(tap_trigger(true, false), Some(1));
        assert_eq!(tap_trigger(false, true), None);
        assert_eq!(tap_trigger(false, false), Some(0));
    }

    #[test]
    fn second_tap_waits_for_first_click() {
        let mut touch = PlayTouch {
            aim: Some([0.25, 0.5]),
            ..Default::default()
        };
        assert!(touch.queue_tap(0, [0.25, 0.5], 70.0));
        assert!(!touch.queue_tap(1, [0.75, 0.5], 80.0));
        assert_eq!(touch.aim, Some([0.25, 0.5]));
        assert_eq!(touch.consumed_tap(), Some((1, [0.75, 0.5], 80.0)));
        assert_eq!(touch.aim, Some([0.75, 0.5]));
        assert!(touch.aim_tap);
        assert_eq!(touch.consumed_tap(), None);
        assert!(!touch.aim_tap);
    }

    #[test]
    fn nearest_accepts_use_lets_nearest_entity_decide() {
        assert!(!nearest_accepts_use(&[(2.0, false), (3.0, true)]));
        assert!(nearest_accepts_use(&[(3.0, false), (2.0, true)]));
        assert!(!nearest_accepts_use(&[]));
        assert!(nearest_accepts_use(&[(1.0, true)]));
    }

    #[test]
    fn camera_degrees_convert_to_turn_units() {
        // A full-width drag in landscape turns 180 degrees: 1200 turn units.
        let settings = Settings::default();
        let degrees = camera_delta([1.0, 0.0], 2400, 1080, &settings);
        assert!((degrees[0] - 180.0).abs() < 0.001);
        assert!((f64::from(degrees[0]) / 0.15 - 1200.0).abs() < 0.01);
    }

    #[test]
    fn hotbar_tap_slots_at_gui_scale() {
        // 854x480 GUI: bar spans x 337..517, slots 20 wide, y 458..480.
        assert_eq!(hotbar_slot(854.0, 480.0, [337.0, 470.0]), Some(0));
        assert_eq!(hotbar_slot(854.0, 480.0, [516.0, 470.0]), Some(8));
        assert_eq!(hotbar_slot(854.0, 480.0, [336.0, 470.0]), None);
        assert_eq!(hotbar_slot(854.0, 480.0, [427.0, 457.0]), None);
    }

    #[test]
    fn built_in_buttons_fire_their_labeled_actions() {
        let actions: Vec<_> = TOUCH_BUTTONS.iter().filter_map(|(_, a)| *a).collect();
        assert_eq!(
            actions,
            [
                "key.jump",
                "key.inventory",
                "key.sprint",
                "key.sneak",
                "key.use",
                "key.attack"
            ]
        );
        // Attack and use ride the triggers, not button bits.
        let mut state = PadState::default();
        state.triggers[1] = 1.0;
        assert!(touch_button_down(&state, Button::RightTrigger));
        assert!(!touch_button_down(&state, Button::LeftTrigger));
        state.set(Button::South, true);
        assert!(touch_button_down(&state, Button::South));
    }
}
