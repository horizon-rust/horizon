//! Links the pthread key functions to `src/thread_keys.rs`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(horizon_key_library)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        for function in ["key_create", "key_delete", "getspecific", "setspecific"] {
            println!("cargo:rustc-link-arg-cdylib=-Wl,--wrap=pthread_{function}");
        }
    }
}
