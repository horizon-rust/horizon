//! `horizon-mod-registry`: serves on `HOST`:`PORT` (default 0.0.0.0:8080). Configured by the
//! environment (see `Config::from_env`); keeps the ratings in `REGISTRY_DB`.
use std::net::SocketAddr;

use horizon_mod_registry::{App, Config, listen_address, router};

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    // `HOST`: the address to listen on (127.0.0.1 on the host, where only the Cloudflare Tunnel reaches it).
    // Read lossily, so a value that isn't Unicode is refused as one that doesn't parse, not taken as unset.
    let address =
        listen_address(|name| std::env::var_os(name).map(|v| v.to_string_lossy().into_owned()))
            .unwrap_or_else(|e| panic!("horizon-mod-registry: {e}"));
    let config = Config::from_env().unwrap_or_else(|e| panic!("horizon-mod-registry: {e}"));
    let repo = format!("{} as {}", config.github.repo, config.github.bot());
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .unwrap_or_else(|e| panic!("{address}: {e}"));
    // The address bound, not the one asked for: `PORT=0` gets a free port.
    let bound = listener.local_addr().unwrap_or(address);
    eprintln!("horizon-mod-registry: listening on {bound}, submitting to {repo}");
    let app = App::new(config).unwrap_or_else(|e| panic!("horizon-mod-registry: {e}"));
    axum::serve(
        listener,
        router(app).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await
    .unwrap_or_else(|e| panic!("{e}"));
}
