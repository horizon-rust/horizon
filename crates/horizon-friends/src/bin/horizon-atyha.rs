//! Opt-in Atyha transport for an already-running integrated LAN world.
use atyha::{
    Config, IceServer,
    rtc::{self, Channel, Peer},
};
use std::{error::Error, io, net::Ipv4Addr, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::JoinSet,
    time::timeout,
};

type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
const CHUNK: usize = 16 * 1024;
// Cap bytes in flight, without making each chunk wait a full network round trip.
const WINDOW: usize = 8;
const DATA: u8 = 1;
const ACK: u8 = 2;
const EOF: u8 = 3;

#[derive(serde::Deserialize)]
struct IceConfig {
    urls: Vec<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    credential: String,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(mode), Some(value), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: horizon-atyha host <LAN-port> | join <invite-code>".into());
    };
    let mut config = Config::new("horizon-friends-bridge-v1");
    config.password = std::env::var("HORIZON_ATYHA_PASSWORD")
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or("set a shared, strong HORIZON_ATYHA_PASSWORD on both players' computers")?;
    config.ice = vec![IceServer::new("stun:stun.cloudflare.com:3478")];
    if let Ok(raw) = std::env::var("HORIZON_ATYHA_ICE") {
        config.ice = serde_json::from_str::<Vec<IceConfig>>(&raw)
            .map_err(|_| "invalid HORIZON_ATYHA_ICE configuration")?
            .into_iter()
            .map(|ice| IceServer {
                urls: ice.urls,
                username: ice.username,
                credential: ice.credential,
            })
            .collect();
    }
    if let Ok(raw) = std::env::var("HORIZON_ATYHA_RELAYS") {
        config.relays = raw.split(',').map(str::trim).map(str::to_owned).collect();
    }
    config.loopback = std::env::var("HORIZON_ATYHA_LOOPBACK").as_deref() == Ok("1");
    match mode.as_str() {
        "host" => host(config, value.parse()?).await,
        "join" => guest(config, &value).await,
        _ => Err("expected host or join".into()),
    }
}

async fn host(config: Config, port: u16) -> Result<()> {
    let mut room = timeout(Duration::from_secs(45), rtc::host(config, |_| Ok(()))).await??;
    println!("Invite code: {}", room.room.code());
    let mut sessions = JoinSet::new();
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => break,
            _ = sessions.join_next(), if !sessions.is_empty() => {},
            peer = room.accept() => match peer {
                Some(Ok(peer)) if sessions.len() < 8 => {
                    sessions.spawn(async move {
                        match TcpStream::connect((Ipv4Addr::LOCALHOST, port)).await {
                            Ok(tcp) => bridge(tcp, peer).await,
                            Err(_) => { let _ = peer.close().await; Err("LAN world unavailable".into()) }
                        }
                    });
                }
                Some(Ok(peer)) => { let _ = peer.close().await; }
                Some(Err(_)) => eprintln!("A guest could not connect over WebRTC."),
                None => break,
            }
        }
    }
    sessions.shutdown().await;
    room.close().await?;
    Ok(())
}

async fn guest(config: Config, code: &str) -> Result<()> {
    let peer = timeout(Duration::from_secs(60), rtc::join(config, code)).await??;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    println!("Join using Direct Connection: {}", listener.local_addr()?);
    let (tcp, _) = timeout(Duration::from_secs(60), listener.accept()).await??;
    drop(listener);
    bridge(tcp, peer).await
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
