//! Use a separate process because the game seals its hooks at the first event.
use horizon_client_lib::{last_server::LastServer, reconnect::HOOKS};
use horizon_hooks::{Hooks, Server, disconnect};

#[test]
fn a_native_menu_and_the_connection_share_one_retry_budget() {
    disconnect::register(&horizon_reconnect::HOOKS).unwrap();
    horizon_hooks::register(&HOOKS).unwrap();
    horizon_hooks::engine::seal();
    assert!(disconnect::register(&horizon_reconnect::HOOKS).is_err());

    let mut last = LastServer::default();
    let timeout =
        |last: &mut LastServer| last.ended("Timed out", Some("disconnect.timeout"), false);
    last.connecting("example.org", "A", false);
    assert!(timeout(&mut last).is_none());
    HOOKS.set_enabled(true);
    last.connecting("example.org", "A", false);
    assert_eq!(timeout(&mut last).unwrap().attempt, 1);
    last.connecting("example.org", "A", false);
    assert_eq!(timeout(&mut last).unwrap().attempt, 2);

    // Better Menu starts a fresh sequence by calling just these two methods.
    HOOKS.left();
    HOOKS.connecting(&Server::new("example.org", "A", false));
    assert_eq!(timeout(&mut last).unwrap().attempt, 1);
    last.left();
    assert!(timeout(&mut last).is_none());
}
