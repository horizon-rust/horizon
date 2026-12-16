#![cfg(feature = "atyha-bridge")]
//! Local signalling, real ICE/DTLS/SCTP peers, and a Minecraft status exchange.
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener as Listener, TcpStream as Stream},
    process::{Child, Command, Stdio},
    time::Duration,
};
use tokio::{net::TcpListener, sync::broadcast, time::timeout};
use tokio_tungstenite::{accept_async, tungstenite::Message};

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(mode: &str, arg: &str, relay: &str) -> (Process, String) {
    let mut child = Process(
        Command::new(env!("CARGO_BIN_EXE_horizon-atyha"))
            .args([mode, arg])
            .env("HORIZON_ATYHA_PASSWORD", "test-only password with spaces")
            .env("HORIZON_ATYHA_RELAYS", relay)
            .env("HORIZON_ATYHA_ICE", "[]")
            .env("HORIZON_ATYHA_LOOPBACK", "1")
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = String::new();
    BufReader::new(child.0.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    (child, ready.trim().split_once(": ").unwrap().1.to_owned())
}

#[tokio::test]
async fn two_guests_exchange_vanilla_status_packets() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = format!("ws://{}", listener.local_addr().unwrap());
    let service = tokio::spawn(async move {
        let (events, _) = broadcast::channel::<Value>(128);
        while let Ok((socket, _)) = listener.accept().await {
            let events = events.clone();
            let mut rx = events.subscribe();
            tokio::spawn(async move {
                let mut ws = accept_async(socket).await.unwrap();
                let req = ws.next().await.unwrap().unwrap();
                let req: Value = serde_json::from_str(req.to_text().unwrap()).unwrap();
                let sub = &req[1];
                let topic = &req[2]["#x"][0];
                ws.send(Message::Text(json!(["EOSE", sub]).to_string().into()))
                    .await
                    .unwrap();
                loop {
                    tokio::select! {
                        Some(Ok(Message::Text(line))) = ws.next() => {
                            let msg: Value = serde_json::from_str(&line).unwrap();
                            if msg[0] == "CLOSE" { break; }
                            assert_eq!(msg[0], "EVENT");
                            let _ = events.send(msg[1].clone());
                        },
                        Ok(event) = rx.recv() => {
                            if event["tags"][0][1] == *topic
                                && ws.send(Message::Text(json!(["EVENT", sub, event]).to_string().into())).await.is_err() {
                                break;
                            }
                        },
                        else => break,
                    }
                }
            });
        }
    });
    let test = tokio::task::spawn_blocking(move || {
        // Minecraft handshake (status) followed by an empty status request.
        let request = [8, 0, 0x83, 0x06, 1, b'x', 99, 221, 1, 1, 0];
        // Status JSON with a larger body to exercise multiple WebRTC chunks and ACKs.
        let body = format!("{{\"description\":\"{}\"}}", "x".repeat(40000));
        fn varint(mut value: usize) -> Vec<u8> {
            let mut bytes = Vec::new();
            loop {
                let byte = (value & 127) as u8;
                value >>= 7;
                bytes.push(if value == 0 { byte } else { byte | 128 });
                if value == 0 {
                    return bytes;
                }
            }
        }
        let mut packet = vec![0];
        packet.extend(varint(body.len()));
        packet.extend_from_slice(body.as_bytes());
        let mut response = varint(packet.len());
        response.extend(packet);

        let world = Listener::bind("127.0.0.1:0").unwrap();
        let port = world.local_addr().unwrap().port();
        let expected = response.clone();
        let world = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut client, _) = world.accept().unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(10)))
                    .unwrap();
                let mut input = [0; 11];
                client.read_exact(&mut input).unwrap();
                assert_eq!(input, request);
                client.write_all(&expected).unwrap();
            }
        });
        let (_host, code) = start("host", &port.to_string(), &relay);
        let mut joins = Vec::new();
        for _ in 0..2 {
            let relay = relay.clone();
            let code = code.clone();
            let response = response.clone();
            joins.push(std::thread::spawn(move || {
                let (_guest, address) = start("join", &code, &relay);
                let mut client = Stream::connect(address).unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(15)))
                    .unwrap();
                client.write_all(&request).unwrap();
                let mut got = vec![0; response.len()];
                client.read_exact(&mut got).unwrap();
                assert_eq!(got, response);
            }));
        }
        for join in joins {
            join.join().unwrap();
        }
        world.join().unwrap();
    });
    timeout(Duration::from_secs(90), test)
        .await
        .unwrap()
        .unwrap();
    service.abort();
}
