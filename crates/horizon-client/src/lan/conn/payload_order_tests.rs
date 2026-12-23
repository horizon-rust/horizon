//! A player's packets and their mods' payloads reach the game in the order received.
use super::{io_pool::Session, *};
use crate::raw_payloads::test_support;

fn with_id(encoded: Vec<u8>) -> (i32, Vec<u8>) {
    let mut reader = horizon_protocol::buf::Reader::new(&encoded);
    let id = reader.varint().unwrap();
    (
        id,
        encoded[horizon_protocol::buf::varint_size(id)..].to_vec(),
    )
}

/// More payloads than one connection may hand over at once, then a swing: the swing waits behind
/// the last payload, and an export fence is echoed only once both are with the game.
#[test]
fn a_packet_never_overtakes_a_payload_that_waits() {
    test_support::with_peer(|transport| {
        let config = crate::lan::NetConfig {
            announce: false,
            listen: false,
            singleplayer_profile: Some(("Owner".to_owned(), 1)),
            ..crate::lan::NetConfig::loopback(0, "Order".into(), 8)
        };
        let mut lan = crate::lan::Lan::start_with(Arc::new(SyncData::empty()), config).unwrap();
        let mut c = test_play_conn(&lan, 1, 1, None);
        let (sender, sent) = PlayerSender::payload_executor_test_sender(transport.clone());
        c.payload_transport = transport;
        c.payload_sender = sender;
        let receive = |c: &mut PlayConn, packet: play::Serverbound| {
            let (id, body) = with_id(packet.encode());
            assert!(matches!(c.packet(id, body), io_pool::Verdict::Go));
        };
        for n in 0..65 {
            let payload = play::Serverbound::CustomPayload(cfg::CustomPayload {
                channel: test_support::CHANNEL.into(),
                data: vec![n],
            });
            receive(&mut c, payload);
        }
        receive(&mut c, play::Serverbound::Punch(Empty));
        let fence = 7_u64.to_be_bytes().to_vec();
        assert!(matches!(
            c.packet(crate::net::EXPORT_FENCE, fence),
            io_pool::Verdict::Go
        ));
        let polled = |lan: &mut crate::lan::Lan| -> Vec<NetEvent> {
            lan.poll().into_iter().map(|r| r.into_parts().0).collect()
        };
        let first = polled(&mut lan);
        assert_eq!(first.len(), 64);
        assert!(first.iter().all(|e| matches!(e, NetEvent::RawPayload(_))));
        assert!(sent().is_empty(), "the fence waits too");
        // The tick ran them.
        drop(first);
        c.tick(Instant::now());
        assert!(matches!(
            polled(&mut lan).as_slice(),
            [NetEvent::RawPayload(_), NetEvent::Packet(1, packet, _)]
                if matches!(**packet, play::Serverbound::Punch(_))
        ));
        assert_eq!(sent().len(), 1);
    });
}
