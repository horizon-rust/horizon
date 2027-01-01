//! The mods' declared fluid reactions (`crate::fluid_interactions`), resolved against the block
//! table and looked up by a fluid as it settles or flows down.
use super::{Behaviours, Direction, classes::Class, fluids::source_of};
use crate::{
    fluid::{FluidKind, FluidState},
    fluid_interactions::{FluidContact, FluidInteraction, FluidNeighbour},
    registry::BlockStateId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Neighbour {
    Fluid(FluidKind),
    Block(super::BlockId),
}

#[derive(Clone, Copy, Debug)]
struct Rule {
    source: FluidKind,
    contact: FluidContact,
    with: Neighbour,
    still: BlockStateId,
    flowing: BlockStateId,
}

/// Empty without mods, which is all a vanilla game ever asks.
#[derive(Debug, Default)]
pub(super) struct FluidInteractions(Vec<Rule>);

impl FluidInteractions {
    /// Leaves out, with a warning, a rule naming what isn't in the game: a mod may name another
    /// mod's fluid that is not installed. A result may be a non-liquid block or the source of a
    /// world fluid; rules whose fluid results could turn one fluid into another forever are left
    /// out too.
    pub(super) fn resolve(b: &Behaviours, declared: &[FluidInteraction]) -> Self {
        let fluid = |id: &str| {
            FluidKind::from_name(id)
                .filter(|&kind| kind != FluidKind::Empty && source_of(kind) == kind)
                .ok_or_else(|| format!("no fluid {id}"))
        };
        let block = |id: &str| {
            let block = b
                .table
                .block_by_name(id)
                .ok_or_else(|| format!("no block {id}"))?;
            if b.block_data(block).is(Class::Liquid) {
                return Err(format!("block {id} is a fluid"));
            }
            Ok(block)
        };
        // A fluid's source block: its default state is a source of that fluid.
        let source_block = |id: &str| {
            let kind = fluid(id)?;
            let block = b
                .table
                .block_by_name(id)
                .ok_or_else(|| format!("no fluid block {id}"))?;
            let state = b.default_of(block);
            (b.instance_of(state, Class::Liquid)
                && b.fluid(state).is_source()
                && b.fluid(state).kind() == kind)
                .then_some(state)
                .ok_or_else(|| format!("block {id} is not a source of that fluid"))
        };
        let result = |id: &str| match b.table.block_by_name(id) {
            Some(block) if !b.block_data(block).is(Class::Liquid) => Ok(b.default_of(block)),
            _ => source_block(id),
        };
        let resolve = |rule: &FluidInteraction| {
            let still = result(&rule.result)?;
            Ok::<_, String>(Rule {
                source: fluid(&rule.source)?,
                contact: rule.contact,
                with: match &rule.with {
                    FluidNeighbour::Fluid(id) => Neighbour::Fluid(fluid(id)?),
                    FluidNeighbour::Block(id) => Neighbour::Block(block(id)?),
                },
                still,
                flowing: match &rule.flowing_result {
                    Some(id) => result(id)?,
                    None => still,
                },
            })
        };
        let mut rules: Vec<Rule> = Vec::new();
        for rule in declared {
            let resolved = match resolve(rule) {
                Ok(resolved) => resolved,
                Err(e) => {
                    log::warn!(
                        "Horizon: fluid interaction of {} left out: {e}",
                        rule.source
                    );
                    continue;
                }
            };
            let duplicate = rules.iter().any(|kept| {
                kept.source.same_family(resolved.source)
                    && kept.contact == resolved.contact
                    && match (kept.with, resolved.with) {
                        (Neighbour::Fluid(a), Neighbour::Fluid(b)) => a.same_family(b),
                        (a, b) => a == b,
                    }
            });
            if duplicate {
                log::warn!(
                    "Horizon: fluid interaction of {} left out: another rule has the same contact",
                    rule.source
                );
                continue;
            }
            rules.push(resolved);
        }
        Self(rules).without_fluid_cycles(b)
    }

    /// Drops side rules whose fluid result leads back to their own source fluid: a new liquid
    /// runs `onPlace` at once, so such a cycle would turn one fluid into another forever.
    fn without_fluid_cycles(self, b: &Behaviours) -> Self {
        // A block holding water never runs the liquid block's onPlace.
        let kind_of = |state: BlockStateId| {
            if b.instance_of(state, Class::Liquid) {
                b.fluid(state).kind()
            } else {
                FluidKind::Empty
            }
        };
        let mut edges: Vec<(FluidKind, FluidKind)> = Vec::new();
        for rule in &self.0 {
            if rule.contact != FluidContact::Side {
                continue;
            }
            for result in [rule.still, rule.flowing] {
                let to = kind_of(result);
                if to != FluidKind::Empty && !rule.source.same_family(to) {
                    edges.push((rule.source, to));
                }
            }
        }
        let reaches = |from: FluidKind, to: FluidKind| {
            let mut stack = vec![from];
            let mut seen: Vec<FluidKind> = Vec::new();
            while let Some(kind) = stack.pop() {
                if kind == to {
                    return true;
                }
                if seen.contains(&kind) {
                    continue;
                }
                seen.push(kind);
                for &(start, end) in &edges {
                    if start == kind {
                        stack.push(end);
                    }
                }
            }
            false
        };
        let mut cyclic = false;
        let kept = self
            .0
            .into_iter()
            .filter(|rule| {
                let in_cycle = rule.contact == FluidContact::Side
                    && [rule.still, rule.flowing]
                        .into_iter()
                        .map(kind_of)
                        .any(|kind| kind != FluidKind::Empty && reaches(kind, rule.source));
                cyclic |= in_cycle;
                !in_cycle
            })
            .collect();
        if cyclic {
            log::warn!("Horizon: fluid interactions left out: their results form a fluid cycle");
        }
        Self(kept)
    }

    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `source` has a rule for a side contact, so a tick must settle one first.
    pub(super) fn has_side(&self, source: FluidState) -> bool {
        self.0.iter().any(|rule| {
            rule.contact == FluidContact::Side && rule.source.same_family(source.kind())
        })
    }

    fn find(
        &self,
        source: FluidState,
        contact: FluidContact,
        with: Neighbour,
    ) -> Option<BlockStateId> {
        self.0
            .iter()
            .find(|rule| {
                rule.source.same_family(source.kind())
                    && rule.contact == contact
                    && match (rule.with, with) {
                        (Neighbour::Fluid(a), Neighbour::Fluid(b)) => a.same_family(b),
                        (a, b) => a == b,
                    }
            })
            .map(|rule| match source.is_source() {
                true => rule.still,
                false => rule.flowing,
            })
    }

    /// What `source` makes of the fluid `with`.
    pub(super) fn with_fluid(
        &self,
        source: FluidState,
        contact: FluidContact,
        with: FluidKind,
    ) -> Option<BlockStateId> {
        self.find(source, contact, Neighbour::Fluid(with))
    }

    /// What `source` makes of the block `with`.
    pub(super) fn with_block(
        &self,
        source: FluidState,
        contact: FluidContact,
        with: super::BlockId,
    ) -> Option<BlockStateId> {
        self.find(source, contact, Neighbour::Block(with))
    }
}

impl Behaviours {
    /// What one contact makes of the cell it changes, without changing the level or running hooks:
    /// vanilla's reaction when it has one, else a mod's. `direction` points from the reacting
    /// liquid to `neighbour`; `support` is the block under the reacting cell. Downward contacts
    /// change the neighbour, other directions the reacting cell. None where nothing reacts.
    pub fn fluid_interaction_result(
        &self,
        reacting: BlockStateId,
        neighbour: BlockStateId,
        direction: Direction,
        support: BlockStateId,
    ) -> Option<BlockStateId> {
        if !self.instance_of(reacting, Class::Liquid) {
            return None;
        }
        let fluid = self.fluid(reacting);
        let kind = fluid.kind();
        let below = direction == Direction::Down;
        // Vanilla's own contacts come first, as in the simulation.
        if below {
            if self.instance_of(neighbour, Class::Liquid) {
                if kind.same_family(FluidKind::Lava)
                    && self.is_water_fluid(self.fluid(neighbour).kind())
                {
                    return Some(self.default_of(self.named.stone));
                }
                return self.fluid_interactions.with_fluid(
                    fluid,
                    FluidContact::Down,
                    self.fluid(neighbour).kind(),
                );
            }
            return self.fluid_interactions.with_block(
                fluid,
                FluidContact::Down,
                self.block(neighbour),
            );
        }
        if self.is_water_fluid(kind) {
            if direction != Direction::Up && self.is_block(neighbour, self.named.blue_ice) {
                return Some(self.default_of(self.named.brittle_ice));
            }
        } else if self.is_lava_fluid(kind) {
            if self.is_water_fluid(self.fluid(neighbour).kind()) {
                let block = if fluid.is_source() {
                    self.named.obsidian
                } else {
                    self.named.cobblestone
                };
                return Some(self.default_of(block));
            }
            if self.is_block(neighbour, self.named.blue_ice)
                && self.block(support) == self.named.soul_soil
            {
                return Some(self.default_of(self.named.basalt));
            }
        }
        self.fluid_interactions
            .with_fluid(fluid, FluidContact::Side, self.fluid(neighbour).kind())
            .or_else(|| {
                self.fluid_interactions
                    .with_block(fluid, FluidContact::Side, self.block(neighbour))
            })
    }
}
