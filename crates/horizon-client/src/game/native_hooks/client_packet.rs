use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// A play packet from the server reached the window's game, decoded,
    /// just before the game handles it (`Connection.genericsFtw` handing it
    /// to `ClientPacketListener`): every packet of the play phase, custom
    /// payloads included, in the order the server sent them. Packets the
    /// network thread handles itself are not heard: keep-alives, bundle
    /// delimiters, resource pack pushes and pops, cookies, server links,
    /// transfers, disconnects, the configuration switch, `minecraft:brand`
    /// and far terrain tiles; neither is the configuration phase.
    /// Read-only: the game handles the packet as it would without the mod.
    /// Client-side, on any server, single player's own included.
    /// Every packet exposes its protocol type id. Custom payloads also expose
    /// their channel and raw bytes; no other decoded fields cross the API.
    pub(in crate::game) fn native_client_packet(&mut self, packet: &ClientPacket) {
        self.fire_client_packet(packet);
    }
}

#[cfg(test)]
mod client_packet_tests {
    use horizon_protocol::packets::{
        configuration::{KeepAlive, Ping},
        play::Clientbound,
    };
    use mod_api::{ClientHost, ClientPacketEvent, ClientPacketSendEvent, Flow, Hooks, ModEntry};
    use mod_platform::testing::with_mods;
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// What the mod heard: whether it was on its way to the server, the packet's type and its
    /// read time.
    type Heard = Arc<Mutex<Vec<(bool, String, Option<u64>)>>>;

    struct Recorder(Heard);
    #[mod_api::__subscriptions]
    impl Hooks for Recorder {
        fn client_packet(&self, _: &mut dyn ClientHost, event: &mut ClientPacketEvent<'_>) {
            self.0.lock().unwrap().push((
                false,
                event.packet.id.to_string(),
                event.packet.received_nanos,
            ));
        }

        fn client_packet_send(
            &self,
            _: &dyn ClientHost,
            event: &mut ClientPacketSendEvent<'_>,
        ) -> Flow {
            self.0.lock().unwrap().push((
                true,
                event.packet.id.to_string(),
                event.packet.received_nanos,
            ));
            Flow::Continue
        }
    }

    /// `ClientPacket::received_nanos`: a play packet read off the connection carries the time
    /// it was read, not the time it is handled; one on its way to the server has none.
    #[test]
    #[ignore = "daily"]
    fn a_read_packet_carries_its_read_time_and_a_sent_one_none() {
        let heard: Heard = Arc::new(Mutex::new(Vec::new()));
        let mods: mod_api::Mods = vec![ModEntry::new(
            "recorder",
            Box::new(Recorder(Arc::clone(&heard))),
        )]
        .into();
        // Restored however the test ends.
        struct Listening;
        impl Drop for Listening {
            fn drop(&mut self) {
                horizon_client::net::TEST_LISTENER.store(false, Ordering::Relaxed);
            }
        }
        horizon_client::net::TEST_LISTENER.store(true, Ordering::Relaxed);
        let _listening = Listening;
        with_mods(mods, || {
            crate::game::native_entity_refs::tests::with_client_game(|game| {
                let (_reader, mut writer) = crate::game::remote::tests::connect_menu_test(game);
                crate::game::remote::tests::spawn_menu_test(game);
                let chunk = crate::game::remote::tests::air_chunk_packet(
                    game.res.facts().air.0 as i32,
                )(0, 0);
                let asked = |heard: &Heard| {
                    heard
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|(_, id, _)| {
                            [
                                "minecraft:ping",
                                "minecraft:pong",
                                "minecraft:level_chunk_with_light",
                            ]
                            .contains(&id.as_str())
                        })
                        .cloned()
                        .collect::<Vec<_>>()
                };
                // Read by the network thread long before the game asks for them. The chunk
                // goes through the decoder, which may hold it over a frame.
                // Each is followed by a keep-alive with an id of this test's own: other tests'
                // connections add to the same record, and the stream is in order, so once that
                // one is read, the packet before it has been too.
                let was_read = |marker: i64| {
                    horizon_client::net::TEST_READS
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|(id, body)| {
                            *id == horizon_protocol::ids::play::clientbound::KEEP_ALIVE
                                && body[..] == marker.to_be_bytes()
                        })
                };
                for (marker, packet) in (0x3192_9000_i64..).zip([
                    Clientbound::Ping(Ping { id: 1 }),
                    chunk,
                    Clientbound::Ping(Ping { id: 2 }),
                ]) {
                    writer.send(&packet.encode()).unwrap();
                    let keep_alive = Clientbound::KeepAlive(KeepAlive { id: marker });
                    writer.send(&keep_alive.encode()).unwrap();
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !was_read(marker) {
                        assert!(Instant::now() < deadline, "the packet was not read");
                        std::thread::yield_now();
                    }
                    std::thread::sleep(Duration::from_millis(300));
                }
                let deadline = Instant::now() + Duration::from_secs(10);
                while asked(&heard).len() < 5 {
                    assert!(Instant::now() < deadline, "heard {:?}", asked(&heard));
                    game.poll_remote().unwrap();
                    std::thread::yield_now();
                }
                let asked = asked(&heard);
                let read: Vec<_> = asked
                    .iter()
                    .filter(|p| !p.0)
                    .map(|p| (p.1.as_str(), p.2.expect("a read packet has its time")))
                    .collect();
                assert_eq!(
                    read.iter().map(|p| p.0).collect::<Vec<_>>(),
                    [
                        "minecraft:ping",
                        "minecraft:level_chunk_with_light",
                        "minecraft:ping"
                    ]
                );
                for pair in read.windows(2) {
                    assert!(
                        pair[1].1 - pair[0].1 >= 250_000_000,
                        "each keeps its own read time: {read:?}"
                    );
                }
                let sent: Vec<_> = asked.iter().filter(|p| p.0).collect();
                assert_eq!(sent.len(), 2, "both pongs");
                assert!(sent.iter().all(|p| p.2.is_none()), "{sent:?}");
            });
        });
    }
}
