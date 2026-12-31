//! A delayed rider can land on a lift after it has moved again. Keep the piston moves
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
    // The local tick, or the last ping sent before a handoff if that clock was ahead.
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
    /// Age samples by turns with the guest, independent of the two regions' clocks.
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
        // Index only the columns under feet, in short vertical sections. A distant farm
        // costs at most two lookups per move and no storage.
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
        for &(cell @ [x, y, z], state) in moving {
            if let Some(indices) = riders.get(&[x, y >> 3, z]) {
                self.note_lift_at(indices, cell, state);
            }
            if !matches!(state.direction, Direction::Up | Direction::Down) {
                let [dx, _, dz] = state.movement_direction().normal();
                if let Some(indices) = riders.get(&[x - dx, y >> 3, z - dz]) {
                    self.note_lift_at(indices, cell, state);
                }
            }
        }
    }

    fn note_lift_at(&mut self, indices: &[usize], cell: [i32; 3], state: MovingPistonState) {
        let tick = self.ticks;
        for &i in indices {
            if (self.guests[i].position[1] - f64::from(cell[1])).abs() > 8.0 {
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
                // A rider straddling both ends of a slide appears in both columns.
                if lift
                    .samples
                    .back()
                    .is_some_and(|s| s.turn == lift.turn && s.cell == cell)
                {
                    return;
                }
                if lift.samples.len() == MAX_SAMPLES {
                    lift.samples.pop_front();
                }
                // anticheat_ping waits for the new region to pass the last ping
                // before sending another. Its old reply cannot cover this move.
                let last = g.record.as_deref().and_then(|r| r.last_pinged());
                lift.samples.push_back(Sample {
                    tick: tick.max(last.unwrap_or_default()),
                    turn: lift.turn,
                    cell,
                    state,
                });
            });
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
            if heard.map_or(lift.turn - s.turn > lag, |seen| s.tick < seen) {
                continue;
            }
            let [x, y, z] = s.cell;
            let [dx, dy, dz] = [
                at[0] - f64::from(x),
                at[1] - f64::from(y),
                at[2] - f64::from(z),
            ];
            let [mx, _, mz] = s.state.movement_direction().normal();
            let over = |x: f64, z: f64| {
                x + half > 0.0 && x - half < 1.0 && z + half > 0.0 && z - half < 1.0
            };
            if !(-1.0..=2.5).contains(&dy)
                || !(over(dx, dz) || over(dx + f64::from(mx), dz + f64::from(mz)))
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
