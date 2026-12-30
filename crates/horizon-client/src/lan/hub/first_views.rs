//! A joining player's first view, sent on between the server's ticks.
//!
//! Only the client's answer to a chunk batch is taken here. Whatever a tick would handle before it
//! still comes before it: with anything of that connection waiting, or a mod listening to the
//! answer, it waits for the tick too.

use super::{Guest, Hub, NetEvent, S, World, event_conn};
use crate::{fast_hash::FxHashSet, lan::conn};

/// What has arrived and waits for the next tick.
#[derive(Default)]
struct Waiting {
    /// The connections with an event that waits.
    conns: FxHashSet<u32>,
    /// Of those, the ones whose client says it loaded the level.
    loaded: FxHashSet<u32>,
    /// A raw payload waits: its mod may still act on what follows, whoever sent it.
    raw: bool,
}

impl Waiting {
    fn add(&mut self, event: &NetEvent) {
        self.conns.extend(event_conn(event));
        match event {
            NetEvent::RawPayload(_) => self.raw = true,
            NetEvent::Packet(conn, packet, _) if matches!(**packet, S::PlayerLoaded(_)) => {
                self.loaded.insert(*conn);
            }
            _ => {}
        }
    }

    /// Whether what `conn` sends now is behind something that waits.
    fn holds_back(&self, conn: u32) -> bool {
        self.raw || self.conns.contains(&conn)
    }
}

impl Hub {
    /// Between two ticks: send each player still waiting for the first view its next batch as
    /// soon as the client has taken the last one, not at the next tick. The player only looks at
    /// the loading screen meanwhile. Vanilla's first batch stays in its tick, and whatever else
    /// has arrived waits for the next poll, in order. Whether an answer that can be taken here is
    /// still to come.
    pub fn send_first_views(
        &mut self,
        world: &World,
        streaming: Option<&crate::streaming::Streaming>,
    ) -> bool {
        if !self.has_first_views() {
            return false;
        }
        let mut waiting = Waiting::default();
        for (event, _) in &self.replay {
            waiting.add(event);
        }
        for receipt in self.lan.poll() {
            let (event, credit) = receipt.into_parts();
            if let NetEvent::Packet(conn, packet, bytes) = &event
                && let S::ChunkBatchReceived(p) = &**packet
                && !waiting.holds_back(*conn)
                && !self.hears(packet)
                && let Some(i) = self
                    .guests
                    .find_index_by_conn(*conn, |g| self.sends_first_view(g))
                && self.answers_alone(&self.guests[i])
            {
                self.guests[i].sender.undrained.taken(*bytes);
                self.chunk_batch_received(i, p.chunks_per_tick);
            } else if let Some(conn) = self.away_conn(&event)
                && !waiting.conns.contains(&conn)
            {
                // Straight to their queue, as the poll does: a player back before the next poll finds
                // what waits there behind `replay`.
                self.away_inbox.push(conn, (event, credit));
            } else {
                waiting.add(&event);
                self.replay.push((event, credit));
            }
        }
        // One batch at a time, and none once the client has said it loaded the level.
        let next: Vec<usize> = (0..self.guests.len())
            .filter(|&i| {
                let g = &self.guests[i];
                g.unacknowledged == 0
                    && self.sends_first_view(g)
                    && self.nothing_queued(g)
                    && !waiting.loaded.contains(&g.conn)
            })
            .collect();
        if !next.is_empty() {
            self.update_chunks_in(world, streaming, Some(&next));
        }
        self.guests.iter().any(|g| {
            self.sends_first_view(g) && !waiting.holds_back(g.conn) && self.answers_alone(g)
        })
    }

    /// Whether [`Self::send_first_views`] has anything to do.
    pub fn has_first_views(&self) -> bool {
        self.guests.iter().any(|g| self.sends_first_view(g))
    }

    /// Whether [`Self::send_first_views`] is for `g`. Not once its client has loaded the level: the
    /// player can move. Not for one who is leaving, whose input is dropped. Not for one whose view
    /// takes long either: chunks that never come must not keep the server awake.
    fn sends_first_view(&self, g: &Guest) -> bool {
        const TICKS: u64 = 200;
        g.first_batch_sent
            && g.loading
            && !g.view_sent
            && g.left_reason.is_empty()
            && !g.sender.payload_transport().closed()
            && g.address != conn::MEMORY_ADDRESS
            && self.ticks < g.placed_at + TICKS
            && self.watches(g)
    }

    /// Whether the last tick handled all it had read from `g`'s client.
    fn nothing_queued(&self, g: &Guest) -> bool {
        g.inbox.is_empty()
            && g.unhandled.is_empty()
            && self.heard.as_ref().is_none_or(|held| held.conn != g.conn)
    }

    /// Whether the next answer of `g`'s client is for its only batch on the way, with nothing the last
    /// tick read left before it. With more on the way (a slow link) the answers keep the ticks' pace:
    /// one read right after a tick has sent would find that batch still queued and take the link for
    /// congested (`chunk_is_throttled`), which halves the rate.
    fn answers_alone(&self, g: &Guest) -> bool {
        g.unacknowledged == 1 && self.nothing_queued(g)
    }
}
