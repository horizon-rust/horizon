//! Droplet amounts as Fabric's `FluidConstants`: 81 droplets to 1 millibucket and
//! 81,000 to a bucket. Conversion refuses fractional millibuckets and never rounds.

use std::fmt;

/// A droplet amount, matching Fabric's `FluidConstants` conversion constants.
// no wire: this is a mod-side conversion value that never crosses the boundary.
// exhaustive: its field is public so mods build it directly.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Droplets(
    /// The raw number of droplets.
    pub u64,
);

impl Droplets {
    /// A bucket, as Fabric's `FluidConstants.BUCKET` (81,000 droplets).
    pub const BUCKET: Droplets = Droplets(81_000);

    /// A block, as Fabric's `FluidConstants.BLOCK` (81,000 droplets).
    pub const BLOCK: Droplets = Droplets(81_000);

    /// An ingot, as Fabric's `FluidConstants.INGOT` (9,000 droplets).
    pub const INGOT: Droplets = Droplets(9_000);

    /// A nugget, as Fabric's `FluidConstants.NUGGET` (1,000 droplets).
    pub const NUGGET: Droplets = Droplets(1_000);

    /// A droplet, as Fabric's `FluidConstants.DROPLET` (1 droplet).
    pub const DROPLET: Droplets = Droplets(1);

    /// Converts this amount to millibuckets, refusing fractional millibuckets.
    ///
    /// 27,000 droplets, the Fabric bottle amount, refuses because it is not a
    /// whole number of millibuckets. Horizon's 333 mB bottle answer stays the
    /// caller's explicit choice, not an exact conversion.
    pub fn to_millibuckets(self) -> Result<u32, DropletConversionError> {
        if !self.0.is_multiple_of(81) {
            return Err(DropletConversionError::FractionalMillibucket);
        }
        let quotient = self.0 / 81;
        if quotient > u32::MAX as u64 {
            return Err(DropletConversionError::ExceedsMillibucketRange);
        }
        Ok(quotient as u32)
    }

    /// Converts millibuckets to droplets; exact by construction.
    pub fn from_millibuckets(amount: u32) -> Droplets {
        Droplets(amount as u64 * 81)
    }
}

/// An error from converting droplets to millibuckets.
// no wire: conversion-only error value that never crosses the boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum DropletConversionError {
    /// The droplet amount is not a whole number of millibuckets.
    FractionalMillibucket,
    /// The millibucket quotient does not fit in a `u32`.
    ExceedsMillibucketRange,
}

impl fmt::Display for DropletConversionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DropletConversionError::FractionalMillibucket => {
                f.write_str("droplet amount is not a whole number of millibuckets")
            }
            DropletConversionError::ExceedsMillibucketRange => {
                f.write_str("droplet amount exceeds the millibucket range")
            }
        }
    }
}

impl std::error::Error for DropletConversionError {}

#[cfg(test)]
mod tests {
    use super::{DropletConversionError, Droplets};

    #[test]
    fn droplet_bucket_and_block_convert_to_1000() {
        assert_eq!(Droplets::BUCKET.to_millibuckets(), Ok(1000));
        assert_eq!(Droplets::BLOCK.to_millibuckets(), Ok(1000));
    }

    #[test]
    fn droplet_ingot_is_9000_and_refuses() {
        assert_eq!(Droplets::INGOT, Droplets(9_000));
        assert_eq!(
            Droplets::INGOT.to_millibuckets(),
            Err(DropletConversionError::FractionalMillibucket)
        );
    }

    #[test]
    fn droplet_nugget_refuses() {
        assert_eq!(Droplets::NUGGET, Droplets(1_000));
        assert_eq!(
            Droplets::NUGGET.to_millibuckets(),
            Err(DropletConversionError::FractionalMillibucket)
        );
    }

    #[test]
    fn droplet_81_converts_to_1() {
        assert_eq!(Droplets(81).to_millibuckets(), Ok(1));
    }

    #[test]
    fn droplet_40500_converts_to_500() {
        assert_eq!(Droplets(40_500).to_millibuckets(), Ok(500));
    }

    #[test]
    fn droplet_27000_refuses_fractional() {
        assert_eq!(
            Droplets(27_000).to_millibuckets(),
            Err(DropletConversionError::FractionalMillibucket)
        );
    }

    #[test]
    fn droplet_1_refuses_fractional() {
        assert_eq!(
            Droplets(1).to_millibuckets(),
            Err(DropletConversionError::FractionalMillibucket)
        );
    }

    #[test]
    fn droplet_0_converts_to_0() {
        assert_eq!(Droplets(0).to_millibuckets(), Ok(0));
    }

    #[test]
    fn droplet_from_millibuckets_0_is_0() {
        assert_eq!(Droplets::from_millibuckets(0), Droplets(0));
    }

    #[test]
    fn droplet_round_trip_is_identity() {
        for amount in [0, 1, 333, 1000, u32::MAX] {
            let droplets = Droplets::from_millibuckets(amount);
            assert_eq!(droplets.to_millibuckets(), Ok(amount));
        }
    }

    #[test]
    fn droplet_from_millibuckets_u32_max() {
        assert_eq!(
            Droplets::from_millibuckets(u32::MAX),
            Droplets(u32::MAX as u64 * 81)
        );
    }

    #[test]
    fn droplet_above_u32_range_refuses() {
        let amount = Droplets((u32::MAX as u64 + 1) * 81);
        assert_eq!(
            amount.to_millibuckets(),
            Err(DropletConversionError::ExceedsMillibucketRange)
        );
    }

    #[test]
    fn droplet_constants_match_counts() {
        assert_eq!(Droplets::BUCKET, Droplets(81_000));
        assert_eq!(Droplets::BLOCK, Droplets(81_000));
        assert_eq!(Droplets::INGOT, Droplets(9_000));
        assert_eq!(Droplets::NUGGET, Droplets(1_000));
        assert_eq!(Droplets::DROPLET, Droplets(1));
    }
}
