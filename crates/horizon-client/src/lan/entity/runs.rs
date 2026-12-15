//! The send pass in two steps (what each entity sends, then what each client is given), and the
//! tick's changes given as ranges of bounded shared chunks (`Body::Run`) instead of a body for
//! each packet: a client tracking consecutive entities is queued one run per chunk it spans,
//! in the entities' order, as it was queued a body for each packet.

use super::*;
use crate::lan::Body;
use crate::lan::body::{Run, RunBuf, RunBuilder, RunMark};
use std::sync::Arc;

/// One entity's encoded sends, retained without borrowing its state between ticks.
#[derive(Default)]
pub(super) struct Made {
    index: usize,
    slot: u32,
    changes: Bodies,
    pairing: Bodies,
    has_pairing: bool,
    synced: bool,
    tracked: bool,
    sees: bool,
    /// Its changes' packet spans in the Horizon and vanilla run builders.
    span: [(RunMark, RunMark); 2],
}

impl Made {
    fn clear(&mut self) {
        self.changes.clear();
        self.pairing.clear();
        self.has_pairing = false;
    }
}

impl Entities {
    /// Whether the tick's changes go out as ranges of shared chunks.
    pub(super) fn send_runs(&self) -> bool {
        #[cfg(test)]
        {
            !self.runs_off
        }
        #[cfg(not(test))]
        {
            true
        }
    }

    /// [`Self::send_two_phase`] on several threads, a body for each packet (the send benchmark).
    #[cfg(test)]
    pub(super) fn send_on_threads(
        &mut self,
        entities: &[&EntityState],
        riding: &Riding,
        viewers: &mut [Viewer],
        active: &[usize],
    ) {
        self.send_two_phase(entities, riding, viewers, active, true, false);
    }

    /// `parallel`: on several threads. `runs`: what a client tracks of the tick's changes is
    /// given as ranges of shared chunks built once for all (`Body::Run`, bounded by
    /// `body::RUN_MAX_BYTES` a chunk), not one body for each packet.
    pub(super) fn send_two_phase(
        &mut self,
        entities: &[&EntityState],
        riding: &Riding,
        viewers: &mut [Viewer],
        active: &[usize],
        parallel: bool,
        runs: bool,
    ) {
        let Self {
            states,
            pairs,
            is_moved,
            synced: synced_ranges,
            flags,
            packets,
            made_scratch,
            needs_scratch,
            ..
        } = self;
        // Encode only what a client is sent, while advancing every active entity's state.
        let any_horizon = viewers.iter().any(|v| v.horizon);
        let any_vanilla = viewers.iter().any(|v| !v.horizon);
        needs_scratch.resize(entities.len(), 0);
        for &index in active {
            let mut needed = 0;
            for viewer in flags.iter() {
                needed |= viewer[index];
                if needed == (SEES | TRACKS) {
                    break;
                }
            }
            needs_scratch[index] = needed;
        }
        if made_scratch.len() < active.len() {
            made_scratch.resize_with(active.len(), Made::default);
        }
        let made = &mut made_scratch[..active.len()];
        for (m, &index) in made.iter_mut().zip(active) {
            m.index = index;
            m.slot = states.slot_of_index(index);
            m.tracked = needs_scratch[index] & TRACKS != 0;
            m.sees = needs_scratch[index] & SEES != 0;
        }
        let (pairs, is_moved, synced_ranges) = (&*pairs, &*is_moved, &*synced_ranges);
        let make = |m: &mut Made, s: &mut ServerEntity, packets: &mut Vec<play::Clientbound>| {
            let e = entities[m.index];
            packets.clear();
            // As in `send_in_order`: paired as it joined, its first changes go out with
            // the pairing; an idle one sends only its leash.
            m.synced = s.added
                && e.kind != "minecraft:player"
                && !s.arrow
                && synced_ranges
                    .iter()
                    .any(|&(after, through)| e.id > after && e.id <= through);
            if !s.added || m.synced {
                if e.idle && !is_moved[m.index] && !e.needs_sync {
                    s.send_leash(e, packets);
                } else {
                    s.send_changes(e, riding, packets);
                }
            }
            s.added = false;
            // Advancing the state above does not require encoding packets nobody receives.
            if m.tracked || (m.sees && m.synced) {
                m.changes.encode(packets);
            }
            if m.sees
                && pairs[m.index]
                && !e.bare
                && let Some(kind) = s.kind
            {
                packets.clear();
                s.pairing(e, kind, riding, packets);
                m.pairing.encode(packets);
                m.has_pairing = true;
            }
        };
        let lanes = crate::parallel::worker_lanes();
        if parallel {
            // Only the parallel path needs disjoint state borrows collected up front.
            let mut work: Vec<_> = states
                .of_indices_mut(active)
                .into_iter()
                .zip(made.iter_mut())
                .collect();
            crate::parallel::par_chunks_mut_on(&mut work, 64, lanes, |part| {
                let mut packets = Vec::new();
                for (s, m) in part {
                    make(m, s, &mut packets);
                }
            });
        } else {
            for m in made.iter_mut() {
                let slot = m.slot;
                make(m, states.at_mut(slot), packets);
            }
            packets.clear();
        }
        // Compact sent entries in order without dropping the other entries' reusable buffers.
        let mut sent = 0;
        for index in 0..made.len() {
            if !made[index].changes.all.is_empty() || made[index].has_pairing {
                made.swap(sent, index);
                sent += 1;
            }
        }
        let made = &mut made[..sent];
        // The tick's changes back to back, once for the clients of Horizon and once for the
        // others, in bounded shared chunks, and where each entity's are (a span's marks).
        let mut builders = (RunBuilder::default(), RunBuilder::default());
        if runs {
            for m in made.iter_mut() {
                let (a, v) = (builders.0.mark(), builders.1.mark());
                if any_horizon {
                    for b in &m.changes.all {
                        builders.0.push(b);
                    }
                }
                if any_vanilla {
                    for b in m.changes.vanilla() {
                        builders.1.push(b);
                    }
                }
                m.span = [(a, builders.0.mark()), (v, builders.1.mark())];
            }
        }
        let buffers = (builders.0.finish(), builders.1.finish());
        let made = &*made;
        let states = &*states;
        let mut clients: Vec<(&mut Viewer, &Vec<u8>)> = viewers.iter_mut().zip(&*flags).collect();
        let phase_two = |part: &mut [(&mut Viewer, &Vec<u8>)]| {
            for (v, flags) in part {
                let out_start = v.out.len();
                for m in made {
                    let f = flags[m.index];
                    if f & TRACKS != 0 {
                        if runs && v.sources.is_none() {
                            let buffers = if v.horizon { &buffers.0 } else { &buffers.1 };
                            let (from, to) = if v.horizon { m.span[0] } else { m.span[1] };
                            for chunk in from.chunk..=to.chunk {
                                let (lo, hi) = (
                                    if chunk == from.chunk { from.packet } else { 0 },
                                    if chunk == to.chunk {
                                        to.packet
                                    } else {
                                        buffers.get(chunk).map_or(0, |b| b.mark())
                                    },
                                );
                                if lo >= hi {
                                    continue;
                                }
                                let Some(buf) = buffers.get(chunk) else {
                                    continue;
                                };
                                let joined = match v.out.last_mut() {
                                    Some(Body::Run(last)) => last.extend(buf, lo, hi),
                                    _ => false,
                                };
                                if !joined {
                                    v.out.push(Run::new(buf, lo, hi).into_body());
                                }
                            }
                        } else {
                            v.out.extend(m.changes.to(v).iter().cloned());
                        }
                    } else if f & SEES != 0 && m.has_pairing {
                        v.out.extend(m.pairing.to(v).iter().cloned());
                        if m.synced {
                            v.out.extend(m.changes.to(v).iter().cloned());
                        }
                        let id = entities[m.index].id;
                        let tracked = &states.at(m.slot).tracked;
                        if v.tracker
                            .seen
                            .insert(id, Arc::clone(tracked))
                            .is_none()
                        {
                            v.tracker.events.push(TrackEvent {
                                start: true,
                                entity: id,
                                tracked: Arc::clone(tracked),
                            });
                        }
                    }
                }
                if runs && v.sources.is_none() {
                    // Only this client's last run into each chunk pays for the whole
                    // chunk; its earlier runs into it pay for their range only, so
                    // scattered tracking is not charged per run. Frames drop in order:
                    // the last run is dropped last, which keeps the chunk charged
                    // while any run into it is queued (see `RunBuf`).
                    let mut paid: Vec<*const RunBuf> = Vec::new();
                    for body in v.out[out_start..].iter_mut().rev() {
                        if let Body::Run(run) = body {
                            let buf = Arc::as_ptr(run.parts().0);
                            if paid.contains(&buf) {
                                run.set_charges_buffer(false);
                            } else {
                                paid.push(buf);
                            }
                        }
                    }
                }
            }
        };
        if parallel {
            crate::parallel::par_chunks_mut_on(&mut clients, 4, lanes, phase_two);
        } else {
            phase_two(&mut clients);
        }
        // Keep the vector capacities, not a tick's encoded bytes or pairing flags.
        for m in made_scratch.iter_mut().take(active.len()) {
            m.clear();
        }
    }
}
