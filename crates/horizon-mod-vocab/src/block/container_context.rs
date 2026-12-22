//! A main item place with ordered overflow places, and a constant form
//! (Fabric's `ContainerItemContext`): inserts walk main then overflow in
//! declaration order and refuse what is left, never dropping it in the
//! world; reads, extracts, and exchanges act on the main place only.
//!
//! Insert never spills to other slots or the inventory and never drops or spawns in the world.
use crate::{ItemPlace, ItemResource, ItemStack, ServerHost, Transaction, HostTransaction};

/// A main item place with ordered overflow places, or a constant stack, as
/// Fabric's `ContainerItemContext`.
// no wire: a mod-side composition of places; the places themselves cross the wire, the context never does.
// exhaustive: its fields are private, so mods cannot build or destructure it
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerContext {
    main: ContainerMain,
    overflow: Vec<ItemPlace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ContainerMain {
    Place(ItemPlace),
    Constant(ItemStack),
}

impl ContainerContext {
    /// A context whose main place is `main` and whose inserts overflow into
    /// `overflow` in declaration order.
    pub fn new(main: ItemPlace, overflow: Vec<ItemPlace>) -> Self {
        Self {
            main: ContainerMain::Place(main),
            overflow,
        }
    }

    /// A context with no writable main place: `stack()` reads it back, insert
    /// skips main and goes to `overflow`, and extract and exchange answer 0.
    pub fn constant(stack: ItemStack, overflow: Vec<ItemPlace>) -> Self {
        Self {
            main: ContainerMain::Constant(stack),
            overflow,
        }
    }

    /// The main place's stack, or a clone of the constant stack. Overflow is
    /// never read.
    pub fn stack(&self, host: &mut dyn ServerHost) -> Option<ItemStack> {
        match &self.main {
            ContainerMain::Place(place) => place.stack(host),
            ContainerMain::Constant(stack) => Some(stack.clone()),
        }
    }

    /// Insert offers the main place first (skipped for a constant place), then each overflow
    /// place in declaration order, offering each only what that place itself takes. The returned
    /// total is what was accepted; leftover is refused. Nothing spills to other slots or the
    /// inventory and nothing drops or spawns in the world.
    ///
    /// Handler places take into that slot only, whether wrapped in `Strict` or not. Player, cursor,
    /// item entity, equipment, and scratch places are capped to the room in that one place.
    /// `Strict`, `OneByOne`, and `InfiniteMaterials` wrappers delegate to the inner place for
    /// insert; `InfiniteMaterials` takes nothing whole and gives no copy. A `Mod` provider place
    /// and a creative player's hand refuse context inserts, so the walk moves to the next overflow
    /// place.
    pub fn insert(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        self.walk_insert(resource, amount, |place, resource, left| {
            place.insert_no_spill(host, tx, resource, left)
        })
    }

    /// Walks main then overflow, clamping each step to the remaining amount so
    /// a place answering more than offered cannot inflate the total or
    /// overflow the arithmetic.
    fn walk_insert(
        &self,
        resource: &ItemResource,
        amount: u32,
        mut put: impl FnMut(&ItemPlace, &ItemResource, u32) -> u32,
    ) -> u32 {
        let mut remaining = amount;
        let mut accepted: u32 = 0;
        let mut step = |place: &ItemPlace, remaining: &mut u32| {
            if *remaining == 0 {
                return;
            }
            let went = put(place, resource, *remaining).min(*remaining);
            accepted = accepted.saturating_add(went);
            *remaining = remaining.saturating_sub(went);
        };
        if let ContainerMain::Place(main) = &self.main {
            step(main, &mut remaining);
        }
        for place in &self.overflow {
            step(place, &mut remaining);
            if remaining == 0 {
                break;
            }
        }
        accepted
    }

    /// Extracts up to `amount` of `resource` from the main place only. A
    /// constant context answers 0; overflow is untouched.
    pub fn extract(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        match &self.main {
            ContainerMain::Place(place) => place.extract(host, tx, resource, amount),
            ContainerMain::Constant(_) => 0,
        }
    }

    /// Exchanges `amount` of the main stack for `resource` on the main place only.
    /// A constant container answers `0` and consumes nothing.
    /// Overflow is untouched.
    /// If the new resource would spill out of the main place (a `PlayerSlot`
    /// still holding old stock), the exchange is refused and answers `0` with
    /// nothing consumed. It never spills to inventory or drops.
    pub fn exchange(
        &self,
        host: &mut dyn ServerHost,
        tx: &Transaction,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let _ = tx;
        if amount == 0 {
            return 0;
        }
        match &self.main {
            ContainerMain::Constant(_) => 0,
            ContainerMain::Place(place) => {
                let done = host.transaction(|host, tx| {
                    let old = place.resource(host).ok_or(())?;
                    let out = place.extract(host, tx, &old, amount);
                    if out == amount && place.insert_no_spill(host, tx, resource, out) == out {
                        Ok(out)
                    } else {
                        Err(())
                    }
                });
                done.unwrap_or(0)
            }
        }
    }

    /// The overflow places, in declaration order.
    pub fn overflow(&self) -> &[ItemPlace] {
        &self.overflow
    }

    /// Whether the main place is a constant stack.
    pub fn is_constant(&self) -> bool {
        matches!(&self.main, ContainerMain::Constant(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::ItemsHost;
    use crate::testing::FakeHost;
    use crate::{Hand, HostTransaction, Identifier, Tag};

    const STEVE: u128 = 7;

    fn host_with(items: &[(&str, i32)]) -> (FakeHost, Vec<ItemResource>) {
        let mut host = FakeHost::new();
        host.join(STEVE, 1);
        let ids: Vec<_> = items
            .iter()
            .map(|(id, _)| Identifier::parse(id).unwrap())
            .collect();
        host.registries.resolve_items(ids.clone()).unwrap();
        for (id, stack) in items {
            host.registries
                .item_component(id, "minecraft:max_stack_size", Tag::Int(*stack));
        }
        let resources = ids
            .iter()
            .map(|id| ItemResource::of(&ItemStack::new(host.item_key(id).unwrap(), 1).unwrap()))
            .collect();
        (host, resources)
    }

    fn slot(slot: i32) -> ItemPlace {
        ItemPlace::PlayerSlot {
            player: STEVE,
            slot,
        }
    }

    fn insert_in_tx(
        host: &mut FakeHost,
        context: &ContainerContext,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let host: &mut dyn ServerHost = host;
        host.transaction(|host, tx| Ok::<_, ()>(context.insert(host, tx, resource, amount)))
            .unwrap()
    }

    fn extract_in_tx(
        host: &mut FakeHost,
        context: &ContainerContext,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let host: &mut dyn ServerHost = host;
        host.transaction(|host, tx| Ok::<_, ()>(context.extract(host, tx, resource, amount)))
            .unwrap()
    }

    fn exchange_in_tx(
        host: &mut FakeHost,
        context: &ContainerContext,
        resource: &ItemResource,
        amount: u32,
    ) -> u32 {
        let host: &mut dyn ServerHost = host;
        host.transaction(|host, tx| {
            Ok::<_, ()>(context.exchange(host, tx, resource, amount))
        })
        .unwrap()
    }

    #[test]
    fn container_insert_walks_main_then_overflow_in_order_and_refuses_leftover() {
        let (mut host, r) = host_with(&[("minecraft:dirt", 64)]);
        let dirt = &r[0];
        let main = slot(0);
        let first = slot(1);
        let second = slot(2);
        let context = ContainerContext::new(main.clone(), vec![first.clone(), second.clone()]);

        // Capped fake slots: main accepts 2, first accepts 2, second accepts 0.
        // Offering 7 leaves 3 refused, with each step offered only the remainder.
        let mut caps = [2u32, 2, 0];
        let mut offers = Vec::new();
        let accepted = context.walk_insert(dirt, 7, |place, _, left| {
            let index = match *place {
                ItemPlace::PlayerSlot { slot, .. } => slot as usize,
                _ => unreachable!(),
            };
            offers.push((index, left));
            let went = caps[index].min(left);
            caps[index] -= went;
            went
        });
        assert_eq!(accepted, 4);
        assert_eq!(offers, [(0, 7), (1, 5), (2, 3)]);
        assert_eq!(caps, [0, 0, 0]);

        // The same cap stop refuses immediately without offering to later places.
        let context = ContainerContext::new(slot(0), vec![slot(1), slot(2)]);
        let mut caps = [2u32, 0, 0];
        let mut offers = Vec::new();
        let accepted = context.walk_insert(dirt, 5, |place, _, left| {
            let index = match *place {
                ItemPlace::PlayerSlot { slot, .. } => slot as usize,
                _ => unreachable!(),
            };
            offers.push((index, left));
            let went = caps[index].min(left);
            caps[index] -= went;
            went
        });
        assert_eq!(accepted, 2);
        assert_eq!(offers, [(0, 5), (1, 3), (2, 3)]);

        // A real place at the head still receives the insert through the context.
        let context = ContainerContext::new(slot(0), vec![slot(1)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 5), 5);
        assert_eq!(context.stack(&mut host).map(|s| s.count()), Some(5));
    }

    #[test]
    fn container_extract_and_exchange_touch_main_only() {
        let (mut host, r) = host_with(&[("minecraft:dirt", 64), ("minecraft:stone", 64)]);
        let (dirt, stone) = (&r[0], &r[1]);
        host.players
            .get_mut(STEVE)
            .unwrap()
            .slots
            .insert(0, dirt.to_stack(10).unwrap());
        host.players
            .get_mut(STEVE)
            .unwrap()
            .slots
            .insert(1, dirt.to_stack(10).unwrap());
        let context = ContainerContext::new(slot(0), vec![slot(1)]);

        assert_eq!(exchange_in_tx(&mut host, &context, stone, 3), 0);
        assert_eq!(context.stack(&mut host).map(|s| s.count()), Some(10));
        assert_eq!(slot(1).stack(&mut host).map(|s| s.count()), Some(10));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        assert_eq!(extract_in_tx(&mut host, &context, dirt, 3), 3);
        assert_eq!(context.stack(&mut host).map(|s| s.count()), Some(7));
        assert_eq!(slot(1).stack(&mut host).map(|s| s.count()), Some(10));

        assert_eq!(exchange_in_tx(&mut host, &context, stone, 7), 7);
        let main = context.stack(&mut host).unwrap();
        assert_eq!(main.item(), stone.to_stack(1).unwrap().item());
        assert_eq!(main.count(), 7);
        let overflow = slot(1).stack(&mut host).unwrap();
        assert_eq!(overflow, dirt.to_stack(10).unwrap());
    }

    #[test]
    fn container_constant_reads_extracts_zero_and_inserts_to_overflow() {
        let (mut host, r) = host_with(&[("minecraft:dirt", 64), ("minecraft:stone", 64)]);
        let (dirt, stone) = (&r[0], &r[1]);
        let constant = dirt.to_stack(3).unwrap();
        let context = ContainerContext::constant(constant.clone(), vec![slot(1)]);
        assert!(context.is_constant());
        assert_eq!(context.overflow(), &[slot(1)]);

        assert_eq!(context.stack(&mut host), Some(constant.clone()));
        assert_eq!(extract_in_tx(&mut host, &context, dirt, 2), 0);
        assert_eq!(exchange_in_tx(&mut host, &context, stone, 2), 0);
        assert_eq!(context.stack(&mut host), Some(constant.clone()));

        assert_eq!(insert_in_tx(&mut host, &context, dirt, 4), 4);
        assert_eq!(context.stack(&mut host), Some(constant));
        assert_eq!(slot(1).stack(&mut host).map(|s| s.count()), Some(4));
    }

    #[test]
    fn container_empty_overflow_and_repeated_place_terminate() {
        let (mut host, r) = host_with(&[("minecraft:dirt", 64)]);
        let dirt = &r[0];

        // Empty overflow matches a capped main-only walk, leftover refused.
        let empty = ContainerContext::new(slot(0), Vec::new());
        assert!(empty.overflow().is_empty());
        let accepted = empty.walk_insert(dirt, 5, |_, _, _| 2);
        assert_eq!(accepted, 2);

        // The same place as main and overflow terminates with the exact count.
        let repeated = ContainerContext::new(slot(0), vec![slot(0)]);
        let mut left = 4u32;
        let calls = std::cell::Cell::new(0u32);
        let accepted = repeated.walk_insert(dirt, 7, |_, _, offered| {
            calls.set(calls.get() + 1);
            let went = left.min(offered);
            left -= went;
            went
        });
        assert_eq!(accepted, 4);
        assert_eq!(calls.get(), 2);

        // The same repeated places on real slots also terminate exactly.
        let accepted = insert_in_tx(&mut host, &repeated, dirt, 6);
        assert_eq!(accepted, 6);
        assert_eq!(slot(0).stack(&mut host).map(|s| s.count()), Some(6));
    }

    #[test]
    fn container_insert_never_gives_spills_or_drops() {
        let (mut host, r) = host_with(&[("minecraft:dirt", 64), ("minecraft:stone", 64)]);
        let (dirt, stone) = (&r[0], &r[1]);

        host.players
            .get_mut(STEVE)
            .unwrap()
            .slots
            .insert(0, dirt.to_stack(62).unwrap());
        let context = ContainerContext::new(slot(0), vec![slot(1)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 7), 7);
        assert_eq!(slot(0).stack(&mut host).map(|s| s.count()), Some(64));
        assert_eq!(slot(1).stack(&mut host).map(|s| s.count()), Some(5));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        assert_eq!(insert_in_tx(&mut host, &context, dirt, 60), 59);
        assert_eq!(slot(1).stack(&mut host).map(|s| s.count()), Some(64));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        host.players
            .get_mut(STEVE)
            .unwrap()
            .slots
            .insert(2, stone.to_stack(64).unwrap());
        let context = ContainerContext::new(slot(2), vec![slot(3)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 4), 4);
        assert_eq!(slot(3).stack(&mut host).map(|s| s.count()), Some(4));
        assert_eq!(slot(2).stack(&mut host), Some(stone.to_stack(64).unwrap()));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        host.players.get_mut(STEVE).unwrap().infinite_materials = true;
        host.players
            .get_mut(STEVE)
            .unwrap()
            .slots
            .insert(4, dirt.to_stack(62).unwrap());
        let main = ItemPlace::InfiniteMaterials {
            player: STEVE,
            inner: Box::new(slot(4)),
        };
        let context = ContainerContext::new(main, vec![slot(5)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 7), 7);
        assert_eq!(slot(4).stack(&mut host).map(|s| s.count()), Some(64));
        assert_eq!(slot(5).stack(&mut host).map(|s| s.count()), Some(5));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        let mod_place = ItemPlace::Mod {
            provider: "test",
            key: 1,
        };
        let context = ContainerContext::new(mod_place.clone(), vec![slot(6)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 2), 2);
        assert_eq!(slot(6).stack(&mut host).map(|s| s.count()), Some(2));
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        let context = ContainerContext::constant(dirt.to_stack(1).unwrap(), vec![mod_place]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 2), 0);
        assert!(host.players.get(STEVE).unwrap().given.is_empty());

        host.players.get_mut(STEVE).unwrap().creative = true;
        host.players.get_mut(STEVE).unwrap().slots.remove(&0);
        let main = ItemPlace::PlayerHand {
            player: STEVE,
            hand: Hand::Main,
        };
        let context = ContainerContext::new(main, vec![slot(7)]);
        assert_eq!(insert_in_tx(&mut host, &context, dirt, 2), 2);
        assert_eq!(slot(7).stack(&mut host).map(|s| s.count()), Some(2));
        assert!(host.players.get(STEVE).unwrap().slots.get(&0).is_none());
        assert!(host.players.get(STEVE).unwrap().given.is_empty());
    }
}
