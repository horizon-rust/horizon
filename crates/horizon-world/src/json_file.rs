//! Reading a prepared JSON file with the file named in the error.
//!
//! `serde_json` reports only where in the document it failed ("expected value at
//! line 1 column 1"), which says nothing about which of the prepared folder's
//! many files a player should prepare again. These helpers put the path in front
//! of that message.

use serde::de::{Deserialize, DeserializeOwned};
use serde_json::Value;
use std::{fs, io, path::Path, sync::Arc};

/// `path`'s bytes; an I/O error names the file.
pub fn read_bytes(path: &Path) -> io::Result<Vec<u8>> {
    fs::read(path).map_err(|e| named(path, e))
}

/// `bytes` as JSON; a parse error names `path`.
pub fn parse<'de, T: Deserialize<'de>>(path: &Path, bytes: &'de [u8]) -> io::Result<T> {
    serde_json::from_slice(bytes).map_err(|e| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {e}", path.display()),
        )
    })
}

/// `path` as JSON; an I/O or parse error names the file.
pub fn read<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    parse(path, &read_bytes(path)?)
}

/// The key of a state's row in a mod-content `gameplay-facts.json` that says "the
/// row of state N, with this row's own `id`": `{"id":7,"like":3}`. The rows of a
/// mod's states mostly repeat one before them, so the table lists each distinct
/// row once, and its readers share the decoded row.
pub const LIKE: &str = "like";

/// One state's row of `block-behaviours.json`'s `states`:
/// `[sturdy, flags, fluid, fluid level, falling, weak, strong, _, instrument]`.
/// The rows of a million states are 40 MB of text and 400 MB as a
/// [`serde_json::Value`]; held as these they are a tenth of that.
#[derive(Clone, Debug, PartialEq)]
pub struct StateRow {
    ints: [i64; 8],
    /// Column 4 and 7: a boolean, or `None` where the column is anything else.
    bools: [Option<bool>; 2],
    instrument: Option<Arc<str>>,
}

impl StateRow {
    /// A row of zeroes and no instrument.
    pub fn blank() -> Self {
        Self {
            ints: [0; 8],
            bools: [None; 2],
            instrument: None,
        }
    }
    /// Column `index` as `Value::as_i64` reads it (0 where it is not an integer).
    pub fn int(&self, index: usize) -> i64 {
        self.ints.get(index).copied().unwrap_or(0)
    }
    /// Column `index` as `Value::as_u64` reads it (0 where it is not an unsigned integer).
    pub fn unsigned(&self, index: usize) -> u64 {
        u64::try_from(self.int(index)).unwrap_or(0)
    }
    /// Column 4 or 7 as a boolean (false where it is not one).
    pub fn flag(&self, index: usize) -> bool {
        match index {
            4 => self.bools[0],
            7 => self.bools[1],
            _ => None,
        }
        .unwrap_or(false)
    }
    /// Column 8: the note block instrument's name.
    pub fn instrument(&self) -> Option<&str> {
        self.instrument.as_deref()
    }
}

/// `block-behaviours.json` with the per-state rows held as [`StateRow`]s; every
/// other key is the [`Value`] it is in the file and indexes as one:
/// `document["blocks"]`.
#[derive(Debug)]
pub struct BehaviourDocument {
    rest: Value,
    /// `None` where the file has no list of state rows.
    states: Option<Vec<Option<StateRow>>>,
}

impl BehaviourDocument {
    /// A document that was parsed as a plain [`Value`].
    pub fn from_value(mut value: Value) -> Self {
        let states = value
            .as_object_mut()
            .and_then(|object| object.remove("states"))
            .and_then(|states| match states {
                Value::Array(rows) => {
                    let mut instruments = Instruments::default();
                    Some(rows.iter().map(|row| state_row(row, &mut instruments)).collect())
                }
                _ => None,
            });
        Self { rest: value, states }
    }
    /// The document's other keys.
    pub fn rest(&self) -> &Value {
        &self.rest
    }
    /// The state rows; `None` where the file has none. A row that is not a list is `None`.
    pub fn states(&self) -> Option<&[Option<StateRow>]> {
        self.states.as_deref()
    }
    /// A key of the document other than `states`.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.rest.get(key)
    }
}

impl std::ops::Index<&str> for BehaviourDocument {
    type Output = Value;
    fn index(&self, key: &str) -> &Value {
        &self.rest[key]
    }
}

#[derive(Default)]
struct Instruments(std::collections::HashSet<Arc<str>>);
impl Instruments {
    fn intern(&mut self, name: &str) -> Arc<str> {
        if let Some(known) = self.0.get(name) {
            return known.clone();
        }
        let name: Arc<str> = Arc::from(name);
        self.0.insert(name.clone());
        name
    }
}

fn state_row(row: &Value, instruments: &mut Instruments) -> Option<StateRow> {
    let row = row.as_array()?;
    let mut out = StateRow {
        ints: [0; 8],
        bools: [None; 2],
        instrument: None,
    };
    for (index, cell) in row.iter().enumerate().take(9) {
        match index {
            4 => out.bools[0] = cell.as_bool(),
            7 => out.bools[1] = cell.as_bool(),
            8 => out.instrument = cell.as_str().map(|name| instruments.intern(name)),
            _ => out.ints[index] = cell.as_i64().unwrap_or(0),
        }
    }
    Some(out)
}

/// `document` of a file read as the types above; the rows of `states` are
/// parsed straight into [`StateRow`]s, and skipped when `keep_states` is false.
struct DocumentSeed {
    keep_states: bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for DocumentSeed {
    type Value = BehaviourDocument;
    fn deserialize<D: serde::de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(DocumentVisitor {
            keep_states: self.keep_states,
        })
    }
}

impl<'de> Deserialize<'de> for BehaviourDocument {
    fn deserialize<D: serde::de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        serde::de::DeserializeSeed::deserialize(DocumentSeed { keep_states: true }, d)
    }
}

struct DocumentVisitor {
    keep_states: bool,
}

impl<'de> serde::de::Visitor<'de> for DocumentVisitor {
    type Value = BehaviourDocument;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the block behaviours document")
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut rest = serde_json::Map::new();
        let mut states = None;
        while let Some(key) = map.next_key::<String>()? {
            if key == "states" {
                let parsed = map.next_value_seed(StatesSeed {
                    keep: self.keep_states,
                })?;
                states = parsed.or(states);
            } else {
                rest.insert(key, map.next_value::<Value>()?);
            }
        }
        Ok(BehaviourDocument {
            rest: Value::Object(rest),
            states,
        })
    }
    // A document that is not an object: kept as it is, for the loaders to refuse.
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element::<Value>()? {
            items.push(item);
        }
        Ok(BehaviourDocument {
            rest: Value::Array(items),
            states: None,
        })
    }
    fn visit_bool<E>(self, v: bool) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::Bool(v)))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::from(v)))
    }
    fn visit_u64<E>(self, v: u64) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::from(v)))
    }
    fn visit_f64<E>(self, v: f64) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::from(v)))
    }
    fn visit_str<E>(self, v: &str) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::from(v)))
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Self::plain(Value::Null))
    }
}

impl DocumentVisitor {
    fn plain(value: Value) -> BehaviourDocument {
        BehaviourDocument {
            rest: value,
            states: None,
        }
    }
}

struct StatesSeed {
    keep: bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for StatesSeed {
    type Value = Option<Vec<Option<StateRow>>>;
    fn deserialize<D: serde::de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for StatesSeed {
    type Value = Option<Vec<Option<StateRow>>>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("the list of state rows")
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut rows = Vec::with_capacity(seq.size_hint().unwrap_or(0).min(1 << 21));
        let mut instruments = Instruments::default();
        while let Some(row) = seq.next_element_seed(RowSeed {
            keep: self.keep,
            instruments: &mut instruments,
        })? {
            if self.keep {
                rows.push(row);
            }
        }
        Ok(self.keep.then_some(rows))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

/// One row: a list of cells read as [`state_row`] reads them, or skipped.
struct RowSeed<'a> {
    keep: bool,
    instruments: &'a mut Instruments,
}

impl<'de> serde::de::DeserializeSeed<'de> for RowSeed<'_> {
    type Value = Option<StateRow>;
    fn deserialize<D: serde::de::Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for RowSeed<'_> {
    type Value = Option<StateRow>;
    fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("a state row")
    }
    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        if !self.keep {
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
            return Ok(None);
        }
        let mut out = StateRow {
            ints: [0; 8],
            bools: [None; 2],
            instrument: None,
        };
        let mut index = 0;
        while let Some(cell) = seq.next_element::<Cell>()? {
            match (index, cell) {
                (4, Cell::Bool(v)) => out.bools[0] = Some(v),
                (7, Cell::Bool(v)) => out.bools[1] = Some(v),
                (8, Cell::Text(name)) => out.instrument = Some(self.instruments.intern(&name)),
                (0..=3 | 5 | 6, Cell::Int(v)) => out.ints[index] = v,
                _ => {}
            }
            index += 1;
        }
        Ok(Some(out))
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
        Ok(None)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }
    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }
}

/// One cell of a state row.
enum Cell {
    Int(i64),
    Bool(bool),
    Text(String),
    Other,
}

impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D: serde::de::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct CellVisitor;
        impl<'de> serde::de::Visitor<'de> for CellVisitor {
            type Value = Cell;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a JSON value")
            }
            fn visit_bool<E>(self, v: bool) -> Result<Cell, E> {
                Ok(Cell::Bool(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Cell, E> {
                Ok(Cell::Int(v))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Cell, E> {
                Ok(i64::try_from(v).map_or(Cell::Other, Cell::Int))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Cell, E> {
                Ok(Cell::Other)
            }
            fn visit_str<E>(self, v: &str) -> Result<Cell, E> {
                Ok(Cell::Text(v.to_owned()))
            }
            fn visit_unit<E>(self) -> Result<Cell, E> {
                Ok(Cell::Other)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Cell, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(Cell::Other)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Cell, A::Error> {
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(Cell::Other)
            }
        }
        d.deserialize_any(CellVisitor)
    }
}

/// `path` as the behaviours document: its state rows as [`StateRow`]s.
pub fn read_behaviours(path: &Path) -> io::Result<BehaviourDocument> {
    read(path)
}

/// `path` (`block-behaviours.json`) as the [`Value`] it is without its `states`
/// rows, for the readers that want the blocks, the fluids or the items only.
pub fn read_behaviours_without_states(path: &Path) -> io::Result<Value> {
    let bytes = read_bytes(path)?;
    let mut de = serde_json::Deserializer::from_slice(&bytes);
    let document = serde::de::DeserializeSeed::deserialize(DocumentSeed { keep_states: false }, &mut de)
        .and_then(|document| de.end().map(|()| document))
        .map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{}: {e}", path.display()),
            )
        })?;
    Ok(document.rest)
}

/// An I/O error whose message starts with the path it happened to.
fn named(path: &Path, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("{}: {error}", path.display()))
}

/// A path for tests: a fresh folder under the system temporary directory.
#[cfg(test)]
fn test_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("horizon-json-file-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parse_error_names_the_file() {
        let dir = test_dir("parse");
        let empty = dir.join("gameplay-facts.json");
        fs::write(&empty, b"").unwrap();
        let error = read::<serde_json::Value>(&empty).unwrap_err().to_string();
        assert!(error.contains("gameplay-facts.json"), "{error}");

        let broken = dir.join("block-tags.json");
        fs::write(&broken, br#"{"a": "#).unwrap();
        let error = read::<serde_json::Value>(&broken).unwrap_err().to_string();
        assert!(error.contains("block-tags.json"), "{error}");

        let missing = dir.join("attributes.json");
        let error = read::<serde_json::Value>(&missing).unwrap_err().to_string();
        assert!(error.contains("attributes.json"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }

    const DOCUMENT: &str = r#"{"blocks":[{"name":"a"}],"states":[[262143,5,0,3,true,1,2,false,"BASEDRUM"],[0,34,1,0,false,0,0,true,"HARP"],[1,2],"not a row",[-1,1.5,"x",null,1,0,0,0,7]],"fluids":["empty"]}"#;

    #[test]
    fn the_behaviour_rows_read_as_the_value_tree_read_them() {
        let typed: BehaviourDocument = serde_json::from_str(DOCUMENT).unwrap();
        let from_value = BehaviourDocument::from_value(serde_json::from_str(DOCUMENT).unwrap());
        assert_eq!(typed.states(), from_value.states());
        assert_eq!(typed.rest(), from_value.rest());
        assert_eq!(typed["blocks"][0]["name"], "a");
        assert_eq!(typed["fluids"][0], "empty");
        let rows = typed.states().unwrap();
        let tree: Value = serde_json::from_str(DOCUMENT).unwrap();
        for (row, cells) in rows.iter().zip(tree["states"].as_array().unwrap()) {
            let (Some(row), Some(cells)) = (row, cells.as_array()) else {
                assert!(row.is_none() && !cells.is_array());
                continue;
            };
            for column in 0..8 {
                let cell = cells.get(column);
                assert_eq!(row.int(column), cell.and_then(Value::as_i64).filter(|_| column != 4 && column != 7).unwrap_or(0), "column {column}");
                assert_eq!(row.unsigned(column), cell.and_then(Value::as_u64).filter(|_| column != 4 && column != 7).unwrap_or(0), "column {column}");
            }
            assert_eq!(row.flag(4), cells.get(4).and_then(Value::as_bool).unwrap_or(false));
            assert_eq!(row.flag(7), cells.get(7).and_then(Value::as_bool).unwrap_or(false));
            assert_eq!(row.instrument(), cells.get(8).and_then(Value::as_str));
        }
        assert_eq!(rows.len(), 5);
        assert!(rows[3].is_none());
        assert_eq!(rows[0].as_ref().unwrap().instrument(), Some("BASEDRUM"));
        assert!(rows[0].as_ref().unwrap().flag(4) && !rows[1].as_ref().unwrap().flag(4));
    }

    #[test]
    fn the_document_without_its_state_rows_keeps_the_rest() {
        let dir = test_dir("behaviours");
        let path = dir.join("block-behaviours.json");
        fs::write(&path, DOCUMENT).unwrap();
        let rest = read_behaviours_without_states(&path).unwrap();
        let mut expected: Value = serde_json::from_str(DOCUMENT).unwrap();
        expected.as_object_mut().unwrap().remove("states");
        assert_eq!(rest, expected);
        let document = read_behaviours(&path).unwrap();
        assert_eq!(document.states().unwrap().len(), 5);
        assert_eq!(*document.rest(), expected);
        // No state list, or something else in its place.
        for text in [r#"{"blocks":[]}"#, r#"{"blocks":[],"states":null}"#, r#"{"blocks":[],"states":{"a":[1]}}"#] {
            fs::write(&path, text).unwrap();
            assert!(read_behaviours(&path).unwrap().states().is_none(), "{text}");
        }
        fs::write(&path, b"{\"blocks\": ").unwrap();
        let error = read_behaviours_without_states(&path).unwrap_err().to_string();
        assert!(error.contains("block-behaviours.json"), "{error}");
        let _ = fs::remove_dir_all(&dir);
    }
}
