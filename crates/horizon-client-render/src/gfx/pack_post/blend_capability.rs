//! Required attachment blending is a device contract, checked before pipeline fallback.

pub(super) fn check(required: bool, flags: wgpu::DownlevelFlags) -> Result<(), super::Refused> {
    if required && !flags.contains(wgpu::DownlevelFlags::INDEPENDENT_BLEND) {
        return Err(super::Refused {
            reason: "the pack requires `PER_BUFFER_BLENDING`, but this GPU does not support independent attachment blending".into(),
            notes: Vec::new(),
        });
    }
    Ok(())
}

/// Unify attachment blend states across present targets when `INDEPENDENT_BLEND` is unavailable.
/// Uses `program_blend` when all present targets are blendable; otherwise disables blending.
/// Returns `Some(true)` if the program blend was kept, `Some(false)` if blending was disabled, or
/// `None` when present targets already shared one blend state.
pub(super) fn unify_mixed_blends(
    targets: &mut [Option<wgpu::ColorTargetState>],
    program_blend: Option<wgpu::BlendState>,
    all_blendable: bool,
) -> Option<bool> {
    let mut blends = targets
        .iter()
        .filter_map(Option::as_ref)
        .map(|target| target.blend);
    let first = blends.next()?;
    if blends.all(|blend| blend == first) {
        return None;
    }
    let fallback = program_blend.filter(|_| all_blendable);
    for target in targets.iter_mut().flatten() {
        target.blend = fallback;
    }
    Some(fallback.is_some())
}

/// Unify attachment write masks across present targets when `INDEPENDENT_BLEND` is unavailable.
pub(super) fn unify_mixed_write_masks(targets: &mut [Option<wgpu::ColorTargetState>]) -> bool {
    let mut masks = targets
        .iter()
        .filter_map(Option::as_ref)
        .map(|target| target.write_mask);
    let Some(first) = masks.next() else {
        return false;
    };
    if masks.clone().all(|mask| mask == first) {
        return false;
    }
    let shared = masks.fold(first, |acc, mask| acc & mask);
    for target in targets.iter_mut().flatten() {
        target.write_mask = shared;
    }
    true
}
