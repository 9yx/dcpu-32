//! CPU vector rendering with a packed Hercules output adapter.

use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH};

pub use vello_cpu::{
    color, kurbo, Pixmap, RenderContext, RenderSettings, Resources,
};

/// Convert an RGBA8 scene composited over black to the Hercules scanline format.
pub fn pack_hgc(pixmap: &Pixmap, frame: &mut [u8; HGC_FRAME_BYTES]) -> bool {
    if (usize::from(pixmap.width()), usize::from(pixmap.height())) != (HGC_WIDTH, HGC_HEIGHT) {
        return false;
    }
    // The channels are already premultiplied by alpha.
    crate::hgc::pack_colors(pixmap.data(), frame, |pixel| {
        u32::from_le_bytes([pixel.r, pixel.g, pixel.b, 0])
    })
}
