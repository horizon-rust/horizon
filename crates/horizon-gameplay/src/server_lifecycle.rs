//! Reporting a server crash and retaining the first shutdown error.
/// The text of a panic payload (`panic!("..")` is a `&str`, a formatted one a `String`).
pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned())
}

pub fn shutdown_panic(payload: &(dyn std::any::Any + Send)) -> String {
    format!("the server shutdown panicked: {}", panic_message(payload))
}

pub fn remember_shutdown(failure: &mut Option<String>, message: String) {
    log::error!("{message}");
    if failure.is_none() {
        *failure = Some(message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `panic!("literal")` carries a `&str`, a formatted one a `String`; anything else is
    /// named as unknown, so the crash line is never empty.
    #[test]
    fn a_panic_payload_is_read_as_text() {
        let literal = std::panic::catch_unwind(|| panic!("a literal")).unwrap_err();
        assert_eq!(panic_message(literal.as_ref()), "a literal");
        let n = 3;
        let formatted = std::panic::catch_unwind(|| panic!("tick {n}")).unwrap_err();
        assert_eq!(panic_message(formatted.as_ref()), "tick 3");
        let other = std::panic::catch_unwind(|| std::panic::panic_any(7_u8)).unwrap_err();
        assert_eq!(panic_message(other.as_ref()), "unknown panic");
    }
}
