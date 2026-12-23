//! Concrete authoring extracted verbatim from the vocabulary layer.
use super::*;

impl ExhaustionRegistrar for PartRegistrar {
    fn ask_player_exhaustion(&mut self) {
        self.parts.asked_player_exhaustion = true;
    }
}
