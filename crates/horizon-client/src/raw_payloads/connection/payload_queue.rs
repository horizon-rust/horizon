//! One physical connection's ordered receiving turns, including the main roots in flight.
//!
//! A handler on the network thread runs alone: after everything received before it, before
//! anything received after it. Main roots follow each other into the main queue without waiting,
//! since that queue keeps their order: when each waited for the one before it, a connection got
//! about one a tick through, and a mod that sends one each tick piled them up until the ingress
//! budget refused the next and closed the connection.
use super::Connection;
use crate::raw_payloads::Incoming;
use std::sync::atomic::Ordering;
use std::{
    collections::VecDeque,
    sync::{Arc, Weak},
    time::Duration,
};

#[derive(Default)]
pub(super) struct PayloadQueue {
    pending: VecDeque<Incoming>,
    /// A network handler has the turn.
    network: bool,
    /// The main roots handed over and not finished: the bytes each owns, and their sum. None is
    /// under way while a network handler is, and the other way round.
    main: VecDeque<usize>,
    main_bytes: usize,
    busy: Option<mod_api::PayloadBusy>,
}

/// The main roots one connection may have handed over at once, and the bytes they may own (a
/// single one may own more). The rest wait here, in order, on their own ingress credit: one player
/// cannot fill the main queue all of them share.
pub(in crate::raw_payloads) const MAIN_ROOTS: usize = 64;
pub(in crate::raw_payloads) const MAIN_BYTES: usize = 256 << 10;

/// Finishing or cancelling a root releases the next receiving turn, never invokes it.
pub(in crate::raw_payloads) struct PayloadTurn {
    connection: Weak<Connection>,
    deferred: bool,
}
impl PayloadTurn {
    pub(in crate::raw_payloads) fn busy(&self, holder: &mod_api::PayloadBusy) {
        if let Some(connection) = self.connection.upgrade() {
            connection.payloads.lock().unwrap().busy = Some(holder.clone());
        }
    }
}
impl Drop for PayloadTurn {
    fn drop(&mut self) {
        if let Some(connection) = self.connection.upgrade() {
            let mut queue = connection.payloads.lock().unwrap();
            if queue.network {
                queue.network = false;
            } else if let Some(bytes) = queue.main.pop_front() {
                // They finish in the order they started; cancelled ones all go.
                queue.main_bytes -= bytes;
            }
            if !self.deferred {
                queue.busy = None;
            }
            drop(queue);
            connection.payload_ready.notify_all();
        }
    }
}

impl Connection {
    /// An idle modded connection's maintenance turn only reads this flag.
    pub fn payloads_pending(&self) -> bool {
        self.payload_pending.load(Ordering::Acquire)
    }

    pub(in crate::raw_payloads) fn queue_payload(
        self: &Arc<Self>,
        mut incoming: Incoming,
    ) -> Option<Incoming> {
        let mut queue = self.payloads.lock().unwrap();
        if !queue.pending.is_empty() || !queue.starts(&incoming) {
            queue.pending.push_back(incoming);
            self.payload_pending.store(true, Ordering::Release);
            return None;
        }
        // The normal, uncontended path needs no queue allocation.
        queue.start(self, &mut incoming);
        Some(incoming)
    }

    pub(in crate::raw_payloads) fn next_payload(self: &Arc<Self>) -> Option<Incoming> {
        let mut queue = self.payloads.lock().unwrap();
        if !queue.starts(queue.pending.front()?) {
            return None;
        }
        let mut incoming = queue.pending.pop_front()?;
        self.payload_pending
            .store(!queue.pending.is_empty(), Ordering::Release);
        queue.start(self, &mut incoming);
        Some(incoming)
    }

    pub(in crate::raw_payloads) fn defer_payload(&self, mut incoming: Incoming) {
        let mut turn = incoming.turn.take();
        if let Some(turn) = turn.as_mut() {
            turn.deferred = true;
        }
        let mut queue = self.payloads.lock().unwrap();
        queue.pending.push_front(incoming);
        self.payload_pending.store(true, Ordering::Release);
        drop(queue);
        drop(turn);
    }

    pub(in crate::raw_payloads) fn wait_payloads(&self) -> bool {
        let queue = self.payloads.lock().unwrap();
        if queue.pending.is_empty() && !queue.network && queue.main.is_empty() {
            return false;
        }
        // Busy guest calls do not notify a connection on exit. This bounded
        // wake belongs to its existing receiver, not to a detached retry task.
        drop(
            self.payload_ready
                .wait_timeout(queue, Duration::from_millis(1))
                .unwrap(),
        );
        true
    }

    pub(in crate::raw_payloads) fn busy_holder(&self) -> Option<mod_api::PayloadBusy> {
        self.payloads.lock().unwrap().busy.clone()
    }

    pub(super) fn clear_payloads(&self) {
        let mut queue = self.payloads.lock().unwrap();
        let pending = std::mem::take(&mut queue.pending);
        self.payload_pending.store(false, Ordering::Release);
        queue.busy = None;
        drop(queue);
        self.payload_ready.notify_all();
        // Opaque guest work must never be destroyed under the queue mutex.
        drop(pending);
    }
}

impl PayloadQueue {
    /// Whether a root may start now, everything received before it having started: a main one
    /// behind main ones, a network one only once they have finished.
    fn starts(&self, incoming: &Incoming) -> bool {
        !self.network
            && (self.main.is_empty()
                || (incoming.runs_on_main()
                    && self.main.len() < MAIN_ROOTS
                    && self.main_bytes + incoming.lease.owned_bytes <= MAIN_BYTES))
    }
    fn start(&mut self, connection: &Arc<Connection>, incoming: &mut Incoming) {
        if incoming.runs_on_main() {
            self.main.push_back(incoming.lease.owned_bytes);
            self.main_bytes += incoming.lease.owned_bytes;
        } else {
            self.network = true;
        }
        incoming.turn = Some(PayloadTurn {
            connection: Arc::downgrade(connection),
            deferred: false,
        });
    }
}
