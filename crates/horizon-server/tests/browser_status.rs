//! Exercise the example through TLS and WSS against local status-only endpoints.

#[path = "../examples/browser_status/gateway.rs"]
mod gateway;

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gateway::Gateway;
use horizon_platform::protocol::{
    connection::Connection,
    packets::{handshake, status},
};
use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::PrivatePkcs8KeyDer,
};
use serde_json::{Value, json};
use tungstenite::{HandshakeError, Message, client::IntoClientRequest};

struct Browser {
    gateway: Gateway,
    tls: Arc<ClientConfig>,
    listener: TcpListener,
}

impl Browser {
    fn new(entries: &[String]) -> Self {
        let rcgen::CertifiedKey { cert, signing_key } =
            rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let mut roots = RootCertStore::empty();
        roots.add(cert.der().clone()).unwrap();
        let tls = ClientConfig::builder_with_provider(gateway::provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let gateway = Gateway::new(
            cert.der().clone(),
            PrivatePkcs8KeyDer::from(signing_key.serialize_der()).into(),
            entries.iter().cloned(),
        )
        .unwrap();
        Self {
            gateway,
            tls: Arc::new(tls),
            listener: listen(),
        }
    }

    fn exchange<T>(
        &self,
        request: impl FnOnce(SocketAddr, StreamOwned<ClientConnection, TcpStream>) -> T,
    ) -> T {
        thread::scope(|scope| {
            scope.spawn(|| {
                self.gateway
                    .serve(self.listener.accept().unwrap().0)
                    .unwrap();
            });
            let addr = self.listener.local_addr().unwrap();
            let client = ClientConnection::new(self.tls.clone(), addr.ip().into()).unwrap();
            let tcp = TcpStream::connect(addr).unwrap();
            tcp.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            request(addr, StreamOwned::new(client, tcp))
        })
    }

    fn query(&self, command: &str) -> Value {
        self.exchange(|addr, stream| {
            let mut request = format!("wss://{addr}/status")
                .into_client_request()
                .unwrap();
            request
                .headers_mut()
                .insert("origin", format!("https://{addr}").parse().unwrap());
            let (mut socket, _) = tungstenite::client(request, stream).unwrap();
            socket.send(Message::text(command.to_owned())).unwrap();
            serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap()
        })
    }
}

fn listen() -> TcpListener {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap()
}

fn serve_status(listener: TcpListener, online: u32) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut conn = Connection::from_stream(listener.accept().unwrap().0).unwrap();
        conn.reader
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let (id, body) = conn.recv().unwrap();
        let hello = handshake::decode_intention(id, &body, 255).unwrap();
        assert_eq!(hello.intent, handshake::STATUS);
        assert_eq!(hello.host, "127.0.0.1");
        assert_eq!(hello.port, listener.local_addr().unwrap().port());
        let (id, body) = conn.recv().unwrap();
        assert!(matches!(
            status::Serverbound::decode(id, &body).unwrap(),
            status::Serverbound::StatusRequest(_)
        ));
        let reply =
            json!({"description": "local fixture", "players": {"online": online, "max": 8}});
        conn.send(
            &status::Clientbound::StatusResponse(status::StatusResponse {
                json: reply.to_string(),
            })
            .encode(),
        )
        .unwrap();
    })
}

#[test]
fn the_selected_server_supplies_counts_only() {
    let a = listen();
    let b = listen();
    let browser = Browser::new(&[
        format!("a={}", a.local_addr().unwrap().port()),
        format!("b={}", b.local_addr().unwrap().port()),
    ]);
    assert_eq!(browser.query("list"), json!({"servers": ["a", "b"]}));
    let a = serve_status(a, 2);
    let b = serve_status(b, 5);
    assert_eq!(browser.query("status b"), json!({"online": 5, "max": 8}));
    assert_eq!(browser.query("status a"), json!({"online": 2, "max": 8}));
    a.join().unwrap();
    b.join().unwrap();
}

#[test]
fn an_address_cannot_select_an_unlisted_server() {
    let other = listen();
    let browser = Browser::new(&["local=25565".into()]);
    let query = format!("status {}", other.local_addr().unwrap());
    assert_eq!(browser.query(&query), json!({"error": "Unknown server"}));
    other.set_nonblocking(true).unwrap();
    assert_eq!(
        other.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn only_the_local_page_can_upgrade_to_websocket() {
    let browser = Browser::new(&["local=25565".into()]);
    browser.exchange(|addr, stream| {
        let mut request = format!("wss://{addr}/status")
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("origin", "https://example.invalid".parse().unwrap());
        match tungstenite::client(request, stream) {
            Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                assert_eq!(response.status(), 403);
            }
            _ => panic!("expected the gateway to refuse this origin"),
        }
    });
}
