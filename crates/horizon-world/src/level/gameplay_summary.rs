//! The gameplay-facts columns the block behaviours read, typed.
//!
//! The behaviours of a start without snapshots are built from
//! `gameplay-facts.json`, which with the content mods is a million rows. As a
//! [`serde_json::Value`] tree that is gigabytes (the rows' outlines alone are
//! most of it); the behaviours read twelve columns of it, so each row is
//! decoded into those and the rows that repeat an earlier one (`like`, see
//! `crate::json_file::LIKE`) share its decoded row.

use super::GameplayStateSource;
use serde::Deserialize;
use serde::de::{Deserializer, SeqAccess, Visitor};
use serde_json::Value;
use std::{collections::HashMap, fmt, io, path::Path, sync::Arc};

const FLAGS: [&str; 11] = [
    "replaceable",
    "random_ticks",
    "solid_render",
    "liquid",
    "block_entity",
    "ignited_by_lava",
    "can_occlude",
    "full_collision",
    "skylight_down",
    "requires_tool",
    "shape_occlusion",
];

/// What [`GameplayStateSource`] answers of one state's row.
#[derive(Debug, PartialEq)]
pub(crate) struct Summary {
    flags: u16,
    emission: u64,
    dampening: u64,
    hardness: f64,
    push: Arc<str>,
    volume: f64,
    pitch: f64,
    place: Arc<str>,
    break_sound: Arc<str>,
    fall: Arc<str>,
}

/// The columns of a row, as the file has them.
#[derive(Deserialize, Default)]
struct Columns {
    #[serde(default)]
    like: Option<u64>,
    #[serde(default)]
    replaceable: Value,
    #[serde(default)]
    random_ticks: Value,
    #[serde(default)]
    solid_render: Value,
    #[serde(default)]
    liquid: Value,
    #[serde(default)]
    block_entity: Value,
    #[serde(default)]
    ignited_by_lava: Value,
    #[serde(default)]
    can_occlude: Value,
    #[serde(default)]
    full_collision: Value,
    #[serde(default)]
    skylight_down: Value,
    #[serde(default)]
    requires_tool: Value,
    #[serde(default)]
    shape_occlusion: Value,
    #[serde(default)]
    emission: Value,
    #[serde(default)]
    dampening: Value,
    #[serde(default)]
    hardness: Value,
    #[serde(default)]
    push: Value,
    #[serde(default)]
    sound: Value,
}

/// Strings of the rows, shared.
#[derive(Default)]
struct Strings(HashMap<String, Arc<str>>);

impl Strings {
    fn intern(&mut self, text: &str) -> Arc<str> {
        if let Some(known) = self.0.get(text) {
            return known.clone();
        }
        let text: Arc<str> = Arc::from(text);
        self.0.insert(text.to_string(), text.clone());
        text
    }
}

impl Columns {
    fn summary(&self, strings: &mut Strings) -> Summary {
        let flag = |value: &Value| value.as_bool().unwrap_or(false);
        let flags = [
            &self.replaceable,
            &self.random_ticks,
            &self.solid_render,
            &self.liquid,
            &self.block_entity,
            &self.ignited_by_lava,
            &self.can_occlude,
            &self.full_collision,
            &self.skylight_down,
            &self.requires_tool,
            &self.shape_occlusion,
        ]
        .iter()
        .enumerate()
        .fold(0u16, |flags, (bit, value)| {
            flags | (u16::from(flag(value)) << bit)
        });
        let sound_number = |name: &str| {
            self.sound
                .get(name)
                .and_then(Value::as_f64)
                .unwrap_or(1.0)
        };
        let mut sound_id = |name: &str| {
            let id = self
                .sound
                .get(name)
                .and_then(|sound| sound.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("");
            strings.intern(id)
        };
        let (place, break_sound, fall) = (sound_id("place"), sound_id("break"), sound_id("fall"));
        Summary {
            flags,
            emission: self.emission.as_u64().unwrap_or(0),
            dampening: self.dampening.as_u64().unwrap_or(0),
            hardness: self.hardness.as_f64().unwrap_or(0.0),
            push: strings.intern(self.push.as_str().unwrap_or("")),
            volume: sound_number("volume"),
            pitch: sound_number("pitch"),
            place,
            break_sound,
            fall,
        }
    }
}

impl GameplayStateSource for Summary {
    fn flag(&self, name: &str) -> bool {
        FLAGS
            .iter()
            .position(|field| *field == name)
            .is_some_and(|bit| self.flags & (1 << bit) != 0)
    }
    fn unsigned(&self, name: &str) -> u64 {
        match name {
            "emission" => self.emission,
            "dampening" => self.dampening,
            _ => 0,
        }
    }
    fn number(&self, name: &str) -> f64 {
        if name == "hardness" { self.hardness } else { 0.0 }
    }
    fn text(&self, name: &str) -> &str {
        if name == "push" { &self.push } else { "" }
    }
    fn sound_number(&self, name: &str) -> f64 {
        match name {
            "volume" => self.volume,
            "pitch" => self.pitch,
            _ => 1.0,
        }
    }
    fn sound_id(&self, name: &str) -> &str {
        match name {
            "place" => &self.place,
            "break" => &self.break_sound,
            "fall" => &self.fall,
            _ => "",
        }
    }
}

impl GameplayStateSource for Arc<Summary> {
    fn flag(&self, name: &str) -> bool {
        (**self).flag(name)
    }
    fn unsigned(&self, name: &str) -> u64 {
        (**self).unsigned(name)
    }
    fn number(&self, name: &str) -> f64 {
        (**self).number(name)
    }
    fn text(&self, name: &str) -> &str {
        (**self).text(name)
    }
    fn sound_number(&self, name: &str) -> f64 {
        (**self).sound_number(name)
    }
    fn sound_id(&self, name: &str) -> &str {
        (**self).sound_id(name)
    }
}

/// The rows of `states`, a row of a repeated state sharing its first one's.
struct Rows(Option<Vec<Arc<Summary>>>);

impl<'de> Deserialize<'de> for Rows {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct RowsVisitor;
        impl<'de> Visitor<'de> for RowsVisitor {
            type Value = Rows;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("the list of gameplay rows")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Rows, A::Error> {
                let mut rows: Vec<Arc<Summary>> =
                    Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 21));
                let mut strings = Strings::default();
                while let Some(columns) = seq.next_element::<Columns>()? {
                    let row = match columns.like {
                        Some(like) => usize::try_from(like)
                            .ok()
                            .and_then(|like| rows.get(like))
                            .cloned()
                            .ok_or_else(|| {
                                serde::de::Error::custom(format!(
                                    "gameplay state {} is like state {like}, which does not come before it",
                                    rows.len()
                                ))
                            })?,
                        None => Arc::new(columns.summary(&mut strings)),
                    };
                    rows.push(row);
                }
                Ok(Rows(Some(rows)))
            }
            // Anything but a list: no rows, for the caller to refuse.
            fn visit_unit<E>(self) -> Result<Rows, E> {
                Ok(Rows(None))
            }
        }
        d.deserialize_any(RowsVisitor)
    }
}

#[derive(Deserialize)]
struct Document {
    #[serde(default)]
    states: Option<Rows>,
}

/// The rows of the file's `states` list; an error where there is none.
pub(crate) fn read(path: &Path) -> io::Result<Vec<Arc<Summary>>> {
    let document: Document = crate::json_file::read(path)?;
    document
        .states
        .and_then(|rows| rows.0)
        .ok_or_else(|| crate::compression::invalid("missing gameplay states"))
}

#[cfg(test)]
#[path = "gameplay_summary_tests.rs"]
mod tests;
