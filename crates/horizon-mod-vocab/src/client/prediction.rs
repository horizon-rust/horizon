//! Refusals of the predictions a client interaction callback makes.

/// Why `predict_block`, `predict_block_entity_data` or `predict_inventory_slot` changed nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum PredictionError {
    /// No use of the local player's is being asked about: the call came from another hook, from a
    /// hook another prediction ran, from the server's side or without a server.
    OutsideUse,
    /// A block or block entity in a use over time, whose callbacks have no block sequence the
    /// server could answer.
    NoSequence,
    /// The client has no chunk there, or it is above or below the world.
    Unloaded {
        /// The position given.
        pos: [i32; 3],
    },
    /// The block state is not in the client's registry.
    UnknownState,
    /// No mod's block entity stands there.
    NoBlockEntity {
        /// The position given.
        pos: [i32; 3],
    },
    /// The slot is past the off hand's.
    SlotOutOfRange {
        /// The slot given.
        slot: u32,
        /// The last slot there is.
        last: u32,
    },
    /// The stack cannot be written.
    Stack(crate::StackWriteError),
    /// This host has no game behind it.
    Unavailable,
}

impl std::fmt::Display for PredictionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OutsideUse => f.write_str("no use of the local player's is running"),
            Self::NoSequence => f.write_str("a use over time has no block sequence"),
            Self::Unloaded { pos } => write!(f, "no loaded block at {pos:?}"),
            Self::UnknownState => f.write_str("unknown block state"),
            Self::NoBlockEntity { pos } => write!(f, "no mod's block entity at {pos:?}"),
            Self::SlotOutOfRange { slot, last } => {
                write!(f, "inventory slot {slot} is past the last one, {last}")
            }
            Self::Stack(error) => write!(f, "the stack cannot be written: {error:?}"),
            Self::Unavailable => f.write_str("no game behind this host"),
        }
    }
}
impl std::error::Error for PredictionError {}

impl From<crate::StackWriteError> for PredictionError {
    fn from(error: crate::StackWriteError) -> Self {
        Self::Stack(error)
    }
}
impl From<crate::BlockStateError> for PredictionError {
    fn from(error: crate::BlockStateError) -> Self {
        match error {
            // The block state tables are not installed: no world is open.
            crate::BlockStateError::Unavailable => Self::OutsideUse,
            _ => Self::UnknownState,
        }
    }
}
impl crate::NoBackend for PredictionError {
    fn no_backend() -> Self {
        Self::Unavailable
    }
}
