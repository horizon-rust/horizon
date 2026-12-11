//! `ServerPlayer.die`'s `exceptionallySend` fallback: a death message too
//! long to deliver reaches the dying player as
//! `death.attack.even_more_magic` with the truncated message in a
//! `death.attack.message_too_long` hover, while the broadcast to everyone
//! (the dying player included) keeps the full message.
use crate::game::native_entity_refs::tests::with_game;
use crate::game::native_item_places::tests::open_to_lan;
use horizon_client::lan::{Joined, Out, PlayerSender, guest::Guest};
use horizon_protocol::packets::configuration::ClientInformation;
use horizon_protocol::packets::play::Clientbound as C;
use std::sync::{Arc, atomic::AtomicI32, mpsc};

fn bodies(rx: &mpsc::Receiver<Out>) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    for packet in rx.try_iter() {
        match packet {
            Out::Packet(body) => out.push(body),
            Out::Packets(packets) => out.extend(packets),
            Out::Disconnect(_) => panic!("unexpected disconnect"),
        }
    }
    out
}

fn decode(body: &[u8]) -> Option<C> {
    let mut reader = horizon_protocol::buf::Reader::new(body);
    let id = reader.varint().ok()?;
    C::decode(id, reader.rest()).ok()
}

fn component(tag: &horizon_core::nbt::Tag) -> serde_json::Value {
    horizon_core::json_nbt::tag_to_json(tag).unwrap()
}

#[test]
#[ignore = "daily"]
fn a_too_long_death_message_reaches_the_dying_player_as_even_more_magic_but_broadcasts_in_full() {
    with_game(|game| {
        open_to_lan(game);
        let (tx, rx) = mpsc::channel();
        let name = "A".repeat(300);
        let mut guest = Guest::new(
            Joined {
                conn: 1,
                uuid: 123,
                name: name.clone(),
                properties: Vec::new(),
                info: ClientInformation::new(8),
                brand: String::new(),
                sender: PlayerSender::new(tx, Arc::default()),
                latency: Arc::new(AtomicI32::new(0)),
                address: "127.0.0.1:1".parse().unwrap(),
                expected: false,
            },
            20,
            [0.5, 70.0, 0.5],
            8,
        );
        guest.placed = true;
        guest.loaded = true;
        guest.health = 0.0;
        game.lan.as_mut().unwrap().hub.guests.push(guest);
        game.guest_die(0, 1);

        let mut kill = None;
        let mut chat = None;
        for body in bodies(&rx) {
            match decode(&body) {
                Some(C::PlayerCombatKill(packet)) => kill = Some(packet),
                Some(C::SystemChat(packet)) => chat = Some(packet),
                _ => {}
            }
        }

        let kill = kill.expect("the dying guest gets its kill packet");
        let message = component(&kill.message);
        assert_eq!(message["translate"], "death.attack.even_more_magic");
        let hover = &message["hover_event"]["value"];
        assert_eq!(hover["translate"], "death.attack.message_too_long");
        let stripped = hover["with"][0]["text"].as_str().unwrap();
        let units = stripped.encode_utf16().count();
        assert!(
            (200..=256).contains(&units),
            "the hover holds the message stripped to 256: {units} units"
        );
        assert_eq!(hover["with"][0]["color"], "yellow");
        assert!(
            message["with"][0]["hover_event"]["value"]["id"] == "minecraft:player"
                || message["with"][0]["text"] == name,
            "the display name is the argument: {message}"
        );

        let chat = chat.expect("the death is broadcast in full");
        let broadcast = component(&chat.content);
        let text = horizon_client::text::Text::from(broadcast);
        assert!(
            text.plain().encode_utf16().count() > 256,
            "the broadcast keeps the full message: {} units",
            text.plain().encode_utf16().count()
        );
    });
}
