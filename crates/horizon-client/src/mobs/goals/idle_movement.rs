//! The idle movement `RunOne` of a brain mob that Horizon runs on goals: a
//! stroll, a walk to what it looks at and a pause, drawn by weight.
use super::*;
use crate::mobs::brain::{Sink, WalkTarget, duration};
use horizon_core::random::LegacyRandom;

/// The spot a stroll picks.
pub type Pick = fn(&mut Mob, &MobWorld) -> Option<[f64; 3]>;

/// One weighted behaviour of the `RunOne`.
#[derive(Clone, Debug)]
pub enum IdleBehaviour {
    /// `RandomStroll.stroll(speed)` or `RandomStroll.fly(speed)`.
    Stroll(f64, Pick),
    /// `StrollToPoi.create(HOME, speed, 2, 100)`.
    StrollToHome(f64),
    /// `StrollAroundPoi.create(HOME, speed, 5)`.
    StrollAroundHome(f64),
    /// A walk to another entity (`SetWalkTargetFromLookTarget`, `InteractWith`).
    Walk(Box<dyn Goal>),
    /// `DoNothing(30, 60)`.
    DoNothing,
}
impl IdleBehaviour {
    /// `RandomStroll.stroll(speed)`: a land spot within 10 by 7.
    pub fn stroll(speed: f64) -> Self {
        Self::Stroll(speed, |m, w| m.land_random_pos(w, 10, 7))
    }
    /// `RandomStroll.fly(speed)`: an air or water spot within 10 by 7.
    pub fn fly(speed: f64) -> Self {
        Self::Stroll(speed, |m, w| {
            let view = m.view_vector();
            m.air_and_water_random_pos(w, 10, 7, -2, view[0], view[2])
        })
    }
}

#[derive(Clone, Debug)]
struct Entry {
    behaviour: IdleBehaviour,
    weight: i32,
    rank: f64,
    /// `nextOkStartTime` of the two strolls about home.
    next_ok: i64,
    /// This is the `Running::Walk`.
    walking: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Running {
    Pause,
    /// To `IdleMovement::walk`.
    Stroll,
    /// The entry that is `walking`.
    Walk,
}

/// `RunOne`: every time the mob has nothing to do, the behaviours are shuffled
/// by weight and the first that may start runs.
///
/// Vanilla's strolls only set `WALK_TARGET`, so the `RunOne` is free again on
/// the next tick and, with a walk target present, falls through to
/// `DoNothing`. The pause that runs when the walk ends holds the next one back.
#[derive(Clone, Debug)]
pub struct IdleMovement {
    entries: Vec<Entry>,
    random: LegacyRandom,
    label: &'static str,
    /// The activities that hold the `RunOne`.
    active: fn(&Mob) -> bool,
    /// The `RunOne` itself wants `WALK_TARGET` absent (`ArmadilloAi`).
    waits_for_walk: bool,
    running: Running,
    /// The entry that `start` sets off with.
    next: Option<usize>,
    pause_until: i64,
    walk: Option<WalkTarget>,
    sink: Sink,
    /// The sink's end time for a `Running::Walk`, which finds its own paths.
    walk_until: i64,
}
impl IdleMovement {
    /// The shuffle has a random of its own (`ShufflingList.random`).
    pub fn new(behaviours: impl IntoIterator<Item = (IdleBehaviour, i32)>) -> Self {
        Self {
            entries: behaviours
                .into_iter()
                .map(|(behaviour, weight)| Entry {
                    behaviour,
                    weight,
                    rank: 0.0,
                    next_ok: 0,
                    walking: false,
                })
                .collect(),
            random: crate::random_source::create(),
            label: "Stroll",
            active: |_| true,
            waits_for_walk: false,
            running: Running::Pause,
            next: None,
            pause_until: -1,
            walk: None,
            sink: Sink::new(150, 250),
            walk_until: 0,
        }
    }
    /// The goal's name, which mods remove it by.
    pub fn named(mut self, label: &'static str) -> Self {
        self.label = label;
        self
    }
    /// Runs only while `active` holds.
    pub fn while_in(mut self, active: fn(&Mob) -> bool) -> Self {
        self.active = active;
        self
    }
    /// The `RunOne`'s entry condition: `WALK_TARGET` absent.
    pub fn waiting_for_walk(mut self) -> Self {
        self.waits_for_walk = true;
        self
    }

    /// `GateBehavior.tryStart` with `SHUFFLED` and `RUN_ONE`: the entry that starts,
    /// unless it is the pause, which only holds the next one back.
    fn run_one(&mut self, m: &mut Mob, cx: &mut Cx) -> Option<usize> {
        for e in &mut self.entries {
            let draw = f64::from(self.random.next_float());
            e.rank = -jmath::pow(draw, f64::from(1.0_f32 / e.weight as f32));
        }
        self.entries.sort_by(|a, b| a.rank.total_cmp(&b.rank));
        let walking = self.running != Running::Pause;
        let i = self
            .entries
            .iter_mut()
            .position(|e| match &mut e.behaviour {
                IdleBehaviour::Stroll(..) => !walking,
                IdleBehaviour::StrollToHome(_) => home_within(m, 100.0).is_some(),
                IdleBehaviour::StrollAroundHome(_) => home_within(m, 5.0).is_some(),
                IdleBehaviour::Walk(goal) => !walking && goal.can_use(m, cx),
                IdleBehaviour::DoNothing => true,
            })?;
        if matches!(self.entries[i].behaviour, IdleBehaviour::DoNothing) {
            let ticks = 30 + cx.level.random().next_int_bound(31).unwrap_or(0);
            self.pause_until = i64::from(m.age) + i64::from(ticks);
            return None;
        }
        Some(i)
    }
    fn set_off(&mut self, i: usize, m: &mut Mob, cx: &mut Cx) {
        let now = cx.w.game_time;
        let entry = &mut self.entries[i];
        match &mut entry.behaviour {
            IdleBehaviour::Stroll(speed, pick) => {
                let to =
                    pick(m, cx.w).map(|at| WalkTarget::new(at.map(jmath::floor_i32), *speed, 0));
                self.walk_to(to, m, cx);
            }
            IdleBehaviour::StrollToHome(speed) => {
                if now > entry.next_ok {
                    entry.next_ok = now + 80;
                    let to = m.extra.home.map(|at| WalkTarget::new(at, *speed, 2));
                    self.walk_to(to, m, cx);
                }
            }
            IdleBehaviour::StrollAroundHome(speed) => {
                if now > entry.next_ok {
                    entry.next_ok = now + 180;
                    let to = m
                        .land_random_pos(cx.w, 8, 6)
                        .map(|at| WalkTarget::new(at.map(jmath::floor_i32), *speed, 1));
                    self.walk_to(to, m, cx);
                }
            }
            IdleBehaviour::Walk(goal) => {
                goal.start(m, cx);
                entry.walking = true;
                self.running = Running::Walk;
                self.walk_until =
                    i64::from(m.age) + i64::from(duration(cx.level.random(), 150, 250));
            }
            IdleBehaviour::DoNothing => {}
        }
    }
    /// Sets `WALK_TARGET`: a stroll that runs turns to it and keeps its timeout.
    fn walk_to(&mut self, to: Option<WalkTarget>, m: &mut Mob, cx: &mut Cx) {
        if self.running == Running::Walk {
            self.stop_walk(m, cx);
        }
        self.walk = to;
        self.sink.tick(m, cx, &mut self.walk);
        if self.walk.is_some() {
            self.running = Running::Stroll;
        }
    }
    /// The walk ends; a pause that began during it goes on.
    fn stop_walk(&mut self, m: &mut Mob, cx: &mut Cx) {
        match std::mem::replace(&mut self.running, Running::Pause) {
            Running::Pause => {}
            Running::Stroll => self.sink.stop(m, &mut self.walk),
            Running::Walk => {
                if let Some(goal) = self.walking_goal() {
                    goal.stop(m, cx);
                }
                for e in &mut self.entries {
                    e.walking = false;
                }
            }
        }
    }
    fn walking_goal(&mut self) -> Option<&mut Box<dyn Goal>> {
        self.entries
            .iter_mut()
            .find_map(|e| match &mut e.behaviour {
                IdleBehaviour::Walk(goal) if e.walking => Some(goal),
                _ => None,
            })
    }
    fn paused(&self, m: &Mob) -> bool {
        i64::from(m.age) <= self.pause_until
    }
}
/// `HOME`, if its centre is closer to the mob than `range`.
fn home_within(m: &Mob, range: f64) -> Option<[i32; 3]> {
    let home = m.extra.home?;
    let center = Vec3::new(
        f64::from(home[0]) + 0.5,
        f64::from(home[1]) + 0.5,
        f64::from(home[2]) + 0.5,
    );
    (m.distance_sqr(center) < range * range).then_some(home)
}
impl Goal for IdleMovement {
    goal_clone!();
    fn name(&self) -> &'static str {
        self.label
    }
    fn flags(&self) -> u8 {
        MOVE
    }
    /// A pause does not hold `MOVE`: a brain leaves the goals that a mod adds alone.
    fn can_use(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        if !(self.active)(m) || self.paused(m) {
            return false;
        }
        self.next = self.run_one(m, cx);
        self.next.is_some()
    }
    fn can_continue(&mut self, m: &mut Mob, cx: &mut Cx) -> bool {
        if !(self.active)(m) {
            return false;
        }
        let walks = match self.running {
            Running::Pause => false,
            Running::Stroll => {
                self.sink.tick(m, cx, &mut self.walk);
                self.walk.is_some()
            }
            Running::Walk => {
                i64::from(m.age) <= self.walk_until
                    && self
                        .walking_goal()
                        .is_some_and(|goal| goal.can_continue(m, cx))
            }
        };
        if !walks {
            self.stop_walk(m, cx);
        }
        walks
    }
    fn start(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let Some(i) = self.next.take() {
            self.set_off(i, m, cx);
        }
    }
    fn tick(&mut self, m: &mut Mob, cx: &mut Cx) {
        if let Some(goal) = self.walking_goal() {
            goal.tick(m, cx);
        }
        if self.running != Running::Pause
            && !self.waits_for_walk
            && !self.paused(m)
            && let Some(i) = self.run_one(m, cx)
        {
            self.set_off(i, m, cx);
        }
    }
    fn stop(&mut self, m: &mut Mob, cx: &mut Cx) {
        self.stop_walk(m, cx);
    }
}

#[cfg(test)]
#[path = "idle_movement_tests.rs"]
mod tests;
