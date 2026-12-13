//! The `console_line` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// A line the server logged (what its console prints and
    /// `logs/latest.log` keeps, including flood notices written to the log):
    /// `level` is `INFO`, `WARN` or `ERROR`, `thread` the thread it names
    /// (`Server thread`), `message` the line without its time and thread, and
    /// `dropped` how many later tap copies were discarded since the previous
    /// tick (reported on the first event of the batch; `0` on later events).
    /// Runs on dedicated and integrated servers, heard at the start of the
    /// next server tick in the order logged; lines logged before the first
    /// tick a mod listens are not heard, lines a `console_line` listener logs
    /// itself are not heard, and undelivered lines are discarded at server
    /// shutdown. At most 4096 earliest lines wait between two ticks; later
    /// lines still go to the operator log while their tap copies are dropped
    /// and counted in `dropped`. A `message` is cut to its first 8192 bytes
    /// and a `thread` to its first 128, at a character boundary. Named
    /// injections request `hook_version = 2`. Server-side.
    #[notes = r#"## Console line

- **`console_line(host, event)`**: every accepted line of the server's log (including flood notices written to the log), for a mod that mirrors the console elsewhere (a Discord console channel) or audits it. Paper has no event for this; plugins add a Log4j appender to the root logger. Runs on dedicated and integrated servers: lines are collected from every thread starting on the first tick a mod listens, handed over on the server thread at the next tick's start so a listener may use the host, and undelivered lines are discarded at server shutdown. Each line is kept to 8192 bytes of message and 128 of thread name (cut at a character boundary). At most 4096 earliest lines wait between two ticks (holding at most about 34 MB); later lines still reach the operator log while their tap copies are dropped and counted in `event.dropped` on the first event of the batch (`0` on subsequent events). A line logged inside the hook is not heard again, so a listener that logs what it hears does not feed itself. Named injections request `hook_version = 2`."#]
    #[hook(
        side = "server",
        contract = "listen",
        version = 2,
        neoforge = "none (NeoForge has no log event; mods add a Log4j appender)",
        paper = "none (plugins add a Log4j appender)"
    )]
    fn console_line();
}
