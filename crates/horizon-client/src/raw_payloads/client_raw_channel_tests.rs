//! Raw plugin channels on a client joined to a vanilla-shaped server (no Horizon offer, as a
//! Paper server): what the server sends reaches every mod with a client handler in load order,
//! and `minecraft:register` announces exactly the channels the client receives on.
use super::test_support::{RAW_PROXY, RAW_REQUEST, RAW_SECRET, RawClientMod, with_raw_client};
use super::*;
use horizon_protocol::packets::custom_payload::CustomPayload;
use mod_api::ModEntry;

fn clientbound(channel: &str, len: usize) -> CustomPayload {
    CustomPayload {
        channel: channel.into(),
        data: vec![7; len],
    }
}

#[test]
fn a_raw_channel_from_the_server_reaches_every_client_handler_in_load_order() {
    with_raw_client(|transport| {
        assert!(
            !transport.local.has_mod_declarations(),
            "raw channels are never offered"
        );
        let Ok(Classified::Raw(deliveries)) =
            Incoming::classify(&transport, Phase::Play, clientbound(RAW_SECRET, 5))
        else {
            panic!("a raw channel with client handlers is the mods'");
        };
        let mut owners = Vec::new();
        for incoming in &deliveries {
            assert!(incoming.raw);
            assert_eq!(incoming.receiver.thread, mod_api::HandlerThread::Main);
            let Body::Payload(bytes) = &incoming.body else {
                panic!("a message, not work");
            };
            assert_eq!(bytes.0, vec![7; 5]);
            owners.push(incoming.receiver.owner());
        }
        // `voicequiet` declared the channel without a client handler: it only may send on it.
        assert_eq!(owners, ["voicechat", "voicebridge"]);
        // A channel only sent on, and an undeclared one, stay unrelated plugin channels.
        for channel in [RAW_REQUEST, "other:channel"] {
            assert!(matches!(
                Incoming::classify(&transport, Phase::Play, clientbound(channel, 1)),
                Ok(Classified::Other(_))
            ));
        }
    });
}

#[test]
fn minecraft_register_names_the_channels_the_client_receives_on() {
    with_raw_client(|transport| {
        // Sorted and NUL-separated, written out by hand: the send-only channel is not announced.
        assert_eq!(
            registration(&transport.local),
            Some(b"bungeecord:main\0voicechat:secret".to_vec())
        );
    });
    let mods = vec![ModEntry::new(
        "sender",
        Box::new(RawClientMod(vec![(RAW_PROXY.into(), false)])),
    )];
    mod_platform::testing::with_mods(mods.into(), || {
        mod_platform::__private::part_tests::install_parts_fixture(mod_api::__private::mods())
            .unwrap();
        let transport = Transport::capture(Side::Client).unwrap();
        assert!(transport.local.is_raw(RAW_PROXY));
        assert_eq!(
            registration(&transport.local),
            None,
            "a client receiving on no raw channel announces nothing"
        );
    });
}

#[test]
fn announced_channels_stay_within_what_paper_accepts() {
    // Paper ends the connection over a channel past Messenger.MAX_CHANNEL_SIZE (64) or a
    // 129th registered one, so the announcement leaves those out.
    let longest = format!("long:{}", "x".repeat(59));
    let too_long = format!("long:{}", "y".repeat(60));
    assert_eq!((longest.len(), too_long.len()), (64, 65));
    let mut channels = vec![(longest.clone(), true), (too_long.clone(), true)];
    channels.extend((0..130).map(|n| (format!("many:c{n:03}"), true)));
    let mods = vec![ModEntry::new("many", Box::new(RawClientMod(channels)))];
    mod_platform::testing::with_mods(mods.into(), || {
        mod_platform::__private::part_tests::install_parts_fixture(mod_api::__private::mods())
            .unwrap();
        let transport = Transport::capture(Side::Client).unwrap();
        let body = registration(&transport.local).unwrap();
        let announced: Vec<_> = std::str::from_utf8(&body).unwrap().split('\0').collect();
        assert_eq!(announced.len(), 128);
        assert_eq!(announced[0], longest);
        assert!(!announced.contains(&too_long.as_str()));
        assert_eq!(announced[127], "many:c126");
    });
}
