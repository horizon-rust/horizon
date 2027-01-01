//! Mod-owned world fluid registration values.
use crate::{BlockKey, FluidKey};

/// What a reacting fluid touches. A fluid matches both levels of its family, in liquid blocks
/// and in blocks that hold it (waterlogged). A block matches by identity, not properties, and
/// is never replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum FluidNeighbour {
    /// A world fluid's source key.
    Fluid(FluidKey),
    /// A non-liquid block beside or above the reacting fluid.
    Block(BlockKey),
}

/// The material left by a fluid interaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub enum FluidProduct {
    /// The block's default state.
    Block(BlockKey),
    /// A new source of this world fluid.
    Fluid(FluidKey),
}

impl From<BlockKey> for FluidProduct {
    fn from(block: BlockKey) -> Self {
        Self::Block(block)
    }
}

impl From<FluidKey> for FluidProduct {
    fn from(fluid: FluidKey) -> Self {
        Self::Fluid(fluid)
    }
}

/// Results selected by the reacting cell's state, not the neighbour's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct FluidBecomes {
    /// Result when the reacting cell is a source.
    pub source: FluidProduct,
    /// Result when it is flowing (including falling).
    pub flowing: FluidProduct,
}

impl FluidBecomes {
    /// Leave the same block or fluid for both levels.
    pub fn always(result: impl Into<FluidProduct>) -> Self {
        let result = result.into();
        Self::by_source(result, result)
    }

    /// Choose different results for a source and for flow.
    pub fn by_source(source: impl Into<FluidProduct>, flowing: impl Into<FluidProduct>) -> Self {
        Self {
            source: source.into(),
            flowing: flowing.into(),
        }
    }
}

/// One contact rule, registered on a world fluid's source key with
/// `Registrar::fluid_interaction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct FluidInteraction {
    /// Material to match.
    pub neighbour: FluidNeighbour,
    /// What to place.
    pub becomes: FluidBecomes,
    /// Match downward spread instead of a side contact.
    pub below: bool,
}

impl FluidInteraction {
    /// On side contact (beside or above), change the reacting liquid, not the neighbour.
    pub fn new(neighbour: FluidNeighbour, becomes: FluidBecomes) -> Self {
        Self {
            neighbour,
            becomes,
            below: false,
        }
    }

    /// Instead, on downward spread change the cell underneath. Requires a fluid neighbour.
    pub fn below(mut self) -> Self {
        self.below = true;
        self
    }
}

/// Simulation and bucket settings for a declared world fluid.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct WorldFluid {
    /// Ticks between flow steps, at least one.
    pub tick_delay: i32,
    /// Amount lost per block, from one to seven.
    pub drop_off: i32,
    /// Search distance for a way down, from one to four.
    pub slope_find_distance: i32,
    /// Whether two sources can create another source.
    pub source_conversion: bool,
    /// Whether a filled bucket is registered.
    pub bucket: bool,
    /// The filled bucket item's id (`Fluid.getBucket`), `<id>_bucket` when unset.
    /// When `bucket` is true, this is the generated item's id and must be in the fluid's
    /// namespace; when `bucket` is false, it names an item the mod declares itself, in any
    /// namespace.
    #[wire(since = 3, absent = None)]
    pub bucket_item: Option<String>,
    /// The flowing form's id in the fluid's namespace, `<namespace>:flowing_<path>` when unset.
    #[wire(since = 3, absent = None)]
    pub flowing: Option<String>,
}
impl Default for WorldFluid {
    fn default() -> Self {
        Self {
            tick_delay: 5,
            drop_off: 1,
            slope_find_distance: 4,
            source_conversion: false,
            bucket: true,
            bucket_item: None,
            flowing: None,
        }
    }
}

impl WorldFluid {
    /// Refuses values the simulation cannot run: no step, no spread, an unbounded search, or
    /// invalid bucket/flowing identifiers.
    pub fn check(&self) -> Result<(), String> {
        if self.tick_delay < 1 {
            return Err("tick_delay is 1 or more".into());
        }
        if !(1..=7).contains(&self.drop_off) {
            return Err("drop_off is 1 to 7".into());
        }
        if !(1..=4).contains(&self.slope_find_distance) {
            return Err("slope_find_distance is 1 to 4".into());
        }
        if let Some(bucket_item) = &self.bucket_item
            && crate::Identifier::parse_namespaced(bucket_item).is_none()
        {
            return Err("bucket_item is a namespaced identifier (namespace:path)".into());
        }
        if let Some(flowing) = &self.flowing
            && crate::Identifier::parse_namespaced(flowing).is_none()
        {
            return Err("flowing is a namespaced identifier (namespace:path)".into());
        }
        Ok(())
    }
}
