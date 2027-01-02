//! Windows: names from each module's PDB (pdb-addr2line), found through the module's CodeView record.

use std::fs::File;
use std::path::{Path, PathBuf};

use object::{Object, ObjectSection};
use pdb_addr2line::pdb::{FallibleIterator, PDB, SymbolData, SymbolIndex, SymbolTable};
use pdb_addr2line::{Context, ContextPdbData, TypeFormatterFlags};

use super::{Sym, SymbolQuality, Symbols, base_name, demangled};
use crate::eh::Loaded;

/// The PDB the linker wrote for the module at `path`: beside the module, then at the path its CodeView record names
/// when `follow_recorded` allows it. None when there is none that is the module's build (a stale PDB from another
/// one). With it, the module's functions from `.pdata` as (start, end) RVAs, sorted by start: every x64 function
/// that calls or saves a register has one, a leaf function doesn't.
fn pdb_for(path: &str, follow_recorded: bool) -> Option<(PDB<'static, File>, Vec<(u32, u32)>)> {
    let file = File::open(path).ok()?;
    // SAFETY: the mapping is read-only and dropped before this returns; a file truncated meanwhile could fault, which a profiler tolerates.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    let object = object::File::parse(&*map).ok()?;
    let codeview = object.pdb_info().ok()??;
    let guid = codeview.guid();
    let age = codeview.age();
    let recorded = PathBuf::from(String::from_utf8_lossy(codeview.path()).into_owned());
    // Beside the module first: that copy is the one a local build leaves there, while the recorded path is whatever
    // machine linked the binary, which may be gone, slow or a network share. A capture's startup probe passes false
    // and reads only the local copy, so opening it can never follow a build machine's path on the caller's thread.
    let mut candidates: Vec<PathBuf> = recorded
        .file_name()
        .map(|name| vec![Path::new(path).with_file_name(name)])
        .unwrap_or_default();
    if follow_recorded {
        candidates.push(recorded);
    }
    let pdb = candidates.into_iter().find_map(|p| {
        let mut pdb = PDB::open(File::open(p).ok()?).ok()?;
        let info = pdb.pdb_information().ok()?;
        let dbi_age = pdb.debug_information().ok().and_then(|dbi| dbi.age());
        same_build(guid, age, info.guid.to_bytes_le(), info.age, dbi_age).then_some(pdb)
    })?;
    let pdata = object
        .section_by_name(".pdata")
        .and_then(|s| s.data().ok())
        .unwrap_or_default();
    // RUNTIME_FUNCTION: begin, end, unwind info; the section's padding reads as empty entries.
    let mut functions: Vec<(u32, u32)> = pdata
        .as_chunks::<12>()
        .0
        .iter()
        .map(|e| {
            let word = |i: usize| u32::from_le_bytes([e[i], e[i + 1], e[i + 2], e[i + 3]]);
            (word(0), word(4))
        })
        .filter(|(start, end)| start < end)
        .collect();
    functions.sort_unstable();
    Some((pdb, functions))
}

/// Whether a PDB's metadata identifies the image's build: the same GUID, an info-stream age no older than the
/// image's, and, when the PDB's DBI header records one, an age equal to it. The linker writes that DBI age as the
/// image's and later tools bump only the info stream's age, so the DBI age is the exact link check; without one (old
/// PDBs) the info age is. Either way an older PDB with a matching GUID is another build.
fn same_build(
    guid: [u8; 16],
    age: u32,
    pdb_guid: [u8; 16],
    info_age: u32,
    dbi_age: Option<u32>,
) -> bool {
    pdb_guid == guid && info_age >= age && dbi_age.is_none_or(|dbi| dbi == age)
}

/// Whether any module in the PDB has line records. A build without debug info has none, nor procedure records: its
/// PDB names functions only through public symbols, and only those linked across codegen units.
fn has_lines(pdb: &mut PDB<'static, File>) -> bool {
    let Ok(dbi) = pdb.debug_information() else {
        return false;
    };
    let Ok(mut modules) = dbi.modules() else {
        return false;
    };
    while let Ok(Some(module)) = modules.next() {
        // `pdb` keeps a module's line-record size private, so read the records themselves: the first module that
        // has one answers.
        let Ok(Some(info)) = pdb.module_info(&module) else {
            continue;
        };
        let Ok(program) = info.line_program() else {
            continue;
        };
        let mut lines = program.lines();
        if matches!(lines.next(), Ok(Some(_))) {
            return true;
        }
    }
    false
}

/// The PDB's function public symbols by address. They carry the full path, which a line-tables-only build's procedure
/// records leave out, as the symbol table does for DWARF on Linux. Only the names asked for are read and demangled.
#[derive(Default)]
struct Publics {
    table: Option<SymbolTable<'static>>,
    by_rva: Vec<(u32, SymbolIndex)>,
}

impl Publics {
    fn read(pdb: &mut PDB<'static, File>) -> Self {
        let (Ok(map), Ok(table)) = (pdb.address_map(), pdb.global_symbols()) else {
            return Self::default();
        };
        let mut by_rva = Vec::new();
        let mut iter = table.iter();
        while let Ok(Some(symbol)) = iter.next() {
            if let Ok(SymbolData::Public(p)) = symbol.parse()
                && p.function
                && let Some(rva) = p.offset.to_rva(&map)
            {
                by_rva.push((rva.0, symbol.index()));
            }
        }
        by_rva.sort_unstable_by_key(|p| p.0);
        Self {
            table: Some(table),
            by_rva,
        }
    }

    /// The name of the public symbol at `rva`.
    fn name(&self, rva: u32) -> Option<String> {
        let at = self.by_rva.binary_search_by_key(&rva, |p| p.0).ok()?;
        let symbol = self
            .table
            .as_ref()?
            .iter_at(self.by_rva[at].1)
            .next()
            .ok()??;
        match symbol.parse() {
            Ok(SymbolData::Public(p)) => Some(demangled(&p.name.to_string())),
            _ => None,
        }
    }
}

/// A module's public symbols and its `.pdata` functions (see [`pdb_for`]).
#[derive(Default)]
struct Names {
    publics: Publics,
    functions: Vec<(u32, u32)>,
}

/// Runs `f` with the module's procedure, line and inline records and its other names. The records are None without a
/// matching PDB, or in one without line records: there pdb-addr2line would end each public symbol at the next one, and
/// so name a local function after its neighbour.
fn with_pdb<R>(path: &str, f: impl FnOnce(Option<&Context>, &Names) -> R) -> R {
    // Runs on the draining thread (or `symbol_quality`'s caller), never while a thread is suspended, so a slow file
    // here costs the capture its symbols, not a tick.
    let mut found = pdb_for(path, false);
    let names = found
        .as_mut()
        .map_or_else(Names::default, |(pdb, functions)| Names {
            publics: Publics::read(pdb),
            functions: std::mem::take(functions),
        });
    let data = found
        .as_mut()
        .and_then(|(pdb, _)| has_lines(pdb).then_some(pdb))
        .and_then(|pdb| ContextPdbData::try_from_pdb_ref(pdb).ok());
    // Names as Linux reports them: no argument list or return type.
    let flags = TypeFormatterFlags::NO_ARGUMENTS | TypeFormatterFlags::NO_FUNCTION_RETURN;
    let context = data
        .as_ref()
        .and_then(|d| d.make_context_with_formatter_flags(flags).ok());
    f(context.as_ref(), &names)
}

fn containing_function(functions: &[(u32, u32)], rva: u32) -> Option<u32> {
    functions
        .partition_point(|f| f.0 <= rva)
        .checked_sub(1)
        .map(|at| functions[at])
        .filter(|&(_, end)| rva < end)
        .map(|(start, _)| start)
}

fn keep_context_frames(containing: Option<u32>, fallback_start: Option<u32>) -> bool {
    containing.is_none() || containing == fallback_start
}

/// The frames at `rva`, innermost inlined function first; empty when the PDB names nothing there.
fn frames_at(context: Option<&Context>, names: &Names, rva: u64) -> Vec<Sym> {
    let Ok(rva) = u32::try_from(rva) else {
        return Vec::new();
    };
    let found = context.and_then(|c| c.find_frames(rva).ok().flatten());
    // The `.pdata` function containing `rva`, whose start its public symbol is named at. In a PDB where the module
    // has no procedure records, pdb-addr2line falls back to the preceding public symbol within the section
    // contribution, and that start can belong to another function: `.pdata` has this one's.
    let containing = containing_function(&names.functions, rva);
    let fallback_start = found.as_ref().map(|f| f.start_rva);
    let mut frames: Vec<Sym> = found.map_or_else(Vec::new, |f| {
        f.frames
            .into_iter()
            .map(|frame| Sym {
                name: frame.function.as_deref().map(demangled).unwrap_or_default(),
                file: frame.file.as_deref().map(base_name),
                line: frame.line.unwrap_or(0),
            })
            .collect()
    });
    if !keep_context_frames(containing, fallback_start) {
        frames.clear();
    }
    let start = containing.or(fallback_start);
    // The public symbol at the function's start. Without a `.pdata` entry (a leaf function can lack one) the start
    // pdb-addr2line reported is all there is.
    let public = start.and_then(|start| names.publics.name(start));
    if let Some(name) = public {
        match frames.last_mut() {
            Some(outer) => outer.name = name,
            None => frames.push(Sym {
                name,
                file: None,
                line: 0,
            }),
        }
    }
    frames
}

/// How well [`super::symbolize`] can name the functions of the running executable. Reads only the local PDB's modules
/// and their line records, none of its symbols and no build machine's recorded path: a capture asks at its start.
pub fn symbol_quality() -> SymbolQuality {
    let Some((mut pdb, _)) = std::env::current_exe()
        .ok()
        .and_then(|exe| pdb_for(exe.to_str()?, false))
    else {
        return SymbolQuality::None;
    };
    match has_lines(&mut pdb) {
        true => SymbolQuality::Dwarf,
        false => SymbolQuality::Symtab,
    }
}

pub(super) fn resolve_module(module: &Loaded, addrs: &[u64], out: &mut Symbols) {
    with_pdb(&module.path, |context, names| {
        for &addr in addrs {
            let rva = addr.wrapping_sub(module.base);
            let mut frames = frames_at(context, names, rva);
            if frames.is_empty() {
                frames.push(Sym {
                    name: String::new(),
                    file: None,
                    line: 0,
                });
            }
            for frame in &mut frames {
                if frame.name.is_empty() {
                    frame.name = format!("[{} 0x{rva:x}]", base_name(&module.path));
                }
            }
            out.frames.insert(addr, frames);
            out.offsets.insert(addr, rva);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{containing_function, keep_context_frames, same_build};

    #[test]
    fn a_pdb_is_the_images_build_only_with_its_guid_and_age() {
        let guid = [7; 16];
        assert!(same_build(guid, 9, guid, 9, Some(9)));
        // Postprocessing bumps the info stream's age, not the DBI header's; an old PDB may have no DBI age.
        assert!(same_build(guid, 9, guid, 10, Some(9)));
        assert!(same_build(guid, 9, guid, 10, None));
        // An older PDB with the same GUID is another build.
        assert!(!same_build(guid, 9, guid, 8, Some(8)));
        assert!(!same_build(guid, 9, guid, 8, None));
        // So is one whose DBI age is not the image's, whatever its info age says.
        assert!(!same_build(guid, 9, guid, 9, Some(8)));
        assert!(!same_build(guid, 9, guid, 10, Some(8)));
        // A different GUID never matches.
        assert!(!same_build(guid, 9, [8; 16], 9, Some(9)));
    }

    #[test]
    fn a_pdata_function_rejects_a_preceding_public_fallback_frame() {
        let functions = [(100, 150), (200, 250)];
        assert_eq!(containing_function(&functions, 220), Some(200));
        assert!(!keep_context_frames(Some(200), Some(100)));
        assert!(keep_context_frames(Some(200), Some(200)));
        assert!(keep_context_frames(None, Some(100)));
    }
}
