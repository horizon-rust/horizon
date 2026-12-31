//! A delayed rider can land on a lift after it has moved again. Keep the vertical moves
//! beneath each rider with the guest, so a region handoff takes just that rider's history.
use super::{
    hub::{Hub, TickCtx},
    solids,
};
use crate::collisions::SceneCollisions;
use horizon_anticheat::Check;
use horizon_core::{LevelName, fast_hash::FxHashMap, geometry::Direction};
use horizon_world::piston_shape::MovingPistonState;
use std::collections::VecDeque;

struct Sample {
    tick: u64,
    turn: u64,
    cell: [i32; 3],
    state: MovingPistonState,
}

pub(super) struct Lift {
    level: LevelName,
    turn: u64,
    samples: VecDeque<Sample>,
}

// A standing rider can straddle four blocks. Bound even continuously moving stacks.
const MAX_SAMPLES: usize = 64;

impl Lift {
    /// Region clocks can differ at handoff. Age samples by turns with the guest,
    /// keeping the original tick for replies to pings sent by the previous region.
    pub(super) fn advance(&mut self) -> bool {
        self.turn += 1;
        while self
            .samples
            .front()
            .is_some_and(|s| self.turn - s.turn > solids::KEPT)
        {
            self.samples.pop_front();
        }
        !self.samples.is_empty()
    }
}

impl Hub {
    pub(super) fn clear_lifts(&mut self) {
        self.guests
            .update_where(|g| g.lift.is_some(), |g| g.lift = None);
    }

    pub(super) fn note_lifts(&mut self, moving: &[([i32; 3], MovingPistonState)]) {
        if moving.is_empty()
            || self.guests.is_empty()
            || !self
                .anticheat
                .as_ref()
                .is_some_and(|ac| ac.config.runs(Check::Ground))
        {
            return;
        }
        let mut vertical = moving
            .iter()
            .filter(|(_, s)| matches!(s.direction, Direction::Up | Direction::Down))
            .peekable();
        if vertical.peek().is_none() {
            return;
        }

        // Index only the columns under feet, in short vertical sections. A distant farm
        // costs one lookup per move and no storage, regardless of how many guests there are.
        let mut riders: FxHashMap<[i32; 3], Vec<usize>> = FxHashMap::default();
        for (i, g) in self.guests.iter().enumerate() {
            if !self.here(g) || g.creative() || g.spectator() || g.fall_flying {
                continue;
            }
            let bounds = g.bounds();
            let (lo, hi) = (bounds.min_position(), bounds.max_position());
            let section = lo.y.floor() as i32 >> 3;
            for x in lo.x.floor() as i32..=hi.x.floor() as i32 {
                for z in lo.z.floor() as i32..=hi.z.floor() as i32 {
                    for y in section - 1..=section + 1 {
                        riders.entry([x, y, z]).or_default().push(i);
                    }
                }
            }
        }
        if riders.is_empty() {
            return;
        }
        let tick = self.ticks;
        for &(cell @ [x, y, z], state) in vertical {
            let Some(indices) = riders.get(&[x, y >> 3, z]) else {
                continue;
            };
            for &i in indices {
                if (self.guests[i].position[1] - f64::from(y)).abs() > 8.0 {
                    continue;
                }
                self.guests.update_nameless(i, |g| {
                    let lift = g.lift.get_or_insert_with(|| {
                        Box::new(Lift {
                            level: g.dimension,
                            turn: 0,
                            samples: VecDeque::new(),
                        })
                    });
                    if lift.level != g.dimension {
                        lift.level = g.dimension;
                        lift.samples.clear();
                    }
                    if lift.samples.len() == MAX_SAMPLES {
                        lift.samples.pop_front();
                    }
                    lift.samples.push_back(Sample {
                        tick,
                        turn: lift.turn,
                        cell,
                        state,
                    });
                });
            }
        }
    }

    pub(super) fn on_lift(&self, i: usize, at: [f64; 3], ctx: &TickCtx) -> bool {
        let g = &self.guests[i];
        let (Some(lift), Some(binding)) = (&g.lift, ctx.collision) else {
            return false;
        };
        if lift.level != g.dimension {
            return false;
        }
        let Some(pistons) = binding.pistons() else {
            return false;
        };
        let heard = g.record.as_deref().and_then(|r| r.seen());
        let lag = solids::round_trip(g.latency.load(std::sync::atomic::Ordering::Relaxed));
        let half = f64::from(g.dimensions().width) / 2.0;
        let mut scene = SceneCollisions {
            world: ctx.world,
            binding,
            subject: None,
        };
        for s in lift.samples.iter().rev() {
            // An outstanding reply from a faster region predates moves in this one.
            let answer = heard.filter(|&t| t <= self.ticks || s.tick > self.ticks);
            if answer.map_or(lift.turn - s.turn > lag, |seen| s.tick < seen) {
                continue;
            }
            let [x, y, z] = s.cell;
            let [dx, dy, dz] = [
                at[0] - f64::from(x),
                at[1] - f64::from(y),
                at[2] - f64::from(z),
            ];
            if dx + half <= 0.0
                || dx - half >= 1.0
                || dz + half <= 0.0
                || dz - half >= 1.0
                || !(-1.0..=2.5).contains(&dy)
            {
                continue;
            }
            // Only positions the block actually reached, including its starting point
            // when the first snapshot is already partway through the move.
            for progress in [s.state.previous_progress, s.state.progress] {
                let state = MovingPistonState {
                    progress,
                    ..s.state
                };
                if pistons
                    .collision_shape(&mut scene, s.cell, state, None)
                    .is_ok_and(|shape| {
                        shape.boxes().iter().any(|b| {
                            let (lo, hi) = (b.min_position(), b.max_position());
                            (dy - hi.y).abs() <= 1.0e-7
                                && dx + half > lo.x
                                && dx - half < hi.x
                                && dz + half > lo.z
                                && dz - half < hi.z
                        })
                    })
                {
                    return true;
                }
            }
        }
        false
    }
}
