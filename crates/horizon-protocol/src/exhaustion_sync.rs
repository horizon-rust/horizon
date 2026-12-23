//! Exhaustion sync: the local player's hidden hunger drain, sent by a Horizon server to
//! that player's Horizon client.
//!
//! Vanilla's `ClientboundSetHealth` carries health, food and saturation, and omits
//! exhaustion. This channel carries the same player's exhaustion as an `f32`, so a Horizon
//! client can report it. Only the owning player is sent their own value.
//!
//! A payload is one big-endian float. The channel is an engine declaration in the negotiated
//! payload table (`raw_payloads::engine`): only a peer that offers it at [`VERSION`] is sent
//! anything, and a vanilla client never does.
use crate::{
    Error, Result,
    buf::{Reader, Writer},
};

/// The custom payload channel, clientbound only.
pub const CHANNEL: &str = "horizon:exhaustion_sync";
/// The channel's exact declaration version in the negotiated table.
pub const VERSION: &str = "1";

/// A message's payload; an error for an exhaustion that is not finite.
pub fn encode(exhaustion: f32) -> Result<Vec<u8>> {
    if !exhaustion.is_finite() {
        return Err(Error::new(format!(
            "exhaustion sync: exhaustion {exhaustion}"
        )));
    }
    let mut w = Writer::new();
    w.f32(exhaustion);
    Ok(w.data)
}

/// A payload's exhaustion; an error for a non-finite value, a cut payload or trailing bytes.
pub fn decode(data: &[u8]) -> Result<f32> {
    let mut r = Reader::new(data);
    let exhaustion = r.f32()?;
    if !exhaustion.is_finite() {
        return Err(Error::new(format!(
            "exhaustion sync: exhaustion {exhaustion}"
        )));
    }
    if r.remaining() > 0 {
        return Err(Error::new("exhaustion sync: trailing bytes"));
    }
    Ok(exhaustion)
}

/// Whether the last-sent exhaustion differs from `now`, by the same bit comparison the
/// other sent vitals use for floats. `None` means nothing has been sent yet.
pub fn changed(sent: Option<f32>, now: f32) -> bool {
    sent.is_none_or(|last| last.to_bits() != now.to_bits())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An exhaustion comes back exactly.
    #[test]
    fn an_exhaustion_round_trips_exactly() {
        for value in [0.0, 0.1, 1.5, 4.0, 40.0] {
            let decoded = decode(&encode(value).unwrap()).unwrap();
            assert_eq!(decoded.to_bits(), value.to_bits(), "{value}");
        }
    }

    /// The format is one big-endian float.
    #[test]
    fn the_format_is_one_float() {
        let bytes = encode(1.5).unwrap();
        assert_eq!(bytes, 1.5f32.to_be_bytes());
    }

    /// A non-finite exhaustion, a cut payload and trailing bytes are refused.
    #[test]
    fn a_bad_message_is_refused() {
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(encode(value).is_err());
        }
        let mut forged = Vec::new();
        forged.extend(f32::NAN.to_be_bytes());
        assert!(decode(&forged).is_err());
        let bytes = encode(2.0).unwrap();
        assert!(decode(&bytes[..bytes.len() - 1]).is_err());
        let mut long = bytes.clone();
        long.push(0);
        assert!(decode(&long).is_err());
    }

    /// Nothing sent yet, a reset, or a changed bit pattern all resend.
    #[test]
    fn a_reset_or_a_changed_value_needs_a_send() {
        assert!(changed(None, 0.0));
        assert!(!changed(Some(1.5), 1.5));
        assert!(changed(Some(1.5), 1.25));
        assert!(
            changed(None, 1.5),
            "respawn, dimension change and reconnect reset the last-sent value"
        );
    }
}
