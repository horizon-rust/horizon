use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// A line the server logged: its `level`, the `thread` it names, the
    /// `message` without time or thread, and how many later tap copies were
    /// dropped before this batch (on the first event; `0` on later ones).
    /// Server-side.
    pub(in crate::game) fn native_console_line(
        &mut self,
        level: &str,
        thread: &str,
        message: &str,
        dropped: u64,
    ) {
        self.fire_console_line(level, thread, message, dropped);
    }
}
