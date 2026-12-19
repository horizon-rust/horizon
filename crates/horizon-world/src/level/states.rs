//! O(1) block-state property access over the pinned registry.
//!
//! Vanilla's `StateDefinition` enumerates a block's states as the cartesian
//! product of its properties sorted by name, the last property varying fastest,
//! and the global state registry lists every block's states contiguously. The
//! table below derives each property's stride from that layout and verifies it
//! against every registry descriptor at load, so `setValue` is arithmetic.
//!
//! One exception: a vanilla block extended by a mod (`block_extension`) keeps
//! its old states in place with the new properties at their default, and owns a
//! second run of ids further on for the other combinations (old state major, the
//! combination minor). `BlockInfo::extra` describes that run; every property
//! access still goes through the same arithmetic on the (old state, combination)
//! pair, so old state ids never move and nothing outside this file notices.
use crate::{
    compression::invalid,
    registry::{BlockRegistry, BlockStateId},
};
use horizon_core::geometry::{Axis, Direction};
use std::{collections::HashMap, io};

/// Registry-order block index; equals vanilla's `Block` registry ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BlockId(pub u16);

/// Interned property name (`facing`, `waterlogged`, ...), shared by all blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PropKey(pub u16);

#[derive(Clone, Debug)]
pub struct PropValue {
    pub text: Box<str>,
    pub int: Option<i32>,
    pub boolean: Option<bool>,
    pub direction: Option<Direction>,
}
impl PropValue {
    fn new(text: &str) -> Self {
        Self {
            int: text.parse().ok(),
            boolean: match text {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
            direction: direction_from_name(text),
            text: text.into(),
        }
    }
}

#[derive(Clone, Debug)]
struct Slot {
    key: PropKey,
    stride: u32,
    values: Vec<PropValue>,
    /// A property added by a block extension: its value index is column `ext` of
    /// the combination (`ExtraRun::combos`), not a digit of the old state offset.
    ext: Option<usize>,
}

/// The second run of ids of an extended vanilla block.
#[derive(Clone, Debug)]
struct ExtraRun {
    base: u32,
    /// Added states per old state (combinations other than the all-default one).
    per_state: u32,
    /// Value index of every extension property, per combination; 0 is the all-default one.
    combos: Vec<Vec<u16>>,
    lookup: HashMap<Vec<u16>, u32>,
}

#[derive(Clone, Debug)]
pub struct BlockInfo {
    pub name: Box<str>,
    pub base: BlockStateId,
    pub count: u32,
    pub default: BlockStateId,
    slots: Vec<Slot>,
    extra: Option<ExtraRun>,
}

impl BlockInfo {
    /// Every state id of the block: the first run, then an extension's second run.
    pub fn state_ids(&self) -> impl Iterator<Item = BlockStateId> + '_ {
        let first = (0..self.count).map(|i| BlockStateId(self.base.0 + i));
        let second = self.extra.iter().flat_map(move |e| {
            (0..e.per_state * self.count).map(move |i| BlockStateId(e.base + i))
        });
        first.chain(second)
    }
    /// (old state offset, combination) of a state of this block.
    fn split(&self, state: BlockStateId) -> (u32, u32) {
        match &self.extra {
            Some(e) if state.0 >= e.base => {
                let r = state.0 - e.base;
                (r / e.per_state, r % e.per_state + 1)
            }
            _ => (state.0 - self.base.0, 0),
        }
    }
    fn join(&self, offset: u32, combo: u32) -> BlockStateId {
        match (&self.extra, combo) {
            (Some(e), 1..) => BlockStateId(e.base + offset * e.per_state + combo - 1),
            _ => BlockStateId(self.base.0 + offset),
        }
    }
}

pub struct StateTable {
    blocks: Vec<BlockInfo>,
    state_block: Vec<u16>,
    keys: HashMap<String, PropKey>,
    key_names: Vec<String>,
    by_name: HashMap<Box<str>, BlockId>,
}

pub fn direction_from_name(name: &str) -> Option<Direction> {
    Some(match name {
        "down" => Direction::Down,
        "up" => Direction::Up,
        "north" => Direction::North,
        "south" => Direction::South,
        "west" => Direction::West,
        "east" => Direction::East,
        _ => return None,
    })
}
pub const fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::Down => "down",
        Direction::Up => "up",
        Direction::North => "north",
        Direction::South => "south",
        Direction::West => "west",
        Direction::East => "east",
    }
}
pub const fn axis_name(axis: Axis) -> &'static str {
    match axis {
        Axis::X => "x",
        Axis::Y => "y",
        Axis::Z => "z",
    }
}

impl StateTable {
    pub fn new(registry: &BlockRegistry) -> io::Result<Self> {
        let mut table = Self {
            blocks: Vec::new(),
            state_block: Vec::with_capacity(registry.len()),
            keys: HashMap::new(),
            key_names: Vec::new(),
            by_name: HashMap::new(),
        };
        let mut index = 0;
        while index < registry.len() {
            let first = registry.state(BlockStateId(index as u32)).unwrap();
            let mut end = index + 1;
            while end < registry.len()
                && registry.state(BlockStateId(end as u32)).unwrap().name == first.name
            {
                end += 1;
            }
            let count = (end - index) as u32;
            if let Some(&block) = table.by_name.get(first.name.as_str()) {
                table.attach_second_run(registry, block, index, end)?;
                index = end;
                continue;
            }
            let names: Vec<&String> = first.properties.keys().collect();
            let mut slots = Vec::with_capacity(names.len());
            let mut stride = count;
            for name in &names {
                let mut values = Vec::new();
                // Values of this property cycle with period (stride / len); the
                // first states with stride steps give each value in order.
                let mut seen = Vec::<&str>::new();
                for offset in 0..count {
                    let value = registry
                        .state(BlockStateId(index as u32 + offset))
                        .unwrap()
                        .properties[*name]
                        .as_str();
                    if !seen.contains(&value) {
                        seen.push(value);
                    }
                }
                stride /= seen.len() as u32;
                for value in seen {
                    values.push(PropValue::new(value));
                }
                let key = table.key_or_insert(name);
                slots.push(Slot {
                    key,
                    stride,
                    values,
                    ext: None,
                });
            }
            if stride != 1 {
                return Err(invalid("block state count is not a property product"));
            }
            // Order of values: derive from the states at multiples of stride.
            for slot in &mut slots {
                let len = slot.values.len() as u32;
                let name = &table.key_names[slot.key.0 as usize];
                slot.values = (0..len)
                    .map(|i| {
                        PropValue::new(
                            &registry
                                .state(BlockStateId(index as u32 + i * slot.stride))
                                .unwrap()
                                .properties[name],
                        )
                    })
                    .collect();
            }
            let block =
                BlockId(u16::try_from(table.blocks.len()).map_err(|_| invalid("too many blocks"))?);
            let default = registry
                .default_state(&first.name)
                .ok_or_else(|| invalid("block without default state"))?;
            let info = BlockInfo {
                name: first.name.as_str().into(),
                base: BlockStateId(index as u32),
                count,
                default,
                slots,
                extra: None,
            };
            for offset in 0..count {
                let state = registry.state(BlockStateId(index as u32 + offset)).unwrap();
                for slot in &info.slots {
                    let value =
                        &slot.values[((offset / slot.stride) % slot.values.len() as u32) as usize];
                    if *value.text != *state.properties[&table.key_names[slot.key.0 as usize]] {
                        return Err(invalid(
                            "registry state order differs from vanilla's state definition",
                        ));
                    }
                }
                table.state_block.push(block.0);
            }
            table.by_name.insert(info.name.clone(), block);
            table.blocks.push(info);
            index = end;
        }
        Ok(table)
    }
    /// A block seen again after other blocks: an extension's second run of ids.
    /// The first run already lists the extension properties at their default
    /// (single-valued there); the run holds the other combinations, old state
    /// major, combination minor.
    fn attach_second_run(
        &mut self,
        registry: &BlockRegistry,
        block: BlockId,
        index: usize,
        end: usize,
    ) -> io::Result<()> {
        let not_contiguous = || invalid("block states are not contiguous");
        let info = &self.blocks[block.0 as usize];
        let total = (end - index) as u32;
        if info.extra.is_some() || total % info.count != 0 || total < info.count {
            return Err(not_contiguous());
        }
        let per_state = total / info.count;
        let text = |id: usize, name: &str| -> io::Result<&str> {
            registry
                .state(BlockStateId(id as u32))
                .and_then(|state| state.properties.get(name))
                .map(String::as_str)
                .ok_or_else(not_contiguous)
        };
        // Extension properties: single-valued in the first run, different in the second.
        let mut ext: Vec<(usize, Vec<String>)> = Vec::new();
        for (at, slot) in info.slots.iter().enumerate() {
            if slot.values.len() != 1 {
                continue;
            }
            let name = &self.key_names[slot.key.0 as usize];
            let mut values = vec![slot.values[0].text.to_string()];
            for offset in 0..per_state as usize {
                let value = text(index + offset, name)?;
                if !values.iter().any(|v| v == value) {
                    values.push(value.to_owned());
                }
            }
            if values.len() > 1 {
                ext.push((at, values));
            }
        }
        let product: u32 = ext.iter().map(|(_, v)| v.len() as u32).product();
        if ext.is_empty() || product != per_state + 1 {
            return Err(not_contiguous());
        }
        // The combinations as the first old state's added states list them.
        let mut combos = vec![vec![0u16; ext.len()]];
        for offset in 0..per_state as usize {
            let mut combo = Vec::with_capacity(ext.len());
            for (at, values) in &ext {
                let name = &self.key_names[info.slots[*at].key.0 as usize];
                let value = text(index + offset, name)?;
                combo.push(values.iter().position(|v| v == value).unwrap() as u16);
            }
            combos.push(combo);
        }
        let lookup: HashMap<Vec<u16>, u32> = combos
            .iter()
            .enumerate()
            .map(|(c, combo)| (combo.clone(), c as u32))
            .collect();
        if lookup.len() != combos.len() {
            return Err(not_contiguous());
        }
        // Every added state: the old state's other properties, the combination's own.
        let names: Vec<String> = info
            .slots
            .iter()
            .map(|slot| self.key_names[slot.key.0 as usize].clone())
            .collect();
        for r in 0..total as usize {
            let (offset, combo) = (r / per_state as usize, r % per_state as usize + 1);
            for (at, name) in names.iter().enumerate() {
                let want = match ext.iter().position(|(slot, _)| *slot == at) {
                    Some(column) => ext[column].1[combos[combo][column] as usize].as_str(),
                    None => text(info.base.0 as usize + offset, name)?,
                };
                if text(index + r, name)? != want {
                    return Err(invalid(
                        "registry state order differs from vanilla's state definition",
                    ));
                }
            }
        }
        let info = &mut self.blocks[block.0 as usize];
        for (column, (at, values)) in ext.into_iter().enumerate() {
            let slot = &mut info.slots[at];
            slot.values = values.iter().map(|v| PropValue::new(v)).collect();
            slot.ext = Some(column);
        }
        info.extra = Some(ExtraRun {
            base: index as u32,
            per_state,
            combos,
            lookup,
        });
        self.state_block
            .extend(std::iter::repeat_n(block.0, total as usize));
        Ok(())
    }
    fn key_or_insert(&mut self, name: &str) -> PropKey {
        if let Some(key) = self.keys.get(name) {
            return *key;
        }
        let key = PropKey(self.key_names.len() as u16);
        self.key_names.push(name.to_owned());
        self.keys.insert(name.to_owned(), key);
        key
    }
    /// Property keys absent from every block resolve to an unused key, so
    /// lookups through them simply report "no such property".
    pub fn key(&mut self, name: &str) -> PropKey {
        self.key_or_insert(name)
    }
    /// An existing property key, without interning a new one.
    pub fn key_of(&self, name: &str) -> Option<PropKey> {
        self.keys.get(name).copied()
    }
    pub fn state_count(&self) -> usize {
        self.state_block.len()
    }
    pub fn block_count(&self) -> usize {
        self.blocks.len()
    }
    pub fn block(&self, state: BlockStateId) -> BlockId {
        BlockId(self.state_block[state.0 as usize])
    }
    pub fn info(&self, block: BlockId) -> &BlockInfo {
        &self.blocks[block.0 as usize]
    }
    pub fn name(&self, state: BlockStateId) -> &str {
        &self.info(self.block(state)).name
    }
    pub fn block_by_name(&self, name: &str) -> Option<BlockId> {
        self.by_name.get(name).copied()
    }
    pub fn default_state(&self, block: BlockId) -> BlockStateId {
        self.info(block).default
    }
    pub fn is(&self, state: BlockStateId, block: BlockId) -> bool {
        self.state_block[state.0 as usize] == block.0
    }
    fn slot(&self, state: BlockStateId, key: PropKey) -> Option<&Slot> {
        self.info(self.block(state))
            .slots
            .iter()
            .find(|slot| slot.key == key)
    }
    pub fn has(&self, state: BlockStateId, key: PropKey) -> bool {
        self.slot(state, key).is_some()
    }
    fn index_in(&self, state: BlockStateId, slot: &Slot) -> u32 {
        let info = self.info(self.block(state));
        let (offset, combo) = info.split(state);
        match (slot.ext, &info.extra) {
            (Some(column), Some(extra)) => extra.combos[combo as usize][column] as u32,
            _ => (offset / slot.stride) % slot.values.len() as u32,
        }
    }
    pub fn value(&self, state: BlockStateId, key: PropKey) -> Option<&PropValue> {
        let slot = self.slot(state, key)?;
        Some(&slot.values[self.index_in(state, slot) as usize])
    }
    pub fn text(&self, state: BlockStateId, key: PropKey) -> &str {
        self.value(state, key).map_or("", |v| &v.text)
    }
    /// Missing boolean properties read as false.
    pub fn bool(&self, state: BlockStateId, key: PropKey) -> bool {
        self.value(state, key)
            .and_then(|v| v.boolean)
            .unwrap_or(false)
    }
    /// Missing integer properties read as 0.
    pub fn int(&self, state: BlockStateId, key: PropKey) -> i32 {
        self.value(state, key).and_then(|v| v.int).unwrap_or(0)
    }
    pub fn dir(&self, state: BlockStateId, key: PropKey) -> Option<Direction> {
        self.value(state, key).and_then(|v| v.direction)
    }
    /// Number of values and minimum/maximum for integer properties.
    pub fn int_range(&self, state: BlockStateId, key: PropKey) -> Option<(i32, i32)> {
        let slot = self.slot(state, key)?;
        let ints = slot.values.iter().filter_map(|v| v.int);
        Some((ints.clone().min()?, ints.max()?))
    }
    pub fn values(&self, block: BlockId, key: PropKey) -> impl Iterator<Item = &PropValue> {
        self.info(block)
            .slots
            .iter()
            .filter(move |slot| slot.key == key)
            .flat_map(|slot| slot.values.iter())
    }
    fn with_index(&self, state: BlockStateId, slot: &Slot, index: u32) -> BlockStateId {
        let info = self.info(self.block(state));
        let (offset, combo) = info.split(state);
        if let (Some(column), Some(extra)) = (slot.ext, &info.extra) {
            let mut wanted = extra.combos[combo as usize].clone();
            wanted[column] = index as u16;
            return match extra.lookup.get(&wanted) {
                Some(&combo) => info.join(offset, combo),
                None => state,
            };
        }
        let current = (offset / slot.stride) % slot.values.len() as u32;
        info.join(offset - current * slot.stride + index * slot.stride, combo)
    }
    /// `setValue` by text; None if the block lacks the property or value.
    pub fn with_text(&self, state: BlockStateId, key: PropKey, text: &str) -> Option<BlockStateId> {
        let slot = self.slot(state, key)?;
        let index = slot.values.iter().position(|v| &*v.text == text)?;
        Some(self.with_index(state, slot, index as u32))
    }
    pub fn with_int(&self, state: BlockStateId, key: PropKey, value: i32) -> Option<BlockStateId> {
        let slot = self.slot(state, key)?;
        let index = slot.values.iter().position(|v| v.int == Some(value))?;
        Some(self.with_index(state, slot, index as u32))
    }
    pub fn with_bool(
        &self,
        state: BlockStateId,
        key: PropKey,
        value: bool,
    ) -> Option<BlockStateId> {
        let slot = self.slot(state, key)?;
        let index = slot.values.iter().position(|v| v.boolean == Some(value))?;
        Some(self.with_index(state, slot, index as u32))
    }
    pub fn with_dir(
        &self,
        state: BlockStateId,
        key: PropKey,
        value: Direction,
    ) -> Option<BlockStateId> {
        self.with_text(state, key, direction_name(value))
    }
    /// Vanilla `setValue` callers always pass legal values; when Horizon's port
    /// would compute an illegal one the state is returned unchanged.
    pub fn set_text(&self, state: BlockStateId, key: PropKey, text: &str) -> BlockStateId {
        self.with_text(state, key, text).unwrap_or(state)
    }
    pub fn set_int(&self, state: BlockStateId, key: PropKey, value: i32) -> BlockStateId {
        self.with_int(state, key, value).unwrap_or(state)
    }
    pub fn set_bool(&self, state: BlockStateId, key: PropKey, value: bool) -> BlockStateId {
        self.with_bool(state, key, value).unwrap_or(state)
    }
    pub fn set_dir(&self, state: BlockStateId, key: PropKey, value: Direction) -> BlockStateId {
        self.with_dir(state, key, value).unwrap_or(state)
    }
    /// `cycle`: the next value in definition order, wrapping around.
    pub fn cycle(&self, state: BlockStateId, key: PropKey) -> BlockStateId {
        let Some(slot) = self.slot(state, key) else {
            return state;
        };
        let next = (self.index_in(state, slot) + 1) % slot.values.len() as u32;
        self.with_index(state, slot, next)
    }
    /// `Block.withPropertiesOf`: copy every property the target block shares.
    pub fn with_properties_of(&self, target: BlockId, source: BlockStateId) -> BlockStateId {
        let mut result = self.default_state(target);
        for slot in &self.info(self.block(source)).slots {
            let value = &slot.values[self.index_in(source, slot) as usize];
            if let Some(next) = self.with_text(result, slot.key, &value.text) {
                result = next;
            }
        }
        result
    }
}

#[cfg(test)]
#[path = "states_tests.rs"]
mod states_tests;
