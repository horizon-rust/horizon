//! Which release a server speaks, found without holding up the join: a recent
//! status ping's answer (the server list's) is reused, and otherwise the ping
//! runs beside the login connection.

use super::{older_servers_enabled, pinned_older_server, status_exchange};
use horizon_protocol::adapter::ServerVersion;
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, mpsc},
    time::{Duration, Instant},
};

/// How long a status answer is trusted. A wrong one costs a second attempt ([`changed`]).
const REMEMBERED_FOR: Duration = Duration::from_secs(10 * 60);
const PING_TIMEOUT: Duration = Duration::from_secs(5);
/// How long the join waits for the ping once the login socket is open.
const GRACE: Duration = Duration::from_secs(2);

static SEEN: LazyLock<Mutex<HashMap<String, (i32, Instant)>>> = LazyLock::new(Default::default);

/// Keep the protocol number of `address`'s status answer.
pub(super) fn remember(address: &str, status: &serde_json::Value) {
    let protocol = status["version"]["protocol"]
        .as_i64()
        .and_then(|p| i32::try_from(p).ok());
    let mut seen = SEEN.lock().unwrap();
    match protocol {
        Some(protocol) => {
            seen.insert(address.to_owned(), (protocol, Instant::now()));
        }
        None => {
            seen.remove(address);
        }
    }
}

fn recall(address: &str) -> Option<i32> {
    SEEN.lock()
        .unwrap()
        .get(address)
        .filter(|(_, at)| at.elapsed() < REMEMBERED_FOR)
        .map(|(protocol, _)| *protocol)
}

/// The older release `protocol` names, when Horizon can translate it.
fn older(protocol: i32) -> Option<ServerVersion> {
    ServerVersion::from_protocol(protocol).filter(|v| *v != ServerVersion::Current)
}

/// Status only: the ping and pong the server list times are not needed here.
fn ask(address: &str) -> Option<i32> {
    let status = match status_exchange(address, PING_TIMEOUT) {
        Ok((_, status)) => status,
        Err(e) => {
            log::warn!("older_server ping failed for {address}: {e}");
            return None;
        }
    };
    remember(address, &status);
    let protocol = recall(address);
    if protocol.and_then(ServerVersion::from_protocol).is_none() {
        log::warn!("older_server ping for {address} returned no known protocol: {protocol:?}");
    }
    protocol
}

pub(super) enum Lookup {
    /// Pinned, or the feature is off.
    Settled(Option<ServerVersion>),
    Remembered(Option<ServerVersion>),
    Pinging(mpsc::Receiver<Option<i32>>),
}

impl Lookup {
    /// Start finding `address`'s release; call before connecting the login socket.
    pub(super) fn start(address: &str) -> Self {
        if !older_servers_enabled() {
            return Self::Settled(None);
        }
        // Behind a proxy (Velocity) the ping reports the client's own protocol: let the user pin
        // the server's.
        if let Some(pinned) =
            pinned_older_server(std::env::var("HORIZON_SERVER_PROTOCOL").ok().as_deref())
        {
            return Self::Settled(pinned);
        }
        if let Some(protocol) = recall(address) {
            return Self::Remembered(older(protocol));
        }
        let (send, recv) = mpsc::channel();
        let address = address.to_owned();
        // A thread that cannot start drops `send`: the same as a failed ping.
        let _ = std::thread::Builder::new()
            .name("horizon-version-ping".into())
            .spawn(move || {
                let _ = send.send(ask(&address));
            });
        Self::Pinging(recv)
    }

    /// The release to join as, and whether that is a guess worth checking if the login fails.
    pub(super) fn finish(self) -> (Option<ServerVersion>, bool) {
        match self {
            Self::Settled(version) => (version, false),
            Self::Remembered(version) => (version, true),
            Self::Pinging(recv) => match recv.recv_timeout(GRACE).ok().flatten() {
                Some(protocol) => (older(protocol), false),
                None => (None, true),
            },
        }
    }
}

/// A login that used the guess `used` failed: ask the server again. True when it says
/// something else, so the join is worth one more try.
pub(super) fn changed(address: &str, used: Option<ServerVersion>) -> bool {
    SEEN.lock().unwrap().remove(address);
    ask(address).is_some_and(|protocol| older(protocol) != used)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_answer_is_reused_until_it_is_disproved() {
        let status = |p: i32| serde_json::json!({"version": {"protocol": p}});
        let current = horizon_protocol::PROTOCOL_VERSION;
        remember("remembered.invalid", &status(current));
        assert!(matches!(
            Lookup::start("remembered.invalid").finish(),
            (None, true)
        ));
        // The address no longer resolves, so there is nothing new to try.
        assert!(!changed("remembered.invalid", None));
        assert_eq!(recall("remembered.invalid"), None);
    }
}
