//! Raw plugin channels on a client's real network path, against a vanilla-shaped server (no
//! `horizon:payloads` offer, as a Paper server): sends, the join's `minecraft:register`, and a
//! plugin message reaching every client handler. And the socket address a session reached.
use super::*;
use crate::raw_payloads::test_support::{RAW_REQUEST, RAW_SECRET, with_raw_client};
use horizon_protocol::connection::Pipe;
use horizon_world::native_load_context::DataLoadOrigin;
use mod_api::{PayloadBytes, PayloadId, PayloadSendError};

/// A writer already in play over a pipe, with the server's end to read what it sends.
fn play_writer() -> (Arc<Mutex<Option<QueuedWriter>>>, Connection) {
    let (client, server) = Pipe::pair();
    let (_, physical) = Connection::local(client).split();
    let writer = QueuedWriter::new(physical).unwrap();
    let mut server = Connection::local(server);
    server
        .reader
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    writer
        .transition_protocol(horizon_protocol::payload_negotiation::Phase::Play, &[3])
        .unwrap();
    assert_eq!(server.recv().unwrap(), (3, vec![]));
    (Arc::new(Mutex::new(Some(writer))), server)
}

/// The serverbound play custom payload `server` read next.
fn next_custom_payload(server: &mut Connection) -> cfg::CustomPayload {
    let (id, body) = server.recv().unwrap();
    let play::Serverbound::CustomPayload(payload) = play::Serverbound::decode(id, &body).unwrap()
    else {
        panic!("not a custom payload: packet {id}");
    };
    payload
}

#[test]
fn a_client_sends_on_a_raw_channel_to_a_vanilla_server_within_the_serverbound_limit() {
    with_raw_client(|transport| {
        let (writer, mut server) = play_writer();
        let (send, _events) = event_channel();
        let endpoint = crate::raw_payloads::Endpoint::client(
            writer.clone(),
            Arc::new(AtomicBool::new(false)),
            transport.clone(),
            send,
        );
        let epoch = transport.epoch().unwrap();
        // What `ClientHost::has_channel` reads: no negotiation is needed for a raw channel.
        assert!(epoch.sends(RAW_REQUEST));
        let id = PayloadId(RAW_REQUEST.into());
        let body = vec![0, 0, 0, 20];
        endpoint
            .prepare(&epoch, &id, PayloadBytes(body.clone()))
            .unwrap()
            .publish()
            .unwrap();
        let (packet, bytes) = server.recv().unwrap();
        assert_eq!(
            packet,
            horizon_protocol::ids::play::serverbound::CUSTOM_PAYLOAD
        );
        // The channel as a length-prefixed string, then the body with no envelope: by hand.
        let mut expected = vec![24];
        expected.extend_from_slice(b"voicechat:request_secret");
        expected.extend_from_slice(&body);
        assert_eq!(bytes, expected);
        // ServerboundCustomPayloadPacket's limit, as a literal so a changed constant fails here.
        assert!(
            endpoint
                .prepare(&epoch, &id, PayloadBytes(vec![0; 32_767]))
                .is_ok()
        );
        assert_eq!(
            endpoint
                .prepare(&epoch, &id, PayloadBytes(vec![0; 32_768]))
                .err(),
            Some(PayloadSendError::PayloadTooLarge {
                id: id.clone(),
                size: 32_768,
                limit: 32_767,
            })
        );
        let undeclared = PayloadId("other:channel".into());
        assert_eq!(
            endpoint
                .prepare(&epoch, &undeclared, PayloadBytes(vec![1]))
                .err(),
            Some(PayloadSendError::UnknownPayload(undeclared))
        );
        writer.lock().unwrap().take().unwrap().shutdown();
    });
}

fn login_packet() -> play::Clientbound {
    play::Clientbound::Login(play::Login {
        player_id: 1,
        hardcore: false,
        levels: vec!["minecraft:overworld".into()],
        max_players: 20,
        chunk_radius: 8,
        simulation_distance: 8,
        reduced_debug_info: false,
        show_death_screen: true,
        limited_crafting: false,
        spawn: play::SpawnInfo {
            dimension_type: 0,
            dimension: "minecraft:overworld".into(),
            seed: 0,
            game_type: 0,
            previous_game_type: None,
            debug: false,
            flat: false,
            last_death: None,
            portal_cooldown: 0,
            sea_level: 63,
        },
        online_mode: false,
        enforces_secure_chat: false,
    })
}

#[test]
fn a_paper_shaped_server_hears_the_announcement_and_its_message_reaches_every_handler() {
    let root = std::env::temp_dir().join(format!("horizon-net-raw-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("items.json"), "{}").unwrap();
    let data = crate::test_resources::item_data(&root, DataLoadOrigin::ClientPreload).unwrap();
    with_raw_client(|payloads| {
        let (client, server) = Pipe::pair();
        let (mut reader, writer) = Connection::local(client).split();
        let writer = Arc::new(Mutex::new(Some(QueuedWriter::new(writer).unwrap())));
        let (send, events) = event_channel();
        let thread_writer = writer.clone();
        let thread = std::thread::spawn(move || {
            receive_play(
                &mut reader,
                &thread_writer,
                &Arc::new(AtomicBool::new(false)),
                &Arc::new(AtomicU64::new(0)),
                &Language::new(),
                &send,
                &Cookies::default(),
                &crate::lod_net::Inbox::default(),
                &data,
                &Arc::new(Mutex::new(None)),
                &payloads,
            )
        });
        let mut server = Connection::local(server);
        server
            .reader
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        server.send(&login_packet().encode()).unwrap();
        // The join announces the channels the client has handlers for, before anything else.
        let register = next_custom_payload(&mut server);
        assert_eq!(register.channel, "minecraft:register");
        assert_eq!(register.data, b"bungeecord:main\0voicechat:secret");
        let wait = || {
            events
                .recv_timeout_owned(Duration::from_secs(5))
                .unwrap()
                .into_parts()
                .0
        };
        assert!(
            matches!(wait(), Event::Packet(packet) if matches!(*packet, play::Clientbound::Login(_)))
        );
        // Paper's plugin message on the announced channel, no Horizon envelope.
        server
            .send(
                &play::Clientbound::CustomPayload(cfg::CustomPayload {
                    channel: RAW_SECRET.into(),
                    data: vec![9, 9],
                })
                .encode(),
            )
            .unwrap();
        let mut owners = Vec::new();
        for _ in 0..2 {
            // Each delivery holds the connection's receiving turn until the game drops it.
            let Event::RawPayload(incoming) = wait() else {
                panic!("a raw message is the mods'");
            };
            assert!(incoming.raw);
            assert!(
                matches!(&incoming.body, crate::raw_payloads::Body::Payload(bytes) if bytes.0 == [9, 9])
            );
            owners.push(incoming.receiver.owner());
        }
        assert_eq!(owners, ["voicechat", "voicebridge"]);
        writer.lock().unwrap().take().unwrap().shutdown();
        assert!(thread.join().unwrap().is_err());
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_session_reports_the_socket_address_it_reached() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let session = Session::replay("server address");
    assert_eq!(session.server_address(), None, "no socket yet");
    let (_, writer) = Connection::connect("127.0.0.1", address.port(), Duration::from_secs(5))
        .unwrap()
        .split();
    *session.writer.lock().unwrap() = Some(QueuedWriter::new(writer).unwrap());
    let _accepted = listener.accept().unwrap();
    assert_eq!(session.server_address(), Some(address));
    // The integrated server's in-memory connection has no network address.
    let (client, _server) = Pipe::pair();
    let (_, writer) = Connection::local(client).split();
    *session.writer.lock().unwrap() = Some(QueuedWriter::new(writer).unwrap());
    assert_eq!(session.server_address(), None);
}
