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

struct Out<'a, W: Write> {
    out: &'a mut W,
    first: bool,
}

impl<W: Write> Out<'_, W> {
    fn row(&mut self, row: &J) -> Result<()> {
        if !self.first {
            self.out.write_all(b",")?;
        }
        self.first = false;
        serde_json::to_writer(&mut *self.out, row)?;
        Ok(())
    }
}

fn write_rows<W: Write>(plan: &Plan, base: &[J], rows: &Rows, out: &mut W) -> Result<()> {
    out.write_all(b"[")?;
    let mut list = Out {
        out: &mut *out,
        first: true,
    };
    match rows {
        Rows::States {
            ids,
            gameplay,
            patch,
        } => {
            for row in base {
                list.row(row)?;
            }
            for b in &plan.blocks {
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
