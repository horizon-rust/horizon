//! The browser gateway: a WebSocket endpoint that tunnels to the Minecraft servers an owner
//! allowlists in `gateway.toml`. Off unless built with the `browser-gateway` feature and
//! started with `horizon-server gateway`; it never accepts a destination from the client, and refuses
//! a path that names no configured server.
//!
//! A browser's WebSocket carries whole messages, so binary messages are treated as a byte stream:
//! each message's payload is written to the Minecraft server as it arrives (fragments included), and
//! bytes read from the server go back as binary messages. Text messages are refused (Minecraft's
//! protocol is binary), as are unmasked or oversized frames (RFC 6455).

use crate::{
    http::{MAX_OPEN, Slot},
    websocket::{Link, accept_key},
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::AtomicUsize},
    time::{Duration, Instant},
};

/// The allowlist file, in the server folder unless `--config` names another.
pub const FILE: &str = "gateway.toml";
/// How long a browser gets to send its upgrade request.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest upgrade request read, headers included.
const MAX_HANDSHAKE: usize = 8 * 1024;
/// Longer than any Minecraft packet: its frame length is at most 3 VarInt bytes. A message is
/// capped across its fragments too.
const MAX_MESSAGE: usize = 8 * 1024 * 1024;
/// How long dialing a configured server may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a write to a peer that stopped reading may block the tunnel.
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const BUFFER: usize = 32 * 1024;

const CONTINUATION: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

/// `gateway.toml`: where browsers connect and which Minecraft servers they may reach.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Where browsers connect. Loopback unless an operator puts a TLS reverse proxy in front.
    #[serde(default = "loopback")]
    pub listen: SocketAddr,
    /// The Minecraft servers a browser may reach, by the name in its URL path.
    #[serde(default)]
    pub servers: Vec<Destination>,
    /// The web pages that may connect, as their `Origin` header gives them
    /// (`https://play.example.net`). Empty refuses every page: a browser sends
    /// the header with every WebSocket, so any site the operator visits could
    /// otherwise reach the tunnel. Clients that send no `Origin` are not pages.
    #[serde(default)]
    pub origins: Vec<String>,
}

fn loopback() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 8080))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    /// The path a browser asks for (`/survival` reaches `/survival`): ASCII letters, digits,
    /// `-`, `.`, `_` or `~`, and not only dots (a browser normalizes those away).
    pub name: String,
    /// Where that name goes: `host:port`, as a Minecraft client would give it.
    pub address: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| format!("gateway: cannot read {}: {e}", path.display()))?;
        toml::from_str(&text).map_err(|e| format!("gateway: {}: {e}", path.display()))
    }

    /// The allowlist as the addresses dialed for each name, resolved once at startup so a later
    /// DNS change cannot move a connection somewhere the owner did not configure. Every address
    /// is tried in turn, so a server with both IPv6 and IPv4 records still connects.
    pub fn routes(&self) -> Result<BTreeMap<String, Vec<SocketAddr>>, String> {
        if self.servers.is_empty() {
            return Err(format!(
                "gateway: {} lists no servers; add a [[servers]] name and address",
                FILE
            ));
        }
        let mut routes = BTreeMap::new();
        for destination in &self.servers {
            let name = destination.name.trim();
            let url_safe = name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_' | '~'));
            if name.is_empty() || !url_safe || name.chars().all(|c| c == '.') {
                return Err(format!(
                    "gateway: {:?} is not a server name (ASCII letters, digits, '-', '.', '_' or \
                     '~', and not only dots)",
                    destination.name
                ));
            }
            if routes.contains_key(name) {
                return Err(format!("gateway: server name {name:?} is listed twice"));
            }
            let addresses: Vec<SocketAddr> = destination
                .address
                .to_socket_addrs()
                .map_err(|e| format!("gateway: {}: {e}", destination.address))?
                .collect();
            if addresses.is_empty() {
                return Err(format!(
                    "gateway: {} resolves to no address",
                    destination.address
                ));
            }
            routes.insert(name.to_owned(), addresses);
        }
        Ok(routes)
    }
}

/// `horizon-server gateway [--config FILE]`.
pub fn command(dir: &Path, args: &[String]) -> Result<(), String> {
    let mut path = dir.join(FILE);
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--config" => {
                path = PathBuf::from(it.next().ok_or("gateway: --config needs a file")?);
            }
            other => return Err(format!("gateway: unknown option {other}")),
        }
    }
    let config = Config::load(&path)?;
    let routes = config.routes()?;
    serve(config.listen, routes, config.origins)
}

/// Accepts browser connections on `listen` until the process ends.
pub fn serve(
    listen: SocketAddr,
    routes: BTreeMap<String, Vec<SocketAddr>>,
    origins: Vec<String>,
) -> Result<(), String> {
    let listener = TcpListener::bind(listen)
        .map_err(|e| format!("gateway: cannot listen on {listen}: {e}"))?;
    let local = listener.local_addr().map_err(|e| e.to_string())?;
    let names: Vec<&str> = routes.keys().map(String::as_str).collect();
    println!(
        "Browser gateway on ws://{local}/<server> for: {}",
        names.join(", ")
    );
    let mut accept_backoff = Duration::from_millis(50);
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                accept_backoff = Duration::from_millis(50);
                // Past the limit a connection is closed unanswered.
                let Some(slot) = Slot::take(&open, MAX_OPEN) else {
                    continue;
                };
                let (routes, origins) = (routes.clone(), origins.clone());
                std::thread::spawn(move || {
                    let _slot = slot;
                    handle(stream, &routes, &origins);
                });
            }
            Err(e) => {
                // A persistent accept error (EMFILE, for example) must not turn
                // the loop into a tight stderr-flooding spin.
                eprintln!("gateway: accept failed: {e}");
                std::thread::sleep(accept_backoff);
                accept_backoff = (accept_backoff * 2).min(Duration::from_secs(1));
            }
        }
    }
    Ok(())
}

/// The configured name a request path asks for; a query string is not part of the name.
fn route_name(path: &str) -> &str {
    path.trim_start_matches('/')
        .split('?')
        .next()
        .unwrap_or_default()
}

/// Connects to the first resolved address that accepts; later addresses cover
/// a host whose first record is unreachable.
fn connect_any(addresses: &[SocketAddr]) -> io::Result<TcpStream> {
    let mut last = None;
    for address in addresses {
        match TcpStream::connect_timeout(address, CONNECT_TIMEOUT) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidInput, "no addresses to connect to")
    }))
}

fn handle(mut client: TcpStream, routes: &BTreeMap<String, Vec<SocketAddr>>, origins: &[String]) {
    let _ = client.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let request = match read_request(&mut client) {
        Ok(Some(request)) => request,
        Ok(None) => return,
        Err(e) => {
            let _ = refuse(&mut client, 400, "Bad Request", &e.to_string());
            return;
        }
    };
    if let Some(origin) = &request.origin
        && !origins.iter().any(|o| o.eq_ignore_ascii_case(origin))
    {
        let body = format!("the origin {origin} is not in this gateway's origins");
        let _ = refuse(&mut client, 403, "Forbidden", &body);
        return;
    }
    let name = route_name(&request.path);
    let Some(targets) = routes.get(name) else {
        let allowed: Vec<&str> = routes.keys().map(String::as_str).collect();
        let body = if allowed.is_empty() {
            format!("no server named {name:?} is allowed by this gateway")
        } else {
            format!(
                "no server named {name:?} is allowed by this gateway; it serves: {}",
                allowed.join(", ")
            )
        };
        let _ = refuse(&mut client, 403, "Forbidden", &body);
        return;
    };
    let server = match connect_any(targets) {
        Ok(server) => server,
        Err(e) => {
            let _ = refuse(
                &mut client,
                502,
                "Bad Gateway",
                &format!("the configured server {name} is not reachable: {e}"),
            );
            return;
        }
    };
    let _ = client.set_read_timeout(None);
    let _ = client.set_write_timeout(Some(SEND_TIMEOUT));
    let _ = client.set_nodelay(true);
    let _ = server.set_nodelay(true);
    let _ = server.set_write_timeout(Some(SEND_TIMEOUT));
    if upgrade(&mut client, &request.key).is_err() {
        return;
    }
    let Ok(link) = Link::plain(&client) else {
        return;
    };
    let _ = tunnel(&link, server);
}

struct Request {
    path: String,
    key: String,
    origin: Option<String>,
}

/// The upgrade request, None once the browser closed, or why it is not one.
fn read_request(stream: &mut TcpStream) -> io::Result<Option<Request>> {
    let started = Instant::now();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(0) => return Ok(None),
            Ok(_) => {
                head.push(byte[0]);
                if head.len() > MAX_HANDSHAKE {
                    return Err(invalid("the upgrade request is too long"));
                }
                if head.ends_with(b"\r\n\r\n") {
                    break;
                }
                if started.elapsed() > HANDSHAKE_TIMEOUT {
                    return Err(invalid("the upgrade request took too long"));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    let text = String::from_utf8(head).map_err(|_| invalid("the upgrade request is not UTF-8"))?;
    let mut lines = text.split("\r\n");
    let mut parts = lines.next().unwrap_or_default().split_whitespace();
    let (Some("GET"), Some(path), Some("HTTP/1.1"), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(invalid("expected `GET <path> HTTP/1.1`"));
    };
    let mut headers = BTreeMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            return Err(invalid("a header has no ':'"));
        };
        headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
    }
    let has = |name: &str, token: &str| {
        headers.get(name).is_some_and(|value| {
            value
                .split(',')
                .any(|t| t.trim().eq_ignore_ascii_case(token))
        })
    };
    if !has("upgrade", "websocket") {
        return Err(invalid("Upgrade: websocket is missing"));
    }
    if !has("connection", "upgrade") {
        return Err(invalid("Connection: Upgrade is missing"));
    }
    if headers.get("sec-websocket-version").map(String::as_str) != Some("13") {
        return Err(invalid("only WebSocket version 13 is supported"));
    }
    let Some(key) = headers.get("sec-websocket-key") else {
        return Err(invalid("Sec-WebSocket-Key is missing"));
    };
    Ok(Some(Request {
        path: path.to_owned(),
        key: key.clone(),
        origin: headers.get("origin").cloned(),
    }))
}

fn upgrade(stream: &mut TcpStream, key: &str) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\r\n",
        accept_key(key)
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

fn refuse(stream: &mut TcpStream, code: u16, reason: &str, body: &str) -> io::Result<()> {
    let response = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}\n",
        body.len() + 1
    );
    stream.write_all(response.as_bytes())?;
    stream.flush()
}

/// Copies the WebSocket's binary messages to the server and the server's bytes back until either
/// side ends, then closes both.
fn tunnel(link: &Link, server: TcpStream) -> io::Result<()> {
    let mut from_server = server.try_clone()?;
    let mut to_server = server.try_clone()?;
    let closing = Mutex::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut buffer = [0u8; BUFFER];
            loop {
                match from_server.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        if write_unless_closing(link, &closing, BINARY, &buffer[..n]).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            // The browser's close, then end both sides so its reader stops too.
            close(link, &closing, &1000u16.to_be_bytes());
            link.shutdown();
        });
        let ended = pump_client(link, &mut to_server, &closing);
        // Whichever side ended, the server's reader must not stay blocked.
        let _ = server.shutdown(std::net::Shutdown::Both);
        ended
    })
}

/// Whether a Close frame has gone out. After one, RFC 6455 says an endpoint sends no more, so
/// every write to the browser checks this and writes under the same lock.
type Closing = Mutex<bool>;

/// Writes a frame to the browser unless the WebSocket is closing. The check and the write share
/// the lock, so no frame can slip out after a Close.
fn write_unless_closing(
    link: &Link,
    closing: &Closing,
    opcode: u8,
    payload: &[u8],
) -> io::Result<()> {
    let closed = closing.lock().unwrap();
    if *closed {
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "the WebSocket is closing",
        ));
    }
    write_frame(link, opcode, payload)
}

/// Sends a close frame unless the other direction already ended the WebSocket.
fn close(link: &Link, closing: &Closing, code: &[u8]) {
    let mut closed = closing.lock().unwrap();
    if !*closed {
        *closed = true;
        let _ = write_frame(link, CLOSE, code);
    }
}

/// Whether a Close frame's status code may be echoed: the codes RFC 6455 defines, the ones
/// registered since, and the ranges for registered and private use. 1004-1006 and 1015 are
/// reserved and must never appear in a frame.
fn valid_close_code(code: u16) -> bool {
    matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999)
}

/// The browser's frames to the server: binary payloads as they arrive, pings answered, close and
/// text (Minecraft's protocol is binary) ended with a close frame.
fn pump_client(link: &Link, server: &mut TcpStream, closing: &Closing) -> io::Result<()> {
    let mut message = 0usize;
    let mut fragmented = false;
    loop {
        let frame = match read_frame(link) {
            Ok(Some(frame)) => frame,
            Ok(None) => return Ok(()),
            Err(e) => {
                close(link, closing, &1002u16.to_be_bytes());
                return Err(e);
            }
        };
        match frame.opcode {
            BINARY => {
                if fragmented {
                    close(link, closing, &1002u16.to_be_bytes());
                    return Ok(());
                }
                message = frame.payload.len();
                fragmented = !frame.fin;
                server.write_all(&frame.payload)?;
            }
            CONTINUATION => {
                if !fragmented {
                    close(link, closing, &1002u16.to_be_bytes());
                    return Ok(());
                }
                message = message.saturating_add(frame.payload.len());
                if message > MAX_MESSAGE {
                    close(link, closing, &1009u16.to_be_bytes());
                    return Ok(());
                }
                fragmented = !frame.fin;
                server.write_all(&frame.payload)?;
            }
            TEXT => {
                close(link, closing, &1003u16.to_be_bytes());
                return Ok(());
            }
            CLOSE => {
                match frame.payload.as_slice() {
                    [] => close(link, closing, &[]),
                    [_] => close(link, closing, &1002u16.to_be_bytes()),
                    [first, second, ..] => {
                        let code = u16::from_be_bytes([*first, *second]);
                        if valid_close_code(code) {
                            close(link, closing, &code.to_be_bytes());
                        } else {
                            close(link, closing, &1002u16.to_be_bytes());
                        }
                    }
                }
                return Ok(());
            }
            PING => write_unless_closing(link, closing, PONG, &frame.payload)?,
            PONG => {}
            _ => {
                close(link, closing, &1002u16.to_be_bytes());
                return Ok(());
            }
        }
    }
}

struct Frame {
    fin: bool,
    opcode: u8,
    payload: Vec<u8>,
}

/// One masked frame from the browser, None once it closed between frames.
fn read_frame(link: &Link) -> io::Result<Option<Frame>> {
    let mut head = [0u8; 2];
    if !read_exact(link, &mut head)? {
        return Ok(None);
    }
    if head[0] & 0x70 != 0 {
        return Err(invalid("a reserved bit is set"));
    }
    let fin = head[0] & 0x80 != 0;
    let opcode = head[0] & 0x0f;
    if head[1] & 0x80 == 0 {
        return Err(invalid("a browser's frame must be masked"));
    }
    let length = match head[1] & 0x7f {
        126 => {
            let mut length = [0u8; 2];
            read_required(link, &mut length)?;
            usize::from(u16::from_be_bytes(length))
        }
        127 => {
            let mut length = [0u8; 8];
            read_required(link, &mut length)?;
            let length = u64::from_be_bytes(length);
            if length > MAX_MESSAGE as u64 {
                return Err(invalid("the frame is too long"));
            }
            length as usize
        }
        length => usize::from(length),
    };
    if length > MAX_MESSAGE {
        return Err(invalid("the frame is too long"));
    }
    if opcode >= 8 && (!fin || length > 125) {
        return Err(invalid(
            "a control frame must be whole and at most 125 bytes",
        ));
    }
    if opcode > 2 && !matches!(opcode, CLOSE | PING | PONG) {
        return Err(invalid("unknown frame opcode"));
    }
    let mut mask = [0u8; 4];
    read_required(link, &mut mask)?;
    let mut payload = vec![0u8; length];
    read_required(link, &mut payload)?;
    for (i, byte) in payload.iter_mut().enumerate() {
        *byte ^= mask[i % 4];
    }
    Ok(Some(Frame {
        fin,
        opcode,
        payload,
    }))
}

/// Fills `out`, or says false when the browser closed cleanly before the first byte.
fn read_exact(link: &Link, out: &mut [u8]) -> io::Result<bool> {
    let mut filled = 0;
    while filled < out.len() {
        match link.read(&mut out[filled..]) {
            Ok(0) => {
                return if filled == 0 {
                    Ok(false)
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::UnexpectedEof,
                        "the browser closed mid-frame",
                    ))
                };
            }
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn read_required(link: &Link, out: &mut [u8]) -> io::Result<()> {
    if read_exact(link, out)? {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "the browser closed mid-frame",
        ))
    }
}

/// One unmasked frame to the browser, written whole so the two tunnel threads' frames never mix.
fn write_frame(link: &Link, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = Vec::with_capacity(payload.len() + 10);
    frame.push(0x80 | opcode);
    match payload.len() {
        n @ 0..=125 => frame.push(n as u8),
        n @ 126..=0xffff => {
            frame.push(126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            frame.push(127);
            frame.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    frame.extend_from_slice(payload);
    link.write_all(&frame)
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A client's frame: masked, as a browser sends them.
    fn client_frame(fin: bool, opcode: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [7u8, 8, 9, 10];
        let mut frame = vec![if fin { 0x80 } else { 0 } | opcode];
        match payload.len() {
            n @ 0..=125 => frame.push(0x80 | n as u8),
            n @ 126..=0xffff => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend_from_slice(&(n as u64).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, b)| b ^ mask[i % 4]));
        frame
    }

    /// A server's frame: unmasked, at most 125 bytes (what these tests read).
    fn server_frame(stream: &mut TcpStream) -> (u8, Vec<u8>) {
        let mut head = [0u8; 2];
        stream.read_exact(&mut head).unwrap();
        assert_eq!(head[1] & 0x80, 0, "a server's frame is not masked");
        let mut payload = vec![0u8; usize::from(head[1] & 0x7f)];
        stream.read_exact(&mut payload).unwrap();
        (head[0] & 0x0f, payload)
    }

    /// Reads a response's head: through the empty line, without touching frames after it.
    fn response(stream: &mut TcpStream) -> String {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            head.push(byte[0]);
        }
        String::from_utf8(head).unwrap()
    }

    fn connect(addr: SocketAddr, path: &str) -> (TcpStream, String) {
        connect_from(addr, path, "")
    }

    fn connect_from(addr: SocketAddr, path: &str, headers: &str) -> (TcpStream, String) {
        let mut stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: localhost\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n{headers}\r\n"
        )
        .unwrap();
        let head = response(&mut stream);
        (stream, head)
    }

    /// A gateway taking one connection, as `serve` would.
    fn gateway(
        routes: BTreeMap<String, Vec<SocketAddr>>,
    ) -> (SocketAddr, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let thread = std::thread::spawn(move || {
            if let Ok((stream, _)) = listener.accept() {
                handle(stream, &routes, &["https://play.example".to_owned()]);
            }
        });
        (addr, thread)
    }

    #[test]
    fn binary_messages_go_both_ways() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let minecraft = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut hello = [0u8; 5];
            stream.read_exact(&mut hello).unwrap();
            stream.write_all(b"world").unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            hello
        });
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, head) = connect(addr, "/survival");
        assert!(head.starts_with("HTTP/1.1 101 "), "{head}");
        assert!(
            head.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "{head}"
        );
        client
            .write_all(&client_frame(true, BINARY, b"hello"))
            .unwrap();
        assert_eq!(server_frame(&mut client), (BINARY, b"world".to_vec()));
        client
            .write_all(&client_frame(true, CLOSE, &1000u16.to_be_bytes()))
            .unwrap();
        assert_eq!(server_frame(&mut client).0, CLOSE);
        assert_eq!(minecraft.join().unwrap(), *b"hello");
        gateway.join().unwrap();
    }

    #[test]
    fn a_server_outside_the_allowlist_is_refused() {
        let destination = TcpListener::bind("127.0.0.1:0").unwrap();
        destination.set_nonblocking(true).unwrap();
        let target = destination.local_addr().unwrap();
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, head) = connect(addr, "/creative");
        assert!(head.starts_with("HTTP/1.1 403 "), "{head}");
        let mut body = String::new();
        client.read_to_string(&mut body).unwrap();
        assert!(body.contains("survival"), "{body}");
        assert_eq!(
            destination.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        gateway.join().unwrap();
    }

    #[test]
    fn a_page_from_an_unlisted_origin_is_refused() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        for (origin, status) in [
            ("https://evil.example", "HTTP/1.1 403 "),
            ("https://play.example", "HTTP/1.1 101 "),
        ] {
            let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
            let header = format!("Origin: {origin}\r\n");
            let (client, head) = connect_from(addr, "/survival", &header);
            assert!(head.starts_with(status), "{head}");
            drop(client);
            gateway.join().unwrap();
        }
    }

    #[test]
    fn a_fragmented_message_is_forwarded_in_order() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let minecraft = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut hello = [0u8; 5];
            stream.read_exact(&mut hello).unwrap();
            hello
        });
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, _) = connect(addr, "/survival");
        client
            .write_all(&client_frame(false, BINARY, b"hel"))
            .unwrap();
        client
            .write_all(&client_frame(true, CONTINUATION, b"lo"))
            .unwrap();
        client
            .write_all(&client_frame(true, CLOSE, &1000u16.to_be_bytes()))
            .unwrap();
        assert_eq!(minecraft.join().unwrap(), *b"hello");
        gateway.join().unwrap();
    }

    #[test]
    fn text_messages_are_refused() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let minecraft = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            rest
        });
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, _) = connect(addr, "/survival");
        client
            .write_all(&client_frame(true, TEXT, b"not minecraft"))
            .unwrap();
        let (opcode, payload) = server_frame(&mut client);
        assert_eq!(opcode, CLOSE);
        assert_eq!(payload, 1003u16.to_be_bytes());
        assert!(minecraft.join().unwrap().is_empty());
        gateway.join().unwrap();
    }

    #[test]
    fn unmasked_frames_are_refused() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let minecraft = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            rest
        });
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, _) = connect(addr, "/survival");
        client.write_all(&[0x82, 2, b'h', b'i']).unwrap();
        let (opcode, payload) = server_frame(&mut client);
        assert_eq!(opcode, CLOSE);
        assert_eq!(payload, 1002u16.to_be_bytes());
        assert!(minecraft.join().unwrap().is_empty());
        gateway.join().unwrap();
    }

    #[test]
    fn a_one_byte_close_is_refused() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let minecraft = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut rest = Vec::new();
            stream.read_to_end(&mut rest).unwrap();
            rest
        });
        let (addr, gateway) = gateway(BTreeMap::from([("survival".to_owned(), vec![target])]));
        let (mut client, _) = connect(addr, "/survival");
        client.write_all(&client_frame(true, CLOSE, &[3])).unwrap();
        let (opcode, payload) = server_frame(&mut client);
        assert_eq!(opcode, CLOSE);
        assert_eq!(payload, 1002u16.to_be_bytes());
        assert!(minecraft.join().unwrap().is_empty());
        gateway.join().unwrap();
    }

    #[test]
    fn the_allowlist_resolves_configured_names() {
        let config: Config =
            toml::from_str("[[servers]]\nname = \"survival\"\naddress = \"127.0.0.1:25565\"\n")
                .unwrap();
        assert_eq!(config.listen, loopback());
        let routes = config.routes().unwrap();
        assert_eq!(routes.len(), 1);
        assert_eq!(
            routes["survival"],
            vec!["127.0.0.1:25565".parse::<SocketAddr>().unwrap()]
        );
    }

    #[test]
    fn a_query_string_is_not_part_of_the_route_name() {
        assert_eq!(route_name("/survival"), "survival");
        assert_eq!(route_name("/survival?channel=web"), "survival");
        assert_eq!(route_name("/"), "");
    }

    #[test]
    fn a_resolved_server_tries_every_address() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let unused = TcpListener::bind("127.0.0.1:0").unwrap();
        let first = unused.local_addr().unwrap();
        drop(unused);
        let stream = connect_any(&[first, target]).unwrap();
        assert_eq!(stream.peer_addr().unwrap(), target);
    }

    #[test]
    fn a_bad_allowlist_is_refused() {
        for text in [
            "",
            "[[servers]]\nname = \"a\"\naddress = \"127.0.0.1:1\"\n[[servers]]\nname = \"a\"\naddress = \"127.0.0.1:2\"\n",
            "[[servers]]\nname = \"a/b\"\naddress = \"127.0.0.1:1\"\n",
            "[[servers]]\nname = \"a b\"\naddress = \"127.0.0.1:1\"\n",
            "[[servers]]\nname = \"café\"\naddress = \"127.0.0.1:1\"\n",
            "[[servers]]\nname = \"..\"\naddress = \"127.0.0.1:1\"\n",
        ] {
            let config: Config = toml::from_str(text).unwrap();
            assert!(config.routes().is_err(), "{text:?}");
        }
    }
}
