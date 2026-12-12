//! The two component layouts changed in 1.21.6, from ItemAttributeModifiers.Entry.STREAM_CODEC
//! and Equippable.STREAM_CODEC. Raw values stored in a Stack always use the pinned layout.
use super::*;
use crate::Error;

pub(super) fn read(kind: i32, r: &mut Reader) -> Result<Option<Vec<u8>>> {
    if ids::quirks().components_before_1_21_6 {
        rewrite(kind, r, true)
    } else if kind == component::ATTRIBUTE_MODIFIERS && renumbers_attributes(ids::quirks()) {
        attribute_ids(r, true).map(Some)
    } else {
        Ok(None)
    }
}

pub(super) fn write(kind: i32, bytes: &[u8]) -> Option<Vec<u8>> {
    if matches!(ids::active(), Some((ids, ids::Way::Down)) if ids.quirks.components_before_1_21_6) {
        rewrite(kind, &mut Reader::new(bytes), false).ok().flatten()
    } else if kind == component::ATTRIBUTE_MODIFIERS
        && matches!(ids::active(), Some((ids, ids::Way::Down)) if renumbers_attributes(ids.quirks))
    {
        attribute_ids(&mut Reader::new(bytes), false).ok()
    } else {
        None
    }
}

/// Whether the release numbers attributes differently from the pinned registry: 1.21.6 to 1.21.11 and 26.1.x.
/// (Before 1.21.6 the components are rewritten whole, so those releases never reach this.)
fn renumbers_attributes(quirks: ids::Quirks) -> bool {
    quirks.either_holders_and_tag_resistance || quirks.attribute_ids_renumbered
}

/// Attribute modifiers in the pinned layout, each attribute's id renumbered the way the active direction says
/// (read from the 1.21.6 to 1.21.11 releases, which keep the pinned layout but number attributes their own way).
/// Everything after the id is the same on both sides, so it is copied as it is.
fn attribute_ids(r: &mut Reader, up: bool) -> Result<Vec<u8>> {
    let n = r.count(65536)?;
    let mut kept = 0;
    let mut body = Writer::new();
    for _ in 0..n {
        let attribute = ids::attribute(r.varint()?);
        let start = r.position();
        r.string(32767)?;
        r.f64()?;
        r.varint()?;
        r.varint()?;
        match r.varint()? {
            0 | 1 => {}
            2 => {
                r.nbt()?;
            }
            _ => return Err(Error::new("unknown attribute modifier display")),
        }
        if attribute < 0 {
            // An attribute the older client lacks: its id would lie past that client's registry and kick it, so the
            // modifier is left out. A client cannot send one it does not have.
            if up {
                return Err(Error::new("attribute absent from target registry"));
            }
            continue;
        }
        kept += 1;
        body.varint(attribute);
        body.bytes(r.since(start));
    }
    let mut w = Writer::new();
    w.varint(kept);
    w.bytes(&body.data);
    Ok(w.data)
}

fn rewrite(kind: i32, r: &mut Reader, up: bool) -> Result<Option<Vec<u8>>> {
    let mut w = Writer::new();
    match kind {
        16 => {
            let n = r.count(65536)?;
            let mut kept = 0;
            let mut body = Writer::new();
            for _ in 0..n {
                let attribute = r.varint()?;
                let mapped = match ids::active() {
                    Some((ids, ids::Way::Up)) => ids.attribute.up(attribute),
                    Some((ids, ids::Way::Down)) => ids.attribute.down(attribute),
                    None => Some(attribute),
                };
                let mut entry = Writer::new();
                entry.string(&r.string(32767)?);
                entry.f64(r.f64()?);
                entry.varint(r.varint()?);
                entry.varint(r.varint()?);
                if up {
                    entry.varint(0); // Display.Default, added in 1.21.6.
                } else {
                    match r.varint()? {
                        0 | 1 => {}
                        2 => {
                            r.nbt()?;
                        }
                        _ => return Err(Error::new("unknown attribute modifier display")),
                    }
                }
                match mapped {
                    Some(mapped) => {
                        kept += 1;
                        body.varint(mapped);
                        body.bytes(&entry.data);
                    }
                    // An attribute the older client lacks: its id would lie past that client's registry and kick it,
                    // so the modifier is left out. A client cannot send one it does not have.
                    None if !up => {}
                    None => return Err(Error::new("attribute absent from target registry")),
                }
            }
            w.varint(kept);
            w.bytes(&body.data);
        }
        component::EQUIPPABLE => {
            w.varint(r.varint()?);
            sound(r, &mut w)?;
            for _ in 0..2 {
                let present = r.bool()?;
                w.bool(present);
                if present {
                    w.string(&r.string(32767)?);
                }
            }
            let allowed = r.bool()?;
            w.bool(allowed);
            if allowed {
                let n = r.varint()?;
                if n == 0 {
                    w.varint(0);
                    w.string(&r.string(32767)?);
                } else {
                    let count = usize::try_from(n.wrapping_sub(1))
                        .map_err(|_| Error::new("negative holder set size"))?;
                    if count > r.remaining() {
                        return Err(Error::new("holder set past the end"));
                    }
                    let mut entities = Vec::with_capacity(r.initial_capacity(count));
                    for _ in 0..count {
                        Reader::grow_charged(&mut entities, count);
                        entities.push(ids::entity_type(r.varint()?));
                    }
                    let entities: Vec<_> = entities.into_iter().filter(|id| *id >= 0).collect();
                    w.varint(entities.len() as i32 + 1);
                    for entity in entities {
                        w.varint(entity);
                    }
                }
            }
            let before_5 =
                ids::active().is_some_and(|(ids, _)| ids.quirks.components_before_1_21_5);
            for _ in 0..3 {
                w.bool(r.bool()?);
            }
            if up && before_5 {
                w.bool(false);
            } else {
                let interact = r.bool()?;
                if !before_5 {
                    w.bool(interact);
                }
            }
            if up {
                w.bool(false); // Equippable's default canBeSheared.
                w.varint(1448); // Pinned item.shears.snip (1447) as a sound holder.
            } else {
                r.bool()?;
                skip_sound(r)?;
            }
        }
        _ => return Ok(None),
    }
    Ok(Some(w.data))
}

/// A sound holder that isn't written on: read past, whatever the other side has.
fn skip_sound(r: &mut Reader) -> Result<()> {
    if r.varint()? == 0 {
        r.string(32767)?;
        if r.bool()? {
            r.f32()?;
        }
    }
    Ok(())
}

fn sound(r: &mut Reader, w: &mut Writer) -> Result<()> {
    let holder = r.varint()?;
    if holder == 0 {
        w.varint(0);
        w.string(&r.string(32767)?);
        let fixed = r.bool()?;
        w.bool(fixed);
        if fixed {
            w.f32(r.f32()?);
        }
    } else {
        // 0 would say a direct sound follows: an event the other side lacks is refused instead.
        let id = holder
            .checked_sub(1)
            .map(ids::sound_event)
            .filter(|id| *id >= 0)
            .ok_or_else(|| Error::new("equip sound absent from the other side's registry"))?;
        w.varint(id + 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adapter::{ServerVersion, ids::Way};

    #[test]
    fn an_equip_sound_the_other_side_lacks_is_refused_not_written_as_direct() {
        let _down = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Down);
        let missing = (0..4000).find(|&id| ids::sound_event(id) < 0).unwrap();
        let mut w = Writer::new();
        w.varint(missing + 1);
        let mut out = Writer::new();
        assert!(sound(&mut Reader::new(&w.data), &mut out).is_err());
        // A sound it has is written in its id.
        let known = (0..4000).find(|&id| ids::sound_event(id) >= 0).unwrap();
        let mut w = Writer::new();
        w.varint(known + 1);
        let mut out = Writer::new();
        sound(&mut Reader::new(&w.data), &mut out).unwrap();
        assert_eq!(
            Reader::new(&out.data).varint().unwrap(),
            ids::sound_event(known) + 1
        );
    }

    /// From 1.21.6 the pinned layout is kept, but attribute ids are the older release's: attack damage is 3 in
    /// 26.3 and 2 in 1.21.11, where 3 is attack knockback. Only that id changes; the rest is copied both ways.
    #[test]
    fn attribute_ids_are_renumbered_from_1_21_6_and_the_rest_is_copied() {
        // One modifier: attack damage, id "minecraft:test", amount 2.5, add_value, any slot, default display.
        let pinned = bytes(concat!(
            "01",
            "03",
            "0e",
            "6d696e6563726166743a74657374",
            "4004000000000000",
            "000000"
        ));
        let old = bytes(concat!(
            "01",
            "02",
            "0e",
            "6d696e6563726166743a74657374",
            "4004000000000000",
            "000000"
        ));
        {
            let _down = ids::renumbering(ServerVersion::V1_21_11.ids().unwrap(), Way::Down);
            assert_eq!(
                write(component::ATTRIBUTE_MODIFIERS, &pinned),
                Some(old.clone())
            );
        }
        {
            let _up = ids::renumbering(ServerVersion::V1_21_11.ids().unwrap(), Way::Up);
            let read_back = read(component::ATTRIBUTE_MODIFIERS, &mut Reader::new(&old)).unwrap();
            assert_eq!(read_back, Some(pinned));
        }
    }

    /// 26.1 numbers attributes as 1.21.11 does (attack damage 2, pinned 3), so its modifiers are renumbered the same
    /// way both ways. 26.2 has the pinned numbering, so its bytes are left as they are.
    #[test]
    fn attribute_ids_are_renumbered_for_26_1_and_not_for_26_2() {
        // The same one modifier as above: attack damage (pinned 3), id "minecraft:test", amount 2.5, add_value.
        let pinned = bytes(concat!(
            "01",
            "03",
            "0e",
            "6d696e6563726166743a74657374",
            "4004000000000000",
            "000000"
        ));
        let old = bytes(concat!(
            "01",
            "02",
            "0e",
            "6d696e6563726166743a74657374",
            "4004000000000000",
            "000000"
        ));
        {
            let _down = ids::renumbering(ServerVersion::V26_1.ids().unwrap(), Way::Down);
            assert_eq!(
                write(component::ATTRIBUTE_MODIFIERS, &pinned),
                Some(old.clone())
            );
        }
        {
            let _up = ids::renumbering(ServerVersion::V26_1.ids().unwrap(), Way::Up);
            let read_back = read(component::ATTRIBUTE_MODIFIERS, &mut Reader::new(&old)).unwrap();
            assert_eq!(read_back, Some(pinned.clone()));
        }
        {
            let _down = ids::renumbering(ServerVersion::V26_2.ids().unwrap(), Way::Down);
            assert_eq!(write(component::ATTRIBUTE_MODIFIERS, &pinned), None);
        }
    }

    /// An attribute the older client lacks (pinned 0, `air_drag_modifier`, is in no release before 26.2) is left out
    /// of the list, and the modifiers around it keep their renumbered ids; the count shrinks with it.
    #[test]
    fn modifiers_of_attributes_the_client_lacks_are_left_out_from_1_21_6() {
        let entry = |attribute: &str| {
            format!("{attribute}0e6d696e6563726166743a746573744004000000000000000000")
        };
        let pinned = bytes(&format!("02{}{}", entry("00"), entry("03")));
        let old = bytes(&format!("01{}", entry("02")));
        for version in [ServerVersion::V1_21_11, ServerVersion::V26_1] {
            let _down = ids::renumbering(version.ids().unwrap(), Way::Down);
            assert_eq!(
                write(component::ATTRIBUTE_MODIFIERS, &pinned),
                Some(old.clone())
            );
        }
    }

    fn bytes(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    #[test]
    fn vanilla_1_21_5_component_stacks_match_the_pinned_oracle_and_go_back() {
        // Independent ItemStack.OPTIONAL_STREAM_CODEC output from vanilla 1.21.5 and 26.3.
        // Covers multiple modifiers, bare/list/direct-sound equippables and a following damage value.
        for (label, old, pinned) in [
            (
                "attributes",
                "01f80601000d02020b6d696e6563726166743a783ff80000000000000001150b6d696e6563726166743a793fd00000000000000200",
                "01a40801001002030b6d696e6563726166743a783ff80000000000000001001a0b6d696e6563726166743a793fd0000000000000020000",
            ),
            (
                "equip_bare",
                "01f80601001c034700000001010100",
                "01a40801002003470000000101010000a80b",
            ),
            (
                "equip_list",
                "01f80601001c0448010e6d696e6563726166743a676f6c64011a6d696e6563726166743a6d6973632f70756d706b696e626c757201035e900100000001",
                "01a4080100200448010e6d696e6563726166743a676f6c64011a6d696e6563726166743a6d6973632f70756d706b696e626c75720103659a010000000100a80b",
            ),
            (
                "equip_direct",
                "01f80601001c04000e6d696e6563726166743a74657374014080000000000001010100",
                "01a40801002004000e6d696e6563726166743a7465737401408000000000000101010000a80b",
            ),
            (
                "combined",
                "01f80603000d01000b6d696e6563726166743a7a4008000000000000000003111c034700000001010100",
                "01a40803001001010b6d696e6563726166743a7a400800000000000000000003112003470000000101010000a80b",
            ),
            (
                "profile",
                "01f80601003d010b486f72697a6f6e576972650000",
                "01a40801004800010b486f72697a6f6e57697265000000000000",
            ),
            (
                "container",
                "01f80601004206030100000000000002fa020000",
                "01a40801004d0601010300000000000001d903020000",
            ),
        ] {
            let old = bytes(old);
            let pinned = bytes(pinned);
            let mut r = Reader::new(&old);
            let stack = {
                let _up = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Up);
                Slot::read(&mut r).unwrap()
            };
            assert_eq!(r.remaining(), 0, "{label}");
            let mut expected = Slot::read(&mut Reader::new(&pinned)).unwrap();
            let mut actual = stack.clone();
            actual
                .as_mut()
                .unwrap()
                .added
                .sort_by_key(|(kind, _)| *kind);
            expected
                .as_mut()
                .unwrap()
                .added
                .sort_by_key(|(kind, _)| *kind);
            assert_eq!(actual, expected, "{label}");
            let mut w = Writer::new();
            {
                let _down = ids::renumbering(ServerVersion::V1_21_5.ids().unwrap(), Way::Down);
                Slot::write(&stack, &mut w);
            }
            assert_eq!(w.data, old, "{label}");
            // The cached delimited patch must also contain normalized values.
            let mut w = Writer::new();
            DelimitedSlot::write(&stack, &mut w);
            let read_back = DelimitedSlot::read(&mut Reader::new(&w.data)).unwrap();
            assert_eq!(read_back, stack, "{label}");
        }
    }

    /// A modifier naming an attribute the older client lacks is left out (1.21.4 has no air_drag_modifier, pinned 0);
    /// the others are renumbered (attack damage: pinned 3, 2 there) and lose the display VarInt 1.21.6 added.
    #[test]
    fn modifiers_of_attributes_the_client_lacks_are_left_out_before_1_21_6() {
        let entry = "0e6d696e6563726166743a746573744004000000000000";
        let pinned = bytes(&format!("0200{entry}00000003{entry}000000"));
        let expected = bytes(&format!("0102{entry}0000"));
        let _down = ids::renumbering(ServerVersion::V1_21_4.ids().unwrap(), Way::Down);
        assert_eq!(
            write(component::ATTRIBUTE_MODIFIERS, &pinned),
            Some(expected)
        );
    }
}
