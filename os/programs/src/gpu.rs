//! XRGB8888 Sysmem output for indexed GPI surfaces.

use dcpu32_gpi::Gpi;
use dcpu32_user::{sysmem::{Collection, XRGB8888}, EINVAL};

/// Upload an indexed GPI presentation space into a VirtIO-GPU overlay buffer.
pub fn write_gpi_overlay(layer: &mut Collection, index: u32, ps: &Gpi<'_>) -> Result<(), u32> {
    let layout = layer.layout();
    if layout.format != XRGB8888 || index >= layout.count
        || !(1..=512).contains(&layout.width) || !(1..=512).contains(&layout.height)
        || layout.width as i32 != ps.width() || layout.height as i32 != ps.height()
    {
        return Err(EINVAL);
    }
    let width = layout.width as usize;
    let pels = ps.pixels();
    if pels.len() != width * layout.height as usize { return Err(EINVAL); }
    let palette = ps.device_palette();
    let mut row = [0; 512 * 4];
    let row = &mut row[..width * 4];
    for (y, pels) in pels.chunks_exact(width).enumerate() {
        for (&pel, pixel) in pels.iter().zip(row.chunks_exact_mut(4)) {
            let color = palette.get(usize::from(pel)).ok_or(EINVAL)?;
            pixel.copy_from_slice(&[color.blue, color.green, color.red, 0]);
        }
        layer.write_range(index, y * layout.stride as usize, row)?;
    }
    Ok(())
}
