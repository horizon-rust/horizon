//! The first view between two ticks (`Hub::send_first_views`): the client's answer to a batch brings
//! the next one, unless a tick would handle something else first.
use super::*;
use horizon_protocol::packets::Empty;

/// A hub whose guest was sent the first batch of a view that takes several.
fn joining() -> (Hub, World) {
    let (mut hub, _rx) = hub_with_a_guest();
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    hub.guests.update(0, |g| {
        g.address = "192.0.2.1:25565".parse().unwrap();
        g.max_unacknowledged = 1;
    });
    let (cx, cz) = hub.guests[0].view_chunk();
    for x in cx - 12..=cx + 12 {
        for z in cz - 12..=cz + 12 {
            let mut chunk = crate::chunk::Chunk::empty(x, z);
            chunk.lit = true;
            world.chunks.insert((x, z), std::sync::Arc::new(chunk));
        }
    }
    hub.ticks = 10;
    assert!(
        !hub.send_first_views(&world, None),
        "the first batch is the tick's"
    );
    assert_eq!(sent(&hub), 0);
    hub.update_chunks_in(&world, None, None);
    assert!(sent(&hub) > 0);
    (hub, world)
}

fn sent(hub: &Hub) -> usize {
    hub.guests[0].sent_chunks.len()
}

fn arrive(hub: &Hub, packet: S) {
    let event = NetEvent::Packet(hub.guests[0].conn, Box::new(packet), 0);
    hub.lan.shared.events.send(event).unwrap();
}

fn taken() -> S {
    S::ChunkBatchReceived(play::ChunkBatchReceived {
        chunks_per_tick: 1.0,
    })
}

#[test]
fn an_answer_brings_the_next_batch_before_the_tick() {
    let (mut hub, world) = joining();
    let first = sent(&hub);
    assert!(hub.send_first_views(&world, None), "an answer is to come");
    assert_eq!(sent(&hub), first, "not taken yet");
    arrive(&hub, taken());
    assert!(hub.send_first_views(&world, None));
    assert!(sent(&hub) > first);
    assert_eq!(hub.guests[0].unacknowledged, 1, "one batch at a time");
    assert!(hub.replay.is_empty());
}

/// A mod that listens to the answer's body alone rules on it before it counts.
#[test]
fn an_answer_a_mod_listens_to_waits_for_the_tick() {
    let (mut hub, world) = joining();
    hub.body_packet_ids = vec![taken().id()];
    let (first, rate) = (sent(&hub), hub.guests[0].chunks_per_tick);
    arrive(&hub, taken());
    assert!(!hub.send_first_views(&world, None), "nothing to wait for");
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
    assert_eq!(hub.guests[0].unacknowledged, 1);
    assert_eq!(hub.guests[0].chunks_per_tick, rate);
    assert_eq!(hub.replay.len(), 1, "for the tick");
}

#[test]
fn an_answer_stays_behind_what_its_client_sent_before_it() {
    let (mut hub, world) = joining();
    let first = sent(&hub);
    arrive(&hub, S::ClientTickEnd(Empty));
    arrive(&hub, taken());
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
    assert!(matches!(
        &hub.replay[..],
        [(NetEvent::Packet(_, before, _), _), (NetEvent::Packet(_, answer, _), _)]
            if matches!(**before, S::ClientTickEnd(_))
                && matches!(**answer, S::ChunkBatchReceived(_))
    ));
}

/// On a slow link several batches are on the way: their answers count at the ticks.
#[test]
fn an_answer_with_another_batch_on_the_way_waits_for_the_tick() {
    let (mut hub, world) = joining();
    hub.guests.update(0, |g| g.unacknowledged = 2);
    let first = sent(&hub);
    arrive(&hub, taken());
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
    assert_eq!(hub.guests[0].unacknowledged, 2);
}

/// Once the client says it loaded the level, the player can move: the rest is the ticks', whether
/// a tick has handled that packet yet or not.
#[test]
fn a_loaded_client_gets_the_rest_at_the_ticks() {
    let (mut hub, world) = joining();
    let first = sent(&hub);
    arrive(&hub, taken());
    arrive(&hub, S::PlayerLoaded(Empty));
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first, "the packet waits");

    let (mut hub, world) = joining();
    hub.guests.update(0, |g| g.loading = false);
    assert!(!hub.has_first_views());
    arrive(&hub, taken());
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
}

/// The same with that packet left in the inbox by the last tick, as behind a raw payload that waits.
#[test]
fn a_client_whose_loaded_packet_is_still_queued_gets_the_rest_at_the_ticks() {
    let (mut hub, world) = joining();
    let first = sent(&hub);
    hub.guests.update(0, |g| {
        g.unacknowledged = 0;
        g.batch_quota = 1.0;
        g.inbox
            .push_back(crate::lan::guest::InboxItem::uncredited(S::PlayerLoaded(
                Empty,
            )));
    });
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
}

#[test]
fn a_leaving_player_is_sent_nothing_between_ticks() {
    let (mut hub, world) = joining();
    let first = sent(&hub);
    hub.guests.update(0, |g| {
        g.unacknowledged = 0;
        g.batch_quota = 1.0;
        g.left_reason = "kicked".to_owned();
    });
    assert!(!hub.send_first_views(&world, None));
    assert_eq!(sent(&hub), first);
}

/// What an away player sends while another one's first view goes out stays behind what waits for
/// their region, also when they are back before the next tick.
#[test]
fn an_away_players_packets_keep_their_order_past_a_first_view() {
    const AWAY: u32 = 99;
    let (mut hub, world) = joining();
    hub.away.insert(AWAY);
    let slot = |slot| {
        let packet = S::SetCarriedItem(play::SetCarriedItem { slot });
        NetEvent::Packet(AWAY, Box::new(packet), 0)
    };
    hub.lan.shared.events.send(slot(1)).unwrap();
    pending_move_tests::with_input_context(|ctx| drop(hub.poll(ctx)));
    hub.lan.shared.events.send(slot(2)).unwrap();
    hub.send_first_views(&world, None);
    hub.release_away_conns(&[AWAY]);
    let order: Vec<_> = hub
        .replay
        .iter()
        .filter_map(|(event, _)| match event {
            NetEvent::Packet(AWAY, packet, _) => match &**packet {
                S::SetCarriedItem(p) => Some(p.slot),
                _ => None,
            },
            _ => None,
        })
        .collect();
    assert_eq!(order, [1, 2]);
}
