use super::alloc::vec::Vec;

use super::{ColorScanout, HGC_HEIGHT};
use crate::{
    ninep::child_layers::PmPlaneSource,
    sysmem::{Constraints, Layout, XRGB8888},
    SharedRam, ENOMEM,
};

pub(super) struct ActivePlane {
    pub bounds: [i32; 4],
    window: u32,
    packed: Vec<u8>,
}

pub(super) const PM_PLANE: u32 = 0;

impl ActivePlane {
    pub(super) fn same_image(&self, source: &PmPlaneSource<'_>) -> bool {
        self.window == source.window && size(self.bounds) == size(source.bounds)
            && self.packed == source.packed
    }

    pub(super) fn upload(
        sink: &mut dyn ColorScanout, source: PmPlaneSource<'_>,
        allocate: fn(usize) -> Result<SharedRam, u32>,
    ) -> Result<Self, u32> {
        let [width, height] = size(source.bounds);
        let constraints = Constraints::exact(XRGB8888, width, height, 1);
        let layout = constraints.negotiate(constraints)?;
        let mut packed = Vec::new();
        packed.try_reserve_exact(source.packed.len()).map_err(|_| ENOMEM)?;
        packed.extend_from_slice(source.packed);
        let mut ram = allocate(layout.bytes as usize)?;
        write_plane(&mut ram, layout, &packed);
        let result = sink.overlay(PM_PLANE, Some((&ram, layout, 0)),
            [0, 0, width, height], [source.bounds[0], source.bounds[1]], [width, height], 255);
        let released = ram.release();
        result.and(released)?;
        Ok(Self { bounds: source.bounds, window: source.window, packed })
    }
}

fn size([left, top, right, bottom]: [i32; 4]) -> [u32; 2] {
    [(right - left) as u32, (bottom - top) as u32]
}

fn write_plane(ram: &mut SharedRam, layout: Layout, packed: &[u8]) {
    let width = layout.width as usize;
    let stride = width.div_ceil(8);
    let mut row = [0; 512 * 4];
    for (y, source) in packed.chunks_exact(stride).enumerate() {
        expand_mono(source, &mut row[..stride * 32]);
        ram.write(y * layout.stride as usize, &row[..width * 4]);
    }
}

pub(super) fn expand_mono(source: &[u8], output: &mut [u8]) {
    for (byte, octet) in source.iter().zip(output.chunks_exact_mut(32)) {
        for (bit, pixel) in octet.chunks_exact_mut(4).enumerate() {
            let light = if byte & (0x80 >> bit) != 0 { 0xff } else { 0 };
            pixel.copy_from_slice(&[light, light, light, 0]);
        }
    }
}

/// Convert a lower-left PM region bound into top-down screen coordinates.
pub(super) fn screen_bounds(rect: dcpu32_gdi::Rect) -> [i32; 4] {
    [rect.left, HGC_HEIGHT as i32 - rect.bottom, rect.right, HGC_HEIGHT as i32 - rect.top]
}

pub(super) fn overlaps([l, t, r, b]: [i32; 4], [x, y, w, h]: [i32; 4]) -> bool {
    l < w && x < r && t < h && y < b
}

pub(super) fn restore_damage(dirty: Option<[usize; 4]>, [l, t, r, b]: [i32; 4]) -> [usize; 4] {
    let bounds = [l as usize / 8, t as usize, (r as usize).div_ceil(8), b as usize];
    let Some([x0, y0, x1, y1]) = dirty else { return bounds; };
    [x0.min(bounds[0]), y0.min(bounds[1]), x1.max(bounds[2]), y1.max(bounds[3])]
}

/// Leave the fully covered bytes alone. Boundary bytes still belong to the primary.
pub(super) fn primary_spans(x0: usize, x1: usize, y: usize, stable: Option<[i32; 4]>) -> [(usize, usize); 2] {
    if let Some([l, t, r, b]) = stable {
        if (t as usize..b as usize).contains(&y) {
            let first = (l as usize).div_ceil(8).clamp(x0, x1);
            let last = (r as usize / 8).clamp(first, x1);
            return [(x0, first), (last, x1)];
        }
    }
    [(x0, x1), (0, 0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_retains_bytes_that_straddle_plane_edges() {
        let plane = [5, 20, 33, 22];
        assert_eq!(primary_spans(0, 6, 20, Some(plane)), [(0, 1), (4, 6)]);
        assert_eq!(primary_spans(2, 4, 21, Some(plane)), [(2, 2), (4, 4)]);
        assert_eq!(primary_spans(0, 6, 22, Some(plane)), [(0, 6), (0, 0)]);
        assert_eq!(restore_damage(None, plane), [0, 20, 5, 22]);
        assert_eq!(restore_damage(Some([3, 10, 7, 40]), plane), [0, 10, 7, 40]);
    }
}
