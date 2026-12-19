//! The per-state NBT tables written as bytes, never as tags.
//!
//! A full Homestead set is about a million block states, and every NBT table
//! lists each of them (`states`). Rebuilding that list as `Tag`s costs a
//! compound, a string and a property map per state: millions of small heap
//! allocations that alone ran an 11 GB phone out of memory. Here the rows the
//! mods add are encoded straight into the output. Each template row is split
//! once into raw byte runs, the block's `id` and its `properties` map, and a
//! state is those runs with the block's id and the merged properties copied
//! in. Nothing is allocated per state, and the file is written as it is
//! encoded, so a table holds only its original rows in memory.
//!
//! The bytes are the ones `nbt::write_named` writes for the tree
//! [`Plan::nbt`] builds (the tests in `mod_content_tables_memory_tests.rs`
//! compare them).
use super::*;
use std::collections::HashMap;
use std::io::Write;

/// An output the encoder writes to, counting its bytes against the tables' cap.
pub(super) struct Sink<W: Write> {
    out: W,
    written: u64,
    cap: u64,
}

impl<W: Write> Sink<W> {
    pub(super) fn new(out: W) -> Self {
        Self::with_cap(out, Limits::tables().max_bytes as u64)
    }
    pub(super) fn with_cap(out: W, cap: u64) -> Self {
        Self {
            out,
            written: 0,
            cap,
        }
    }
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.written += bytes.len() as u64;
        if self.written > self.cap {
            return Err("byte limit exceeded".into());
        }
        self.out.write_all(bytes)?;
        Ok(())
    }
    pub(super) fn finish(mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }
}

/// `name`'s entry as a compound holds it: the type byte, the name and the payload.
fn entry_bytes(name: &JavaString, tag: Tag) -> Result<Vec<u8>> {
    let root = nbt::NamedTag {
        name: JavaString::default(),
        tag: Tag::Compound(Compound::from([(name.clone(), tag)])),
    };
    let mut bytes = nbt::write_named(&root, Limits::tables()).map_err(|e| e.to_string())?;
    // The root's type and empty name come off the front, its end tag off the back.
    bytes.pop();
    bytes.drain(..3);
    Ok(bytes)
}

/// A row as a list holds it: its entries, then the end tag.
fn row_bytes(row: &Tag) -> Result<Vec<u8>> {
    let root = nbt::NamedTag {
        name: JavaString::default(),
        tag: row.clone(),
    };
    let mut bytes = nbt::write_named(&root, Limits::tables()).map_err(|e| e.to_string())?;
    bytes.drain(..3);
    Ok(bytes)
}

/// Whether `list` can be streamed: rows are compounds, none of them the
/// wrapper a mixed list uses.
fn streamable(list: &[Tag]) -> bool {
    let wrapper = JavaString::default();
    !list.is_empty()
        && list
            .iter()
            .all(|row| matches!(row, Tag::Compound(c) if !c.contains_key(&wrapper)))
}

/// Whether every `states` list `Plan::nbt` would grow in `tag` can be streamed.
pub(super) fn can_stream(plan: &Plan, tag: &Tag) -> bool {
    fn walk(plan: &Plan, c: &Compound) -> bool {
        c.iter().all(|(key, value)| match value {
            Tag::List(list) if key.to_string_lossy() == "states" && list.len() == plan.states => {
                streamable(list)
            }
            Tag::Compound(inner) => walk(plan, inner),
            _ => true,
        })
    }
    matches!(tag, Tag::Compound(root) if walk(plan, root))
}

/// One piece of a template row's encoding.
enum Piece {
    Raw(Vec<u8>),
    /// The `id` entry: the block's.
    Id,
    /// The `properties` entry: the template's, with the combination's on top.
    Props,
}

/// A template state's row, split where a block's row differs.
struct Template {
    pieces: Vec<Piece>,
    /// Whether the row has a `properties` compound of its own.
    has_props: bool,
    /// Its properties, sorted, each as an encoded entry.
    props: Vec<(JavaString, Vec<u8>)>,
}

impl Template {
    fn new(row: &Tag) -> Result<Self> {
        let Tag::Compound(entries) = row else {
            return Err("a state row is not a compound".into());
        };
        let (id, properties) = (JavaString::from("id"), JavaString::from("properties"));
        let has_props = matches!(entries.get(&properties), Some(Tag::Compound(_)));
        // A row with no `properties` at all gets one where the key sorts.
        let absent = !entries.contains_key(&properties);
        let (mut pieces, mut raw, mut props) = (Vec::new(), Vec::new(), Vec::new());
        let flush = |pieces: &mut Vec<Piece>, raw: &mut Vec<u8>| {
            if !raw.is_empty() {
                pieces.push(Piece::Raw(std::mem::take(raw)));
            }
        };
        let mut placed = false;
        for (key, value) in entries {
            if absent && !placed && *key > properties {
                flush(&mut pieces, &mut raw);
                pieces.push(Piece::Props);
                placed = true;
            }
            if *key == id {
                flush(&mut pieces, &mut raw);
                pieces.push(Piece::Id);
            } else if *key == properties
                && let Tag::Compound(map) = value
            {
                flush(&mut pieces, &mut raw);
                pieces.push(Piece::Props);
                for (name, value) in map {
                    props.push((name.clone(), entry_bytes(name, value.clone())?));
                }
            } else {
                raw.extend(entry_bytes(key, value.clone())?);
            }
        }
        if absent && !placed {
            flush(&mut pieces, &mut raw);
            pieces.push(Piece::Props);
        }
        flush(&mut pieces, &mut raw);
        Ok(Self {
            pieces,
            has_props,
            props,
        })
    }
}

/// A block's rows: what differs between its states, encoded once.
struct BlockRows {
    id: Vec<u8>,
    /// Every distinct (property, value) of its combinations, as encoded entries.
    pairs: Vec<(JavaString, Vec<u8>)>,
    /// Each combination's pairs, sorted by property, one per property (the last
    /// one declared wins): `combo_at[i]..combo_at[i + 1]` of `combo_pairs`.
    combo_pairs: Vec<u32>,
    combo_at: Vec<u32>,
}

impl BlockRows {
    fn new(b: &NewBlock) -> Result<Self> {
        let id = entry_bytes(&"id".into(), Tag::String(b.decl.id.as_str().into()))?;
        let mut pairs: Vec<(JavaString, Vec<u8>)> = Vec::new();
        let mut known: HashMap<(&str, &str), u32> = HashMap::new();
        let mut combo_pairs = Vec::new();
        let mut combo_at = vec![0];
        let mut row: Vec<u32> = Vec::new();
        for combo in &b.combos {
            row.clear();
            for (name, value) in combo {
                let at = match known.get(&(name.as_str(), value.as_str())) {
                    Some(&at) => at,
                    None => {
                        let key = JavaString::from(name.as_str());
                        let bytes =
                            entry_bytes(&key, Tag::String(JavaString::from(value.as_str())))?;
                        pairs.push((key, bytes));
                        let at = pairs.len() as u32 - 1;
                        known.insert((name, value), at);
                        at
                    }
                };
                row.push(at);
            }
            // `Compound::insert` in declaration order: a later value replaces an
            // earlier one. Reversed and stably sorted, the first of a key is the last declared.
            row.reverse();
            row.sort_by(|a, b| pairs[*a as usize].0.cmp(&pairs[*b as usize].0));
            row.dedup_by(|b, a| pairs[*a as usize].0 == pairs[*b as usize].0);
            combo_pairs.extend_from_slice(&row);
            combo_at.push(combo_pairs.len() as u32);
        }
        Ok(Self {
            id,
            pairs,
            combo_pairs,
            combo_at,
        })
    }
    fn combo(&self, at: u32) -> &[u32] {
        let (from, to) = (self.combo_at[at as usize], self.combo_at[at as usize + 1]);
        &self.combo_pairs[from as usize..to as usize]
    }
}

/// Writes a `states` list: its own rows, then the ones the plan's blocks add.
fn write_states<W: Write>(
    plan: &Plan,
    name: &JavaString,
    list: Vec<Tag>,
    out: &mut Sink<W>,
) -> Result<()> {
    let added: usize = plan.row_blocks().map(|b| b.order.len()).sum();
    // The extended blocks' own rows gain their properties as they are written; the rows the
    // templates are made from stay as they were, so a mod block that names an extended
    // block as its template does not get the extension's properties.
    let mut edited: std::collections::HashMap<usize, Tag> = std::collections::HashMap::new();
    for b in &plan.extensions {
        for id in b.rename.states.clone() {
            let mut row = list[id as usize].clone();
            set_nbt_properties(&mut row, &b.combos[0]);
            edited.insert(id as usize, row);
        }
    }
    let count = i32::try_from(list.len() + added).map_err(|_| "collection too long")?;
    // A list of one empty row, cut before its count and its row's end tag: the
    // entry's type and name and the rows' type.
    let mut head = entry_bytes(name, Tag::List(vec![Tag::Compound(Compound::new())]))?;
    head.truncate(head.len() - 5);
    head.extend_from_slice(&count.to_be_bytes());
    out.put(&head)?;
    for (at, row) in list.iter().enumerate() {
        out.put(&row_bytes(edited.get(&at).unwrap_or(row))?)?;
    }
    let mut properties_head = entry_bytes(&"properties".into(), Tag::Compound(Compound::new()))?;
    properties_head.pop();
    let mut templates: Vec<Option<Template>> = (0..list.len()).map(|_| None).collect();
    for b in plan.row_blocks() {
        let rows = BlockRows::new(b)?;
        for &(state, combo) in &b.order {
            let at = (b.rename.states.start + state) as usize;
            let Some(slot) = templates.get_mut(at) else {
                return Err(format!("state {at} is outside the table").into());
            };
            if slot.is_none() {
                *slot = Some(Template::new(&list[at])?);
            }
            let Some(template) = slot.as_ref() else {
                continue;
            };
            let extra = rows.combo(combo);
            for piece in &template.pieces {
                match piece {
                    Piece::Raw(bytes) => out.put(bytes)?,
                    Piece::Id => out.put(&rows.id)?,
                    Piece::Props => {
                        if !template.has_props && extra.is_empty() {
                            continue;
                        }
                        out.put(&properties_head)?;
                        let (mut i, mut j) = (0, 0);
                        loop {
                            let own = template.props.get(i);
                            let new = extra.get(j).map(|&p| &rows.pairs[p as usize]);
                            match (own, new) {
                                (None, None) => break,
                                (Some(own), None) => {
                                    out.put(&own.1)?;
                                    i += 1;
                                }
                                (None, Some(new)) => {
                                    out.put(&new.1)?;
                                    j += 1;
                                }
                                (Some(own), Some(new)) => match own.0.cmp(&new.0) {
                                    std::cmp::Ordering::Less => {
                                        out.put(&own.1)?;
                                        i += 1;
                                    }
                                    std::cmp::Ordering::Greater => {
                                        out.put(&new.1)?;
                                        j += 1;
                                    }
                                    std::cmp::Ordering::Equal => {
                                        out.put(&new.1)?;
                                        (i, j) = (i + 1, j + 1);
                                    }
                                },
                            }
                        }
                        out.put(&[0])?;
                    }
                }
            }
            out.put(&[0])?;
        }
    }
    Ok(())
}

fn write_compound<W: Write>(plan: &Plan, c: Compound, out: &mut Sink<W>) -> Result<()> {
    for (name, value) in c {
        match value {
            Tag::List(list) if name.to_string_lossy() == "states" && list.len() == plan.states => {
                write_states(plan, &name, list, out)?;
            }
            Tag::Compound(inner) => {
                let mut head = entry_bytes(&name, Tag::Compound(Compound::new()))?;
                head.pop();
                out.put(&head)?;
                write_compound(plan, inner, out)?;
            }
            other => out.put(&entry_bytes(&name, other)?)?,
        }
    }
    out.put(&[0])
}

/// Writes `named`, whose `states` lists [`Plan::nbt_keeping_states`] left as they were, with each
/// grown by the plan's blocks: the bytes of `nbt::write_named` for the tree `Plan::nbt` builds.
pub(super) fn write_named<W: Write>(
    plan: &Plan,
    named: nbt::NamedTag,
    out: &mut Sink<W>,
) -> Result<()> {
    let Tag::Compound(root) = named.tag else {
        return Err("a table's root is not a compound".into());
    };
    // The root's type and name, then its entries.
    let mut head = entry_bytes(&named.name, Tag::Compound(Compound::new()))?;
    head.pop();
    out.put(&head)?;
    write_compound(plan, root, out)
}
