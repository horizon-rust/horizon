//! Batch front end for tools/ci/mod_catalog.py. No package code executes here.
//! Read the candidate once and each distinct guest SDK at most once.
use horizon_mod_package::manifest::{WASM_DENIED_CALLS, WasmImports, inspect_wasm_imports};
use mod_surface::Surface;
use mod_surface::boundary::{Boundary, COMPATIBLE_CORES};
use mod_surface::uses::{Fit, UsesTable, fits_batch};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read};
use std::path::Path;

fn wasm(
    row: &Value,
    target: &Boundary,
    sources: &mut BTreeMap<String, Option<Boundary>>,
    dir: &Path,
    target_id: &str,
    table: Option<&UsesTable>,
) -> Result<Option<String>, String> {
    let calls: BTreeSet<String> =
        serde_json::from_value(row["imports"].clone()).map_err(|e| e.to_string())?;
    let imports = WasmImports {
        denied_calls: calls
            .iter()
            .filter(|k| WASM_DENIED_CALLS.contains(&k.as_str()))
            .cloned()
            .collect(),
        calls,
        ..Default::default()
    };
    let uses = table.map(UsesTable::calls);
    let by_use = target.loads.as_ref().is_some_and(|l| l.unused_calls);
    if let Some(key) = imports
        .refused_calls(uses.as_ref().filter(|_| by_use))
        .first()
    {
        return Ok(Some(format!("blocked Wasm import {key}")));
    }
    let sdk = row["sdk"].as_str().ok_or("missing Wasm SDK pin")?;
    if sdk.len() != 40 || !sdk.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid Wasm SDK pin".into());
    }
    let built = sources.entry(sdk.into()).or_insert_with(|| {
        Boundary::read(&std::fs::read(dir.join(format!("{sdk}.json"))).ok()?).ok()
    });
    if let Some(built) = built {
        return Ok(imports.mismatch(sdk, built, target, uses.as_ref()));
    }
    // Some releases predate calls.json. Two different known compiled cores on a
    // build with no backward reader already establish a transport mismatch.
    let core = |id: &str| {
        COMPATIBLE_CORES
            .iter()
            .find(|c| c.sdks.contains(&id))
            .map(|c| c.compiled)
    };
    if target.loads.is_none() && matches!((core(sdk),core(target_id)),(Some(a),Some(b)) if a!=b) {
        return Ok(Some("different Wasm transport layout".into()));
    }
    Err(format!("no calls.json for {}", &sdk[..7]))
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["imports"] {
        let mut bytes = Vec::new();
        io::stdin().take(64 << 20).read_to_end(&mut bytes)?;
        let imports = inspect_wasm_imports(&bytes).map_err(|e| e.to_string())?;
        println!("{}", json!(imports.calls));
        return Ok(());
    }
    let [surface, calls, sources, target_id] = &args[..] else {
        return Err("expected SURFACE CALLS SDK_CALLS_DIR COMMIT".into());
    };
    let target = Surface::read(&std::fs::read(surface)?).map_err(|e| e.to_string())?;
    let calls = Boundary::read(&std::fs::read(calls)?)?;
    let rows: BTreeMap<String, Value> = serde_json::from_reader(io::stdin())?;
    let mut answers = BTreeMap::new();
    let mut native = BTreeMap::new();
    let mut boundaries = BTreeMap::new();
    for (id, row) in rows {
        let table = if let Some(path) = row["table"].as_str() {
            match UsesTable::read(&std::fs::read(path)?) {
                Ok(table) if !table.entries.is_empty() => Some(table),
                _ => {
                    answers.insert(id, json!({"unknown":"empty or unreadable uses.json"}));
                    continue;
                }
            }
        } else {
            None
        };
        if row.get("imports").is_some() {
            let result = wasm(
                &row,
                &calls,
                &mut boundaries,
                Path::new(sources),
                target_id,
                table.as_ref(),
            );
            answers.insert(
                id,
                match result {
                    Ok(reason) => json!({"reason":reason}),
                    Err(message) => json!({"unknown":message}),
                },
            );
        } else if let Some(table) = table {
            native.insert(id, table);
        }
    }
    let fits = fits_batch(
        native.values().map(|t| &t.entries),
        &target,
        &BTreeMap::new(),
    );
    for (id, fit) in native.keys().zip(fits) {
        let reasons: Vec<_> = match fit {
            Fit::Fits => vec![],
            Fit::DoesNotFit(changes) => changes.iter().map(|m| format!("{m} [{}]", m.id)).collect(),
        };
        answers.insert(
            id.clone(),
            json!({"reason":reasons.first(),"changes":reasons}),
        );
    }
    println!("{}", serde_json::to_string(&answers)?);
    Ok(())
}
