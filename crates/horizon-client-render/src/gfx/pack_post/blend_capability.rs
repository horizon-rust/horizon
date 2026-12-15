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

/// Keep data attachments intact when the device cannot express different blend states.
pub(super) fn disable_mixed_blends(targets: &mut [Option<wgpu::ColorTargetState>]) -> bool {
    let mut blends = targets
        .iter()
        .filter_map(Option::as_ref)
        .map(|target| target.blend);
    let Some(first) = blends.next() else {
        return false;
    };
    if blends.all(|blend| blend == first) {
        return false;
    }
    for target in targets.iter_mut().flatten() {
        target.blend = None;
    }
    true
}
