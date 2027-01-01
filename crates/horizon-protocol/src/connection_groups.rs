//! Optional, server-owned connected-texture data. Configuration: query `[0, revision]`,
//! answer `[1, revision]`. Play: replace one resident column's entire sparse table, after
//! the vanilla column or its updates. No pending tables, deltas or client publications.
use crate::buf::{Reader, Writer};
use std::collections::BTreeMap;

pub const CHANNEL: &str = "horizon:connection_groups";
const REVISION: u8 = 1;
pub const QUERY: [u8; 2] = [0, REVISION];
pub const ANSWER: [u8; 2] = [1, REVISION];
pub const MAX_COLUMN: usize = 4096;
/// Across the player's world and all viewed levels on one connection.
pub const MAX_RESIDENT: usize = 262_144;
const HEADER: usize = 1 + 4 + 4;
const ENTRY: usize = 4 + 4 + 8;
pub const MAX_BYTES: usize = HEADER + MAX_COLUMN * ENTRY;

/// `(y << 8 | local_z << 4 | local_x) -> (block state, group)`. Absolute Y so different
/// column padding cannot move a group. The state guards against a predicted replacement.
pub type Groups = BTreeMap<i32, (u32, u64)>;

/// A complete custom payload packet, ready for a batch or a viewed-level run.
pub fn packet((x, z): (i32, i32), groups: &Groups) -> Vec<u8> {
    assert!(groups.len() <= MAX_COLUMN);
    let mut w = Writer::new();
    w.data
        .reserve(HEADER + groups.len() * ENTRY + CHANNEL.len() + 10);
    w.varint(crate::ids::play::clientbound::CUSTOM_PAYLOAD);
    w.string(CHANNEL);
    w.u8(REVISION);
    w.i32(x);
    w.i32(z);
    for (&cell, &(state, group)) in groups {
        w.i32(cell);
        w.u32(state);
        w.i64(group as i64);
    }
    w.data
}

/// Check the cap and fixed record framing before allocating. A repeated or out-of-order
/// cell invalidates the snapshot, never a partial install.
pub fn decode(data: &[u8]) -> Option<((i32, i32), Groups)> {
    if !(HEADER..=MAX_BYTES).contains(&data.len()) || !(data.len() - HEADER).is_multiple_of(ENTRY) {
        return None;
    }
    let mut r = Reader::new(data);
    if r.u8().ok()? != REVISION {
        return None;
    }
    let column = (r.i32().ok()?, r.i32().ok()?);
    let mut groups = Groups::new();
    let mut previous = None;
    while r.remaining() != 0 {
        let cell = r.i32().ok()?;
        if previous.is_some_and(|p| p >= cell) {
            return None;
        }
        previous = Some(cell);
        groups.insert(cell, (r.u32().ok()?, r.i64().ok()? as u64));
    }
    Some((column, groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connection_group_snapshots_are_bounded_and_atomic() {
        let groups: Groups = [((-64 << 8) | 15, (9, 0)), (255, (3, u64::MAX))].into();
        let body = packet((-1, 2), &groups);
        let mut r = Reader::new(&body);
        let id = r.varint().unwrap();
        let crate::packets::play::Clientbound::CustomPayload(p) =
            crate::packets::play::Clientbound::decode(id, r.rest()).unwrap()
        else {
            panic!("expected a group payload");
        };
        assert_eq!(p.channel, CHANNEL);
        assert_eq!(decode(&p.data), Some(((-1, 2), groups)));
        let mut bad = p.data;
        assert!(decode(&bad[..bad.len() - 1]).is_none());
        bad.extend_from_within(HEADER..);
        assert!(decode(&bad).is_none());
        assert!(decode(&vec![0; MAX_BYTES + ENTRY]).is_none());
    }
}
