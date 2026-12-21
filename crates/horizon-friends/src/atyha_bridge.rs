//! Optional WebRTC transport for the existing loopback LAN connection.
use crate::{
    HostEvent,
    guest::{Loopback, TOKEN_LEN},
};
use atyha::{
    Config, IceServer,
    rtc::{self, Channel, Peer},
};
use std::{
    error::Error,
    io,
    net::Ipv4Addr,
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const CHUNK: usize = 16 * 1024;
const WINDOW: usize = 8;
const DATA: u8 = 1;
const ACK: u8 = 2;
const EOF: u8 = 3;
const PREFIX: &str = "ATYHA-";
// Errors a player reads: translation keys the client looks up.
const INVALID_INVITE: &str = "horizon.friends.atyha_invalid_invite";
const JOIN_FAILED: &str = "horizon.friends.atyha_join_failed";
const NEEDS_STUN: &str = "horizon.friends.atyha_needs_stun";

/// The Atyha SDK replaces an empty ICE server list with a public STUN server,
/// so with STUN turned off Atyha is neither hosted nor joined.
fn check_stun() -> io::Result<()> {
    if crate::stun::servers_from_env().is_empty() {
        return Err(io::Error::other(NEEDS_STUN));
    }
    Ok(())
}

fn config(password: String) -> Config {
    let mut config = Config::new("horizon-friends-bridge-v1");
    config.password = password;
    config.ice = crate::stun::servers_from_env()
        .into_iter()
        .map(|server| IceServer::new(format!("stun:{server}")))
        .collect();
    config
}

fn parse(code: &str) -> Option<(atyha::Code, String)> {
    let (prefix, body) = code.trim().split_at_checked(PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(PREFIX) {
        return None;
    }
    let (room, password) = body.split_at_checked(9)?;
    let password = password.strip_prefix('-')?;
    if password.len() != 32 || !password.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    Some((room.parse().ok()?, password.to_ascii_lowercase()))
}

/// Reserve the prefix even for a mistyped invite, so its secret cannot
/// accidentally be treated as a normal address or written to recent servers.
pub fn has_invite_prefix(code: &str) -> bool {
    code.trim()
        .get(..PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
}

pub fn public_id(code: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let (room, _) = parse(code)?;
    Some(format!(
        "atyha:{:x}",
        Sha256::digest(room.as_str().as_bytes())
    ))
}

fn runtime() -> io::Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
}

/// Room lifetime follows the existing Play with Friends host.
pub struct Host {
    cancel: atyha::CancellationToken,
    events: Receiver<std::result::Result<HostEvent, ()>>,
}

impl Host {
    pub fn start(port: u16) -> io::Result<Self> {
        check_stun()?;
        Self::start_with(port, config)
    }

    fn start_with(port: u16, config: impl FnOnce(String) -> Config) -> io::Result<Self> {
        let mut random = [0u8; 16];
        crate::fill_random(&mut random)?;
        let password: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let config = config(password.clone());
        let cancel = config.cancel.clone();
        let task_cancel = cancel.clone();
        let (send, events) = mpsc::channel();
        let runtime = runtime()?;
        std::thread::Builder::new().name("horizon-atyha-host".into()).spawn(move || {
            let result = runtime.block_on(async {
                let mut room = timeout(Duration::from_secs(35), rtc::host(config, |_| Ok(()))).await??;
                if send.send(Ok(HostEvent::Code(format!("{PREFIX}{}-{password}", room.room.code())))).is_err() {
                    let _ = room.close().await;
                    return Ok::<_, Box<dyn Error + Send + Sync>>(());
                }
                let mut sessions = JoinSet::new();
                loop {
                    tokio::select! {
                        _ = task_cancel.cancelled() => break,
                        _ = sessions.join_next(), if !sessions.is_empty() => {},
                        peer = room.accept(), if sessions.len() < 8 => match peer {
                            Some(Ok(peer)) => {
                                sessions.spawn(async move {
                                    if let Ok(tcp) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                                        let _ = bridge(tcp, peer).await;
                                    } else {
                                        let _ = peer.close().await;
                                    }
                                });
                            }
                            Some(Err(_)) => {},
                            None => return Err(io::Error::other("Atyha room closed").into()),
                        }
                    }
                }
                sessions.shutdown().await;
                let _ = room.close().await;
                Ok(())
            });
            if result.is_err() { let _ = send.send(Err(())); }
        })?;
        Ok(Self { cancel, events })
    }

    pub fn poll(&self) -> Vec<std::result::Result<HostEvent, ()>> {
        self.events.try_iter().collect()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

/// Hand the existing game client a password-protected, one-use loopback port.
pub fn open(code: &str) -> io::Result<Loopback> {
    check_stun()?;
    open_with(code, config)
}

fn open_with(
    code: &str,
    config: impl FnOnce(String) -> Config + Send + 'static,
) -> io::Result<Loopback> {
    let (room, password) = parse(code).ok_or_else(|| io::Error::other(INVALID_INVITE))?;
    let mut token = [0u8; TOKEN_LEN];
    crate::fill_random(&mut token)?;
    let runtime = runtime()?;
    let (send, receive) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("horizon-atyha-guest".into())
        .spawn(move || {
            runtime.block_on(async {
                let Ok(Ok(peer)) = timeout(
                    Duration::from_secs(40),
                    rtc::join(config(password), room.as_str()),
                )
                .await
                else {
                    return;
                };
                let Ok(listener) = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await else {
                    return;
                };
                let Ok(address) = listener.local_addr() else {
                    return;
                };
                if send.send(address.port()).is_err() {
                    let _ = peer.close().await;
                    return;
                }
                drop(send);
                let accepted = timeout(Duration::from_secs(30), async {
                    loop {
                        let (mut socket, _) = listener.accept().await?;
                        let mut supplied = [0u8; TOKEN_LEN];
                        if matches!(
                            timeout(Duration::from_secs(1), socket.read_exact(&mut supplied)).await,
                            Ok(Ok(_))
                        ) && supplied == token
                        {
                            return Ok::<_, io::Error>(socket);
                        }
                    }
                })
                .await;
                drop(listener);
                if let Ok(Ok(socket)) = accepted {
                    let _ = bridge(socket, peer).await;
                } else {
                    let _ = peer.close().await;
                }
            });
        })?;
    let port = receive
        .recv_timeout(Duration::from_secs(41))
        .map_err(|_| io::Error::other(JOIN_FAILED))?;
    Ok(Loopback {
        port,
        token,
        thread,
    })
}

async fn bridge(tcp: TcpStream, mut peer: Peer) -> Result<()> {
    let outcome = relay(tcp, &mut peer).await;
    let _ = peer.close().await;
    outcome
}

async fn relay(mut tcp: TcpStream, peer: &mut Peer) -> Result<()> {
    let mut buffer = vec![0; CHUNK + 1];
    let mut in_flight = 0;
    let mut sent_eof = false;
    let mut got_eof = false;
    loop {
        if sent_eof && got_eof && in_flight == 0 {
            return Ok(());
        }
        tokio::select! {
            read = tcp.read(&mut buffer[1..]), if in_flight < WINDOW && !sent_eof => {
                let size = read?;
                sent_eof = size == 0;
                buffer[0] = if sent_eof { EOF } else { DATA };
                peer.send(Channel::Reliable, buffer[..=size].to_vec()).await?;
                in_flight += 1;
            }
            packet = peer.recv() => {
                let Some(packet) = packet else { return Ok(()); };
                if packet.channel != Channel::Reliable || packet.text {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "unexpected bridge channel").into());
                }
                match packet.data.as_slice() {
                    [ACK] if in_flight > 0 => in_flight -= 1,
                    [DATA, bytes @ ..] if !got_eof && !bytes.is_empty() && bytes.len() <= CHUNK => {
                        tcp.write_all(bytes).await?;
                        peer.send(Channel::Reliable, vec![ACK]).await?;
                    }
                    [EOF] if !got_eof => {
                        got_eof = true;
                        tcp.shutdown().await?;
                        peer.send(Channel::Reliable, vec![ACK]).await?;
                    }
                    _ => return Err(io::Error::new(io::ErrorKind::InvalidData, "invalid bridge frame").into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
