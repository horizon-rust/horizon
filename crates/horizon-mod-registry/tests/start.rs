//! The binary at its start: the address its start line names, and the `HOST` and `PORT` it refuses.
use std::io::{BufRead, BufReader, Read};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The service started with this `HOST` and `PORT`; stopped when the test ends, however it ends.
struct Started(Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start(host: &str, port: &str) -> Started {
    let child = Command::new(env!("CARGO_BIN_EXE_horizon-mod-registry"))
        .env("HOST", host)
        .env("PORT", port)
        // What `Config::from_env` wants, none of it real: nothing is sent to GitHub at the start.
        .env("REGISTRY_PUBLIC_URL", "http://localhost:4173")
        .env(
            "REGISTRY_SESSION_KEY",
            "not-a-key-only-for-this-test-0123456789",
        )
        .env("GITHUB_CLIENT_ID", "test-client")
        .env("GITHUB_CLIENT_SECRET", "test-secret")
        .env("GITHUB_BOT_TOKEN", "test-token")
        .env("REGISTRY_DB", ":memory:")
        .env_remove("REGISTRY_APP_ID")
        .env_remove("REGISTRY_APP_INSTALLATION_ID")
        .env_remove("REGISTRY_APP_KEY_FILE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    Started(child)
}

/// The start line names the address bound, host and port (it named the port alone, so a `HOST` that
/// fell back to every interface didn't show): asked for a free port on 127.0.0.1, it prints that
/// address with the port it got, and a connection to it is taken.
#[test]
fn the_start_line_names_the_address_bound() {
    let mut service = start("127.0.0.1", "0");
    let line = BufReader::new(service.0.stderr.take().unwrap())
        .lines()
        .map_while(Result::ok)
        .find(|line| line.contains("listening on "))
        .expect("a start line");
    let address: SocketAddr = line
        .split("listening on ")
        .nth(1)
        .and_then(|rest| rest.split(',').next())
        .and_then(|address| address.parse().ok())
        .unwrap_or_else(|| panic!("no address in {line:?}"));
    assert_eq!(address.ip(), IpAddr::from([127, 0, 0, 1]), "{line}");
    assert_ne!(address.port(), 0, "{line}");
    TcpStream::connect(address).unwrap_or_else(|e| panic!("{address}: {e}"));
}

/// A `HOST` or `PORT` that does not parse stops the service at its start with the variable and the
/// value named (it listened on 0.0.0.0, or on 8080, without a word).
#[test]
fn a_host_or_port_that_does_not_parse_stops_the_start() {
    for (host, port, name, value) in [
        ("localhost", "0", "HOST", "localhost"),
        ("127.0.0.1", "80a", "PORT", "80a"),
    ] {
        let mut service = start(host, port);
        let deadline = Instant::now() + Duration::from_secs(30);
        let status = loop {
            if let Some(status) = service.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "still running with {name}={value}"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        let mut said = String::new();
        let _ = service.0.stderr.take().unwrap().read_to_string(&mut said);
        assert!(
            !status.success() && said.contains(name) && said.contains(value),
            "{name}={value}: {status}: {said}"
        );
    }
}
