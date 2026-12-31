//! The Y interval each column of a square of cells has inside any of a set of spheres, as
//! vanilla's ore blobs are tested: with `dy = sqrt(r^2 - dx^2 - dz^2)` over cell-centre offsets,
//! the cells from `floor(cy - 0.5 - dy) + 1` to `ceil(cy - 0.5 + dy) - 1`.
//!
//! Only the wide kernel is here (four columns at once with AVX2, the same IEEE operations as the
//! scalar form, no fused multiply-add). Without it the caller runs its own scalar loop.

use crate::Isa;

/// One sphere and the columns of its box.
#[derive(Clone, Copy, Debug, Default)]
pub struct SphereColumns {
    /// `[x, y, z, r]`; `y` and `r` finite and `|y| + r` below `1e9`.
    pub sphere: [f64; 4],
    /// The box's first column, and how many columns it has along X and along Z.
    pub x: i32,
    pub z: i32,
    pub x_count: usize,
    pub z_count: usize,
    /// Index in `cells` of the column at (`x`, `z`).
    pub first: usize,
}

/// Cells past the last column of a box that the kernel reads and leaves as they are.
pub const PADDING: usize = 3;

/// Widens `cells[..]`, `[lowest, highest]` per column (X-major, `stride` columns from one X to
/// the next, `[i32::MAX, i32::MIN]` when empty), to each sphere's cells there, clamped to
/// `level`. False when `isa` has no wide kernel: nothing was written.
///
/// # Panics
/// When a box and [`PADDING`] do not fit in `cells`.
#[must_use]
pub fn raise_column_intervals(
    isa: Isa,
    spheres: &[SphereColumns],
    stride: usize,
    level: [i32; 2],
    cells: &mut [[i32; 2]],
) -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if matches!(isa, Isa::Avx2 | Isa::Avx512F)
        && let Some(token) = crate::Avx2Token::try_new()
    {
        token.raise_column_intervals(spheres, stride, level, cells);
        return true;
    }
    let _ = (isa, spheres, stride, level, cells);
    false
}
