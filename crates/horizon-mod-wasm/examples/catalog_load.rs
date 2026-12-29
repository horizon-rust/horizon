//! Load an installed package through the game loader in a disposable CI container.
//! The caller supplies exactly one installation and the game's own shared std.
use horizon_mod_package::selection::LaunchArguments;
use horizon_mod_wasm::{Refusal, compile_child, load_installed};
use serde_json::json;

fn main() {
    if let Some(code) = compile_child(std::env::args_os().skip(1)) {
        std::process::exit(code);
    }
    horizon_guest_stack::run_on_guest_stack(load);
}

fn load() {
    let id = std::env::args().nth(1).expect("requested package id");
    let cwd = std::env::current_dir().unwrap();
    let launch = LaunchArguments::parse(std::iter::empty(), &cwd, &cwd, None).unwrap();
    let (loaded, _) = load_installed(&launch, &cwd, &[], &[], &[]);
    let result = if let Some((_, why)) = loaded.refused.iter().find(|(name, _)| name == &id) {
        let status = match why {
            Refusal::Layout { .. } | Refusal::Call { .. } | Refusal::Denied { .. } => "failed",
            Refusal::Runtime(detail) if detail.contains("which no earlier member has") => "failed",
            _ => "unavailable",
        };
        json!({"id":id,"status":status,"diagnostic":why.to_string()})
    } else if loaded.manifests().any(|m| m.id == id) {
        json!({"id":id,"status":"built","diagnostic":""})
    } else {
        json!({"id":id,"status":"unavailable","diagnostic":"package absent from loaded manifests"})
    };
    println!("{result}");
}
