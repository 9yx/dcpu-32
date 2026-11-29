//! Conversion from COLORREF pixels to the /dev/hgc frame stream.
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::ninep::HgcControl;
use dcpu32_user::ninep::HGC_FRAME_BYTES;

/// The monitor receives a monochrome scanline stream, most significant bit first.
/// Quantize RGB luminance to black or the phosphor level at the device border.
pub fn pack_frame(pixels: &[u32], bytes: &mut [u8; HGC_FRAME_BYTES]) -> bool {
    if pixels.len() != bytes.len() * 8 {
        return false;
    }
    for (group, byte) in pixels.chunks_exact(8).zip(bytes) {
        *byte = 0;
        for &color in group {
            let r = color & 255;
            let g = (color >> 8) & 255;
            let b = (color >> 16) & 255;
            let light = 299 * r + 587 * g + 114 * b >= 128_000;
            *byte = (*byte << 1) | u8::from(light);
        }
    }
    true
}

#[cfg(target_arch = "dcpu32")]
pub fn set_output_enabled(enabled: bool) -> Result<(), u32> {
    control(if enabled {
        HgcControl::Unblank
    } else {
        HgcControl::Blank
    })
}

#[cfg(target_arch = "dcpu32")]
fn control(command: HgcControl) -> Result<(), u32> {
    let fd = dcpu32_user::open(b"/dev/hgcctl", dcpu32_user::O_WRONLY)?;
    let written = crate::io::write_all(fd, &[command as u8]);
    let _ = dcpu32_user::close(fd);
    written
}

#[cfg(target_arch = "dcpu32")]
pub fn activate_device(activation: dcpu32_gdi::DeviceActivation<'_>) -> Result<(), u32> {
    use dcpu32_gdi::{DeviceOpenMode, DeviceProfile};

    if activation.request.profile != DeviceProfile::Hercules
        || activation
            .request
            .port
            .is_some_and(|port| port != b"/dev/hgc")
    {
        return Err(dcpu32_user::ENODEV);
    }
    match activation.mode {
        DeviceOpenMode::Information => dcpu32_user::stat(b"/dev/hgc").map(|_| ()),
        DeviceOpenMode::Display => control(HgcControl::Graphics),
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn deactivate_device(profile: dcpu32_gdi::DeviceProfile) -> Result<(), u32> {
    if profile != dcpu32_gdi::DeviceProfile::Hercules {
        return Err(dcpu32_user::ENODEV);
    }
    control(HgcControl::Text)
}
