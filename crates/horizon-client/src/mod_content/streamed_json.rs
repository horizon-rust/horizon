//! The per-state JSON tables written row by row, never as one tree.
//!
//! `facts.json`, `gameplay-facts.json` and the other tables that list every
//! block state hold about a thousand bytes a state as JSON and several times
//! that as a tree. With a million states from the mods the tree is gigabytes
//! of small allocations. [`Plan::json_streamed`] leaves the lists the mods'
//! rows go on as they are and records them as [`Deferred`]; [`write`] then
//! serialises the document as `serde_json::to_vec` would, building each row
//! from its template state just before it writes it.
use super::*;
use std::io::Write;

/// The rows that go in a list.
pub(super) enum Rows {
    /// After the list's own rows: one per state of each new block.
    States {
        ids: bool,
        gameplay: bool,
        patch: block_rules::RowPatch,
    },
    /// Instead of a block's own list in `model-states.json`: its states with
    /// the declared properties set.
    Model(usize),
    /// Instead of a block's own list in `render-definitions.json`: its state ids.
    Render(usize),
    /// After a vanilla block's own list in `model-states.json`: the extension's added states
    /// (`plan.extensions[at]`); the block's own states gain the properties at their defaults.
    ModelExtension(usize),
    /// After a vanilla block's own list in `render-definitions.json`: the added state ids.
    RenderExtension(usize),
}

/// A list of the document and the rows the plan puts in it.
pub(super) struct Deferred {
    path: Vec<String>,
    rows: Rows,
}

impl Deferred {
    /// The rows of every new block, after the list at `path` (`/`-separated, "" the document).
    pub(super) fn appending(
        path: &str,
        ids: bool,
        gameplay: bool,
        patch: block_rules::RowPatch,
    ) -> Self {
        Self {
            path: path
                .split('/')
                .filter(|part| !part.is_empty())
                .map(str::to_owned)
                .collect(),
            rows: Rows::States {
                ids,
                gameplay,
                patch,
            },
        }
    }

    /// The states of block `at`, in place of its list `states` in the entry of `block_id`.
    pub(super) fn extending(block_id: &str, at: usize, model: bool) -> Self {
        Self {
            path: vec![block_id.to_owned(), "states".to_owned()],
            rows: if model {
                Rows::ModelExtension(at)
            } else {
                Rows::RenderExtension(at)
            },
        }
    }
    pub(super) fn replacing(block_id: &str, at: usize, model: bool) -> Self {
        Self {
            path: vec![block_id.to_owned(), "states".to_owned()],
            rows: if model {
                Rows::Model(at)
            } else {
                Rows::Render(at)
            },
        }
    }
}

/// The rows of a list as they are written, a row after another.
struct Out<'a, W: Write> {
    out: &'a mut W,
    first: bool,
    /// Set for the gameplay table: a row that repeats an earlier one (all but
    /// its `id`) is written as [`LIKE`] that row (`horizon_world::json_file`), see [`Repeats`].
    repeats: Option<Repeats>,
}

use horizon_world::json_file::LIKE;

/// What the rows written so far looked like, to find the ones that repeat.
#[derive(Default)]
struct Repeats {
    /// A digest of a written row from its first key after `id` on, and the position of the first row that had it.
    first: std::collections::HashMap<[u8; 16], u32>,
    rows: u32,
    buffer: Vec<u8>,
}

impl Repeats {
    /// The next row, of state `id`, as it is written: the row, or its `like` stub.
    fn encode(&mut self, id: u32, row: &J) -> Result<&[u8]> {
        use sha2::{Digest, Sha256};
        self.buffer.clear();
        serde_json::to_writer(&mut self.buffer, row)?;
        let head = format!("{{\"id\":{id},");
        // A row with its id elsewhere is written as it is.
        let position = self.rows;
        self.rows += 1;
        let Some(body) = self.buffer.strip_prefix(head.as_bytes()) else {
            return Ok(&self.buffer);
        };
        let digest: [u8; 32] = Sha256::digest(body).into();
        let key: [u8; 16] = digest[..16].try_into().unwrap_or_default();
        match self.first.entry(key) {
            std::collections::hash_map::Entry::Occupied(first) => {
                let like = format!("{{\"id\":{id},\"{LIKE}\":{}}}", first.get());
                self.buffer.clear();
                self.buffer.extend_from_slice(like.as_bytes());
            }
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(position);
            }
        }
        Ok(&self.buffer)
    }
}

impl<W: Write> Out<'_, W> {
    fn row(&mut self, row: &J) -> Result<()> {
        if !self.first {
            self.out.write_all(b",")?;
        }
        self.first = false;
        if let Some(repeats) = &mut self.repeats
            && let Some(id) = row.get("id").and_then(J::as_u32)
        {
            self.out.write_all(repeats.encode(id, row)?)?;
            return Ok(());
        }
        serde_json::to_writer(&mut *self.out, row)?;
        Ok(())
    }
}

fn write_rows<W: Write>(plan: &Plan, base: &[J], rows: &Rows, out: &mut W) -> Result<()> {
    out.write_all(b"[")?;
    let mut list = Out {
        out: &mut *out,
        first: true,
        repeats: matches!(rows, Rows::States { gameplay: true, .. }).then(Repeats::default),
    };
    match rows {
        Rows::States {
            ids,
            gameplay,
            patch,
        } => {
            for (id, row) in base.iter().enumerate() {
                match plan.extension_defaults(id as u32) {
                    Some(combo) => {
                        let mut row = row.clone();
                        set_state_properties(&mut row, combo);
                        list.row(&row)?;
                    }
                    None => list.row(row)?,
                }
            }
            for b in plan.row_blocks() {
                let renames = plan.renames(b);
                for (index, (id, combo)) in b.state_combinations().enumerate() {
                    let template = base
                        .get(id as usize)
                        .ok_or_else(|| format!("state {id} is outside the table"))?;
                    let row = plan
                        .state_row(b, &renames, template, index, combo, *ids, *gameplay, *patch)?;
                    list.row(&row)?;
                }
            }
        }
        Rows::Model(at) => {
            let b = &plan.blocks[*at];
            for (id, combo) in b.state_combinations() {
                let mut state = base
                    .get((id - b.rename.states.start) as usize)
                    .ok_or("model states do not match the template")?
                    .clone();
                for (name, value) in combo {
                    state.set(name, J::Str(value.clone()));
                }
                list.row(&state)?;
            }
        }
        Rows::Render(at) => {
            let b = &plan.blocks[*at];
            for index in 0..b.order.len() {
                list.row(&J::Num((b.rename.first + index as u32).into()))?;
            }
        }
        Rows::ModelExtension(at) => {
            let b = &plan.extensions[*at];
            for state in base {
                let mut state = state.clone();
                for (name, value) in &b.combos[0] {
                    state.set(name, J::Str(value.clone()));
                }
                list.row(&state)?;
            }
            for (id, combo) in b.state_combinations() {
                let mut state = base
                    .get((id - b.rename.states.start) as usize)
                    .ok_or("model states do not match the template")?
                    .clone();
                for (name, value) in combo {
                    state.set(name, J::Str(value.clone()));
                }
                list.row(&state)?;
            }
        }
        Rows::RenderExtension(at) => {
            let b = &plan.extensions[*at];
            for state in base {
                list.row(state)?;
            }
            for index in 0..b.order.len() {
                list.row(&J::Num((b.rename.first + index as u32).into()))?;
            }
        }
    }
    out.write_all(b"]")?;
    Ok(())
}

fn write_node<W: Write>(
    plan: &Plan,
    node: &J,
    path: &mut Vec<String>,
    deferred: &[Deferred],
    depth: usize,
    out: &mut W,
) -> Result<()> {
    if let (J::Arr(base), Some(d)) = (node, deferred.iter().find(|d| d.path == *path)) {
        return write_rows(plan, base, &d.rows, out);
    }
    match node {
        J::Obj(entries) if path.len() < depth => {
            out.write_all(b"{")?;
            for (i, (key, value)) in entries.iter().enumerate() {
                if i > 0 {
                    out.write_all(b",")?;
                }
                serde_json::to_writer(&mut *out, key)?;
                out.write_all(b":")?;
                path.push(key.clone());
                write_node(plan, value, path, deferred, depth, out)?;
                path.pop();
            }
            out.write_all(b"}")?;
            Ok(())
        }
        other => Ok(serde_json::to_writer(out, other)?),
    }
}

/// Writes `doc` as `serde_json::to_vec` would after [`Plan::json`] had built every row.
pub(super) fn write<W: Write>(
    plan: &Plan,
    doc: &J,
    deferred: &[Deferred],
    out: &mut W,
) -> Result<()> {
    let depth = deferred.iter().map(|d| d.path.len()).max().unwrap_or(0);
    write_node(plan, doc, &mut Vec::new(), deferred, depth, out)
}
