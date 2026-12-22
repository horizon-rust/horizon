# Browser gateway

A prototype WebSocket gateway for a future browser client: a browser connects over WebSocket
(`ws://`, or `wss://` through a TLS-terminating reverse proxy), and the gateway tunnels that
connection to a Minecraft server the owner has allowlisted. It is not a general proxy: a client
never names a destination, and a path that is not in the allowlist is refused.

It is off by default, in a build without the feature and in a server that never runs the command.

## Build and run

```sh
cargo build -p horizon-server --features browser-gateway
horizon-server --dir <server folder> gateway [--config gateway.toml]
```

The `gateway` command exists only in a build with the `browser-gateway` feature.

## gateway.toml

```toml
# Where browsers connect. Loopback by default; put a TLS reverse proxy in front for wss://.
listen = "127.0.0.1:8080"
# The web pages that may connect, by their Origin. Empty (the default) refuses every page.
origins = ["https://play.example.net"]

# Each name is a path a browser may ask for. Nothing else is dialed.
[[servers]]
name = "survival"
address = "127.0.0.1:25565"

[[servers]]
name = "creative"
address = "play.example.net:25565"
```

Names are resolved once at startup, so a later DNS change cannot move a connection somewhere the
owner did not configure. A name is ASCII letters, digits, `-`, `.`, `_` or `~`, not only dots, and
listed once.

## The endpoint

A browser opens `ws://<listen>/<name>` (for example `ws://127.0.0.1:8080/survival`) and speaks
Minecraft's protocol in binary WebSocket messages. The gateway:

- refuses a request whose `Origin` is not in `origins` with `403 Forbidden` (a client that sends no
  `Origin`, so not a web page, is let through);
- serves at most 64 connections at once, closing further ones unanswered;
- refuses a name that is not in `gateway.toml` with `403 Forbidden` and a body naming the servers it
  serves;
- answers `502 Bad Gateway` when the configured server cannot be reached;
- forwards binary message payloads (fragments included) to the server as bytes, and the server's
  bytes back as binary messages;
- answers pings, refuses text messages (`1003`), and ends the tunnel with a close frame when either
  side closes;
- refuses unmasked or oversized frames, as RFC 6455 requires of a client.

## Limitations

- **No authentication.** Anyone who can reach the gateway can join the configured servers. Keep it
  on loopback or behind something that authenticates.
- **No TLS of its own.** Use a reverse proxy for `wss://`; the gateway speaks plain WebSocket.
- **No browser client yet.** Horizon has no web build; this is the transport half of the
  multiplayer milestone, and the browser still has to run the game.
- One endpoint, no rate limits beyond the connection cap, no per-player limits, and no integrated-server support.