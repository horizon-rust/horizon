//! A decoded packet stays within `buf::MAX_PACKET_HEAP`, the incoming budget both the client and
//! the integrated server charge it against: a small, highly compressible body that claims millions
//! of empty elements is refused at its count, before they are allocated.
use horizon_protocol::buf::{Codec, List, MAX_PACKET_HEAP, Reader, Str, Writer, varint_size};
use horizon_protocol::ids;
use horizon_protocol::packets::{configuration as cfg, play};

/// A VarInt count `n` after `prefix`, then `n` elements of `each` zero bytes (each one an empty
/// element), then `suffix`.
fn counted(prefix: &[u8], n: usize, each: usize, suffix: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.bytes(prefix);
    w.varint(i32::try_from(n).unwrap());
    let mut body = w.data;
    body.resize(body.len() + n * each, 0);
    body.extend_from_slice(suffix);
    body
}

fn over_budget(error: horizon_protocol::Error) -> bool {
    error.to_string().contains("decodes to more than")
}

#[test]
fn known_packs_decode_up_to_the_budget_and_no_further() {
    let id = ids::configuration::clientbound::SELECT_KNOWN_PACKS;
    let most = MAX_PACKET_HEAP / size_of::<cfg::KnownPack>();
    let at = counted(&[], most, 3, &[]);
    match cfg::Clientbound::decode(id, &at).unwrap() {
        cfg::Clientbound::SelectKnownPacks(p) => assert_eq!(p.packs.len(), most),
        other => panic!("{other:?}"),
    }
    let past = counted(&[], most + 1, 3, &[]);
    assert!(cfg::Clientbound::decode(id, &past).is_err_and(over_budget));
    // Refused at the count: not one element was read (and so none allocated).
    let mut r = Reader::new(&past);
    assert!(List::<cfg::KnownPack>::read(&mut r).is_err_and(over_budget));
    assert_eq!(r.position(), varint_size(i32::try_from(most + 1).unwrap()));
}

/// ServerboundSelectKnownPacks.STREAM_CODEC is `ByteBufCodecs.list(64)`; the clientbound list
/// has no count limit.
#[test]
fn serverbound_known_packs_hold_at_most_64() {
    let id = ids::configuration::serverbound::SELECT_KNOWN_PACKS;
    match cfg::Serverbound::decode(id, &counted(&[], 64, 3, &[])).unwrap() {
        cfg::Serverbound::SelectKnownPacks(p) => assert_eq!(p.packs.len(), 64),
        other => panic!("{other:?}"),
    }
    assert!(cfg::Serverbound::decode(id, &counted(&[], 65, 3, &[])).is_err());
    let clientbound = ids::configuration::clientbound::SELECT_KNOWN_PACKS;
    assert!(cfg::Clientbound::decode(clientbound, &counted(&[], 65, 3, &[])).is_ok());
}

/// The largest empty-slot list an 8 MiB frame holds: a container, a state id, the slots, then the
/// carried slot.
#[test]
fn container_content_is_refused_past_the_budget() {
    let id = ids::play::clientbound::CONTAINER_SET_CONTENT;
    match play::Clientbound::decode(id, &counted(&[0, 0], 46, 1, &[0])).unwrap() {
        play::Clientbound::ContainerSetContent(p) => assert_eq!(p.items.len(), 46),
        other => panic!("{other:?}"),
    }
    let flood = counted(&[0, 0], 8_388_600, 1, &[0]);
    assert!(play::Clientbound::decode(id, &flood).is_err_and(over_budget));
}

/// Any player may send ServerboundSetGameRulePacket before its permission is checked.
#[test]
fn game_rules_are_refused_past_the_budget() {
    let id = ids::play::serverbound::SET_GAME_RULE;
    let mut one = Writer::new();
    one.varint(1);
    one.string("minecraft:keep_inventory");
    one.string("true");
    match play::Serverbound::decode(id, &one.data).unwrap() {
        play::Serverbound::SetGameRule(p) => {
            assert_eq!(p.entries[0].name, "minecraft:keep_inventory");
            assert_eq!(p.entries[0].value, "true");
        }
        other => panic!("{other:?}"),
    }
    let flood = counted(&[], 4_194_301, 2, &[]);
    assert!(play::Serverbound::decode(id, &flood).is_err_and(over_budget));
}

/// Nested lists share the packet's budget: two halves that each fit do not fit together.
#[test]
fn nested_lists_share_one_budget() {
    let half = MAX_PACKET_HEAP / (2 * size_of::<String>()) + 1;
    let inner = counted(&[], half, 1, &[]);
    assert_eq!(
        List::<Str>::read(&mut Reader::new(&inner)).unwrap().len(),
        half
    );
    let mut both = vec![2];
    both.extend_from_slice(&inner);
    both.extend_from_slice(&inner);
    assert!(List::<List<Str>>::read(&mut Reader::new(&both)).is_err_and(over_budget));
}

/// A length-prefixed field read with its own reader (a delimited component) charges the packet's
/// budget, not a fresh one.
#[test]
fn a_nested_reader_charges_the_packet_budget() {
    let data = [0u8; 4];
    let mut r = Reader::new(&data);
    r.charge(MAX_PACKET_HEAP).unwrap();
    assert!(r.charge(1).is_err_and(over_budget));

    let mut r = Reader::new(&data);
    r.charge(MAX_PACKET_HEAP - 8).unwrap();
    assert!(
        r.within(2, |inner| inner.charge(16))
            .is_err_and(over_budget)
    );

    let mut r = Reader::new(&data);
    r.charge(MAX_PACKET_HEAP - 8).unwrap();
    r.within(2, |inner| inner.charge(8)).unwrap();
    assert!(r.charge(1).is_err_and(over_budget));
}
