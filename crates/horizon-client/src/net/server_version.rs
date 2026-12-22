//! Which release a server speaks, found without holding up the join: a recent
//! status ping's answer (the server list's) is reused, and otherwise the ping
//! runs beside the login connection.

use super::{older_server, older_servers_enabled, pinned_older_server, status_exchange};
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
    let mut seen = SEEN.lock().unwrap();
    match protocol_of(status) {
        Some(protocol) => {
            seen.insert(address.to_owned(), (protocol, Instant::now()));
        }
        None => {
            seen.remove(address);
        }
    }
}

/// The release a recent answer named (`Some(None)`: the current one, or an unknown one).
fn remembered(address: &str) -> Option<Option<ServerVersion>> {
    SEEN.lock()
        .unwrap()
        .get(address)
        .filter(|(_, at)| at.elapsed() < REMEMBERED_FOR)
        .map(|(protocol, _)| {
            ServerVersion::from_protocol(*protocol).filter(|v| *v != ServerVersion::Current)
        })
}

fn protocol_of(status: &serde_json::Value) -> Option<i32> {
    status["version"]["protocol"]
        .as_i64()
        .and_then(|p| i32::try_from(p).ok())
}

/// The older release `address` speaks, by a status request (the ping and pong the server list
/// times are not needed here); `None` for the pinned release, an unknown one or no answer.
pub(super) fn ask(address: &str) -> Option<ServerVersion> {
    let status = match status_exchange(address, PING_TIMEOUT) {
        Ok((_, status)) => status,
        Err(e) => {
            log::warn!("older_server ping failed for {address}: {e}");
            return None;
        }
    };
    // Read here, not from the cache: another answer may replace it meanwhile.
    let protocol = protocol_of(&status);
    remember(address, &status);
    let version = protocol.and_then(ServerVersion::from_protocol);
    if version.is_none() {
        log::warn!("older_server ping for {address} returned no known protocol: {protocol:?}");
    }
    version.filter(|v| *v != ServerVersion::Current)
}

pub(super) enum Lookup {
    /// Pinned, or the feature is off.
    Settled(Option<ServerVersion>),
    Remembered(Option<ServerVersion>),
    /// The answer, and whether the server gave one.
    Pinging(mpsc::Receiver<(Option<ServerVersion>, bool)>),
}

impl Lookup {
    /// Start finding `address`'s release; call before connecting the login socket.
    pub(super) fn start(address: &str) -> Self {
        // Behind a proxy (Velocity) the ping reports the client's own protocol: the user can pin
        // the server's.
        let pin = std::env::var("HORIZON_SERVER_PROTOCOL").ok();
        if !older_servers_enabled() || pinned_older_server(pin.as_deref()).is_some() {
            return Self::Settled(older_server(address));
        }
        if let Some(version) = remembered(address) {
            return Self::Remembered(version);
        }
        let (send, recv) = mpsc::channel();
        let address = address.to_owned();
        // A thread that cannot start drops `send`: the same as a failed ping.
        let _ = std::thread::Builder::new()
            .name("horizon-version-ping".into())
            .spawn(move || {
                let version = older_server(&address);
                let _ = send.send((version, remembered(&address).is_some()));
            });
        Self::Pinging(recv)
    }

    /// The release to join as, and whether that is a guess worth checking if the login fails.
    pub(super) fn finish(self) -> (Option<ServerVersion>, bool) {
        match self {
            Self::Settled(version) => (version, false),
            Self::Remembered(version) => (version, true),
            Self::Pinging(recv) => match recv.recv_timeout(GRACE) {
                Ok((version, answered)) => (version, !answered),
                Err(_) => (None, true),
            },
        }
    }
}

/// A login that used the guess `used` failed: ask the server again. The release to try once
/// more, when the server says something else.
pub(super) fn changed(address: &str, used: Option<ServerVersion>) -> Option<Option<ServerVersion>> {
    SEEN.lock().unwrap().remove(address);
    let version = older_server(address);
    (remembered(address).is_some() && version != used).then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remembered_answer_is_reused_until_it_is_disproved() {
        let current = horizon_protocol::PROTOCOL_VERSION;
        remember(
            "remembered.invalid",
            &serde_json::json!({"version": {"protocol": current}}),
        );
        assert_eq!(remembered("remembered.invalid"), Some(None));
        // The address no longer resolves, so there is nothing new to try.
        assert_eq!(changed("remembered.invalid", None), None);
        assert_eq!(remembered("remembered.invalid"), None);
    }
}
