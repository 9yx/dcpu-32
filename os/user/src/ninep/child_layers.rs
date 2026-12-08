extern crate alloc;

use alloc::vec::Vec;
use super::graphics::{FrameSink, HGC_FRAME_BYTES, HGC_HEIGHT, HGC_STRIDE, HGC_WIDTH};
use crate::session_windows::{PmSurfacePlacement, PmWindowDcGeometry, SessionWindows, MAX_WINDOWS, PM_HWND};
use crate::session_calls::{USER_BASE_COVERAGE_LIMIT, USER_CLIENT_BOUNDS_RECORD_BYTES};
use crate::{EINVAL, ENOMEM, ENOSPC, EPERM};
#[cfg(test)]
use crate::{EBADF, EBUSY, EOVERFLOW};
use crate::{SharedRam, sysmem::{BYTES, Layout, MONO1}};

pub const USER_CHILD_LAYER_HEADER_BYTES: usize = 20;
pub const USER_CHILD_LAYER_MASKED_HEADER_BYTES: usize = 24;
pub const USER_CHILD_LAYER_MASKED: u32 = 1;
const FOREIGN_LAYER_LIMIT: usize = 4;
const PM_LAYER_LIMIT: usize = MAX_WINDOWS + 1;
const LAYER_LIMIT: usize = FOREIGN_LAYER_LIMIT + PM_LAYER_LIMIT;
// Allocated PM handles start above PM_HWND. The desktop has no Window slot.
const PM_DESKTOP_SURFACE: u32 = PM_HWND;
const SCREEN: [i32; 4] = [0, 0, HGC_WIDTH as i32, HGC_HEIGHT as i32];

#[derive(Clone, Copy)]
struct Surface {
    owner: u32,
    window: u32,
    bounds: [i32; 4],
    masked: bool,
    pm: bool,
}

impl Surface {
    fn stride(self) -> usize {
        ((self.bounds[2] - self.bounds[0]) as usize).div_ceil(8)
    }

    fn len(self) -> usize {
        self.stride() * (self.bounds[3] - self.bounds[1]) as usize
    }

    #[cfg(test)]
    fn header_len(self) -> usize {
        if self.masked { USER_CHILD_LAYER_MASKED_HEADER_BYTES } else { USER_CHILD_LAYER_HEADER_BYTES }
    }

    #[cfg(test)]
    fn payload_len(self) -> usize {
        self.len() * if self.masked { 2 } else { 1 }
    }

    fn coverage_row(self, bytes: &[u8], y: i32) -> Option<&[u8]> {
        self.masked.then(|| &bytes[self.len() + (y - self.bounds[1]) as usize * self.stride()..])
    }
}

#[cfg(test)]
struct Upload {
    owner: u32,
    lease: u32,
    surface: Option<Surface>,
    received: usize,
    complete: bool,
}

#[derive(Clone, Copy)]
struct BaseCover {
    identity: (u32, u32),
    bounds: [i32; 4],
}

impl BaseCover {
    const EMPTY: Self = Self { identity: (0, 0), bounds: [0; 4] };

    fn tree(self, windows: &SessionWindows) -> Result<((u32, u32), usize, [i32; 4]), u32> {
        let process = self.identity.0;
        let mut local = true;
        let (root, depth, bounds) = windows.structural_layer_clip(self.identity, self.bounds, |ancestor| {
            local &= ancestor.0 == process;
            None
        }).ok_or(EINVAL)?;
        (local && root.0 == process).then_some((root, depth, bounds)).ok_or(EPERM)
    }
}

#[derive(Clone, Copy, Default)]
struct PlacedPmSurface {
    window: u32,
    depth: usize,
    origin: [i64; 2],
    bounds: [i32; 4],
}

pub(super) struct PmPlaneSource<'a> {
    pub window: u32,
    pub bounds: [i32; 4],
    pub packed: &'a [u8],
}

pub struct ChildLayers {
    surfaces: [Option<Surface>; LAYER_LIMIT],
    surface_end: usize,
    pixels: [Vec<u8>; LAYER_LIMIT],
    pm_scratch: [u8; HGC_FRAME_BYTES],
    #[cfg(test)]
    staging: [u8; 2 * HGC_FRAME_BYTES],
    base: [[u8; HGC_FRAME_BYTES]; 2],
    base_coverage: [[BaseCover; USER_BASE_COVERAGE_LIMIT]; 2],
    base_coverage_count: [usize; 2],
    visible_base: Option<usize>,
    pm_output: bool,
    front_pm: Option<(usize, PlacedPmSurface)>,
    #[cfg(test)]
    upload: Option<Upload>,
    #[cfg(test)]
    next_lease: u32,
}

impl ChildLayers {
    pub const fn new() -> Self {
        Self {
            surfaces: [None; LAYER_LIMIT],
            surface_end: FOREIGN_LAYER_LIMIT,
            pixels: [const { Vec::new() }; LAYER_LIMIT],
            pm_scratch: [0; HGC_FRAME_BYTES],
            #[cfg(test)]
            staging: [0; 2 * HGC_FRAME_BYTES],
            base: [[0; HGC_FRAME_BYTES]; 2],
            base_coverage: [[BaseCover::EMPTY; USER_BASE_COVERAGE_LIMIT]; 2],
            base_coverage_count: [0; 2],
            visible_base: None,
            pm_output: false,
            front_pm: None,
            #[cfg(test)]
            upload: None,
            #[cfg(test)]
            next_lease: 1,
        }
    }

    fn install_surface(&mut self, slot: usize, surface: Surface) {
        self.surfaces[slot] = Some(surface);
        self.surface_end = self.surface_end.max(slot + 1);
    }

    fn trim_surface_end(&mut self) {
        let pm = &self.surfaces[FOREIGN_LAYER_LIMIT..self.surface_end];
        self.surface_end = FOREIGN_LAYER_LIMIT + pm.iter().rposition(Option::is_some).map_or(0, |slot| slot + 1);
    }

    fn resize_pixels(pixels: &mut Vec<u8>, len: usize) -> Result<(), u32> {
        pixels.try_reserve_exact(len.saturating_sub(pixels.len())).map_err(|_| ENOMEM)?;
        pixels.resize(len, 0);
        Ok(())
    }

    fn surface_slots(pm: bool) -> core::ops::Range<usize> {
        if pm { FOREIGN_LAYER_LIMIT..LAYER_LIMIT } else { 0..FOREIGN_LAYER_LIMIT }
    }

    fn available_slot(
        surfaces: &[Option<Surface>; LAYER_LIMIT], slots: core::ops::Range<usize>, window: u32,
    ) -> Result<usize, u32> {
        let start = slots.start;
        let surfaces = &surfaces[slots];
        surfaces.iter().position(|entry| entry.is_some_and(|surface| surface.window == window))
            .or_else(|| surfaces.iter().position(Option::is_none))
            .map(|slot| start + slot).ok_or(ENOSPC)
    }

    #[cfg(test)]
    pub(super) fn open(&mut self, owner: u32) -> Result<u32, u32> {
        if owner == 0 {
            return Err(EPERM);
        }
        if self.upload.is_some() {
            return Err(EBUSY);
        }
        let lease = self.next_lease;
        self.next_lease = lease.checked_add(1).ok_or(EOVERFLOW)?;
        self.upload = Some(Upload { owner, lease, surface: None, received: 0, complete: false });
        Ok(lease)
    }

    #[cfg(test)]
    pub(super) fn close(&mut self, lease: u32) {
        if self.upload.as_ref().is_some_and(|upload| upload.lease == lease) {
            self.upload = None;
        }
    }

    #[cfg(test)]
    pub(super) fn write(
        &mut self, lease: u32, offset: u64, bytes: &[u8], windows: &SessionWindows,
    ) -> Result<(usize, bool), u32> {
        let upload = self.upload.as_mut().filter(|upload| upload.lease == lease).ok_or(EBADF)?;
        if upload.complete {
            return Err(EBUSY);
        }
        if upload.surface.is_none() {
            if offset != 0 {
                return Err(EINVAL);
            }
            let (window, surface) = Self::surface(upload.owner, bytes, windows)?;
            let Some(surface) = surface else {
                upload.complete = true;
                return Ok((bytes.len(), self.remove_window(window)));
            };
            let slots = Self::surface_slots(surface.pm);
            if self.surfaces[slots].iter().all(|slot| slot.is_some_and(|entry| entry.window != window)) {
                return Err(ENOSPC);
            }
            upload.surface = Some(surface);
            return Ok((bytes.len(), false));
        }
        let surface = upload.surface.unwrap();
        if offset != (surface.header_len() + upload.received) as u64 {
            return Err(EINVAL);
        }
        let count = bytes.len().min(surface.payload_len() - upload.received);
        let end = upload.received + count;
        let complete = end == surface.payload_len();
        if complete && !windows.owns_foreign_child(surface.owner, surface.window) {
            return Err(EPERM);
        }
        self.staging[upload.received..end].copy_from_slice(&bytes[..count]);
        if complete {
            let slots = Self::surface_slots(surface.pm);
            let slot = Self::available_slot(&self.surfaces, slots, surface.window)?;
            Self::resize_pixels(&mut self.pixels[slot], end)?;
            self.pixels[slot].copy_from_slice(&self.staging[..end]);
            upload.received = end;
            upload.complete = true;
            self.install_surface(slot, surface);
        } else {
            upload.received = end;
        }
        Ok((count, complete))
    }

    fn surface(owner: u32, header: &[u8], windows: &SessionWindows) -> Result<(u32, Option<Surface>), u32> {
        let (words, tail) = header.as_chunks::<4>();
        if !tail.is_empty() {
            return Err(EINVAL);
        }
        let (id, bounds, masked) = match words {
            [id, left, top, right, bottom] => (id, [left, top, right, bottom], false),
            [id, left, top, right, bottom, flags]
                if u32::from_le_bytes(*flags) == USER_CHILD_LAYER_MASKED =>
            {
                (id, [left, top, right, bottom], true)
            }
            _ => return Err(EINVAL),
        };
        let window = u32::from_le_bytes(*id);
        let pm_bounds = windows.pm_desktop_surface(owner, window);
        if pm_bounds.is_none() && !windows.owns_foreign_child(owner, window) {
            return Err(EPERM);
        }
        let bounds = bounds.map(|word| i32::from_le_bytes(*word));
        if bounds == [0; 4] && !masked {
            return Ok((window, None));
        }
        if intersect(bounds, SCREEN) != bounds || empty(bounds)
            || pm_bounds.is_some_and(|[_, _, width, height]| masked || bounds[2] > width || bounds[3] > height)
        {
            return Err(EINVAL);
        }
        Ok((window, Some(Surface { owner, window, bounds, masked, pm: pm_bounds.is_some() })))
    }

    pub(super) fn pm_damage(&self, owner: u32, header: &[u8], windows: &SessionWindows) -> Option<[i32; 4]> {
        if !self.pm_output && self.visible_base.is_none() { return None; }
        let (_, patch) = Self::surface(owner, header, windows).ok()?;
        let patch = patch.filter(|surface| surface.pm)?;
        let [_, _, width, height] = windows.pm_desktop_surface(owner, patch.window)?;
        let canvas = Surface { bounds: [0, 0, width, height], ..patch };
        let placed = Self::place_pm_surface(canvas, windows)?;
        let same_size = self.surfaces[..self.surface_end].iter().flatten()
            .any(|old| old.pm && old.window == patch.window && old.bounds == canvas.bounds);
        if !same_size { return Some(placed.bounds); }
        let [x, y] = placed.origin;
        let [left, top, right, bottom] = patch.bounds;
        let offset = |value: i32, origin: i64| (i64::from(value) + origin)
            .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        Some(intersect(placed.bounds, [offset(left, x), offset(top, y), offset(right, x), offset(bottom, y)]))
    }

    pub(super) fn submit(
        &mut self, owner: u32, header: &[u8], ram: &SharedRam, layout: Layout,
        windows: &SessionWindows,
    ) -> Result<bool, u32> {
        let (window, surface) = Self::surface(owner, header, windows)?;
        let Some(surface) = surface else {
            return Ok(self.remove_window(window));
        };
        let packed_pm = surface.pm && layout.format == BYTES && layout.count == 1
            && layout.frame_bytes as usize >= surface.len();
        let image = layout.format == MONO1 && layout.width == (surface.bounds[2] - surface.bounds[0]) as u32
            && layout.height == (surface.bounds[3] - surface.bounds[1]) as u32
            && layout.stride as usize == surface.stride()
            && layout.count == if surface.masked { 2 } else { 1 };
        if !packed_pm && !image { return Err(EINVAL); }
        if surface.pm && windows.pm_output_locked(window) {
            return Ok(false);
        }
        let slot = Self::available_slot(&self.surfaces, Self::surface_slots(surface.pm), window)?;
        if surface.pm {
            let [_, _, width, height] = windows.pm_desktop_surface(owner, window).ok_or(EPERM)?;
            let bounds = [0, 0, width, height];
            if intersect(SCREEN, bounds) != bounds {
                return Err(EINVAL);
            }
            let canvas = Surface { bounds, ..surface };
            if self.surfaces[slot].is_none_or(|old| old.bounds != bounds) {
                Self::resize_pixels(&mut self.pixels[slot], canvas.len())?;
                self.pixels[slot].fill(0);
            }
            let [left, top, right, bottom] = surface.bounds;
            let mut row = [0; HGC_STRIDE];
            for y in top..bottom {
                let offset = (y - top) as usize * surface.stride();
                ram.read(offset, &mut row[..surface.stride()]);
                let start = y as usize * canvas.stride();
                let target = &mut self.pixels[slot][start..start + canvas.stride()];
                copy_bits(target, left as usize, &row, 0, (right - left) as usize);
            }
            self.install_surface(slot, canvas);
            self.pm_output = true;
            return Ok(true);
        }
        let len = surface.len();
        Self::resize_pixels(&mut self.pixels[slot], len * (1 + usize::from(surface.masked)))?;
        ram.read(0, &mut self.pixels[slot][..len]);
        if surface.masked {
            ram.read(layout.buffer_pitch as usize, &mut self.pixels[slot][len..2 * len]);
        }
        self.install_surface(slot, surface);
        Ok(true)
    }

    pub(super) fn read_pm_span(
        &self, display: &impl FrameSink, geometry: PmWindowDcGeometry, [x, y]: [i32; 2],
        clip: &dcpu32_gdi::Region, output: &mut [u8],
    ) {
        output.fill(0);
        let [ox, oy] = geometry.origin;
        let y = y.saturating_add(oy);
        if !(0..HGC_HEIGHT as i32).contains(&y) || !self.pm_output && self.visible_base.is_none() {
            return;
        }
        let mut row = [0; HGC_STRIDE];
        display.read_visible_row(HGC_HEIGHT - 1 - y as usize, &mut row);
        for (index, pel) in output.iter_mut().enumerate() {
            let x = (x + index as i32).saturating_add(ox);
            if clip.contains(dcpu32_gdi::Point::new(x, y)) {
                *pel = u8::from(bit_is_set(&row, x as usize));
            }
        }
    }

    pub(super) fn write_pm_span(
        &mut self, windows: &SessionWindows, display: &mut impl FrameSink, process: u32,
        window: u32, geometry: PmWindowDcGeometry, [x, y]: [i32; 2],
        clip: &dcpu32_gdi::Region, input: &[u8],
    ) -> Result<(), u32> {
        let [ox, oy] = geometry.origin;
        let screen_y = y.saturating_add(oy);
        let span_left = x.saturating_add(ox);
        let span_right = span_left.saturating_add(input.len() as i32);
        if !clip.rectangles().iter().any(|rect| {
            (rect.top..rect.bottom).contains(&screen_y) && span_left < rect.right && span_right > rect.left
        }) {
            return Ok(());
        }

        let depth = if window == 1 { Some(0) } else {
            windows.pm_surface_placement(window).map(|placement| placement.depth)
        };
        let row_number = HGC_HEIGHT - 1 - screen_y as usize;
        let mut covered = [0; HGC_STRIDE];
        for surface in self.surfaces[..self.surface_end].iter().flatten().filter_map(|&surface| Self::place_pm_surface(surface, windows)) {
            let [left, top, right, bottom] = surface.bounds;
            if (top..bottom).contains(&(row_number as i32))
                && depth.is_some_and(|depth| windows.compare_pm_surfaces((surface.window, surface.depth), (window, depth)).is_gt())
            {
                for column in left.max(span_left)..right.min(span_right) {
                    write_bit(&mut covered, column as usize, true);
                }
            }
        }
        let visible = |column: i32| {
            clip.contains(dcpu32_gdi::Point::new(column.saturating_add(ox), screen_y))
        };
        let [width, height] = geometry.size;
        let backed = |column: i32| {
            depth.is_some() && (0..width).contains(&column) && (0..height).contains(&y)
                && visible(column) && !bit_is_set(&covered, column.saturating_add(ox) as usize)
        };
        let fresh = !self.pm_output && self.visible_base.is_none();
        let recompose = if (x..x + input.len() as i32).any(backed) {
            let window = if window == 1 { PM_DESKTOP_SURFACE } else { window };
            self.update_pm_canvas(process, window, geometry, [x, y], clip, input, backed)?
        } else {
            false
        };
        self.pm_output = true;
        if fresh || recompose {
            self.present(windows, display);
        }

        // Every allowed pel reaches the current screen, including transient
        // drawing above another window's retained surface.
        let first = span_left.max(0).min(HGC_WIDTH as i32) as usize / 8;
        let end = (span_right.max(0).min(HGC_WIDTH as i32) as usize).div_ceil(8);
        let mut row = [0; HGC_STRIDE];
        let bytes = &mut row[..end - first];
        display.read_visible_span(row_number, first, bytes);
        for (index, &pel) in input.iter().enumerate() {
            let column = x + index as i32;
            if visible(column) {
                let bit = column.saturating_add(ox) as usize - first * 8;
                write_bit(bytes, bit, pel != 0);
            }
        }
        display.write_visible_span(row_number, first, bytes);
        Ok(())
    }

    fn update_pm_canvas(
        &mut self, process: u32, window: u32, geometry: PmWindowDcGeometry, [x, y]: [i32; 2],
        clip: &dcpu32_gdi::Region, input: &[u8], backed: impl Fn(i32) -> bool,
    ) -> Result<bool, u32> {
        let [ox, oy] = geometry.origin;
        let [width, height] = geometry.size;
        let clip_bounds = clip.bounds();
        let bounds = if width <= HGC_WIDTH as i32 && height <= HGC_HEIGHT as i32 {
            [0, 0, width, height]
        } else {
            let x = |edge: i32| edge.saturating_sub(ox).clamp(0, width);
            let row = |edge: i32| height - edge.saturating_sub(oy).clamp(0, height);
            [x(clip_bounds.left), row(clip_bounds.bottom), x(clip_bounds.right), row(clip_bounds.top)]
        };
        let slot = Self::available_slot(&self.surfaces, Self::surface_slots(true), window)?;
        let canvas = Surface { owner: process, window, bounds, masked: false, pm: true };
        let old = self.surfaces[slot];
        let recompose = old.is_none_or(|old| old.bounds != bounds);
        if recompose {
            let current = &mut self.pixels[slot];
            let fresh = &mut self.pm_scratch[..canvas.len()];
            fresh.fill(0);
            if let Some(old) = old {
                let [left, top, right, bottom] = intersect(old.bounds, bounds);
                for y in top..bottom {
                    let source = (y - old.bounds[1]) as usize * old.stride();
                    let target = (y - bounds[1]) as usize * canvas.stride();
                    for x in left..right {
                        let pel = bit_is_set(&current[source..], (x - old.bounds[0]) as usize);
                        write_bit(&mut fresh[target..], (x - bounds[0]) as usize, pel);
                    }
                }
            }
            Self::resize_pixels(current, canvas.len())?;
            current.copy_from_slice(fresh);
        }
        let start = (height - 1 - y - bounds[1]) as usize * canvas.stride();
        let row = &mut self.pixels[slot][start..start + canvas.stride()];
        for (index, &pel) in input.iter().enumerate() {
            let column = x + index as i32;
            if backed(column) {
                write_bit(row, (column - bounds[0]) as usize, pel != 0);
            }
        }
        self.install_surface(slot, canvas);
        Ok(recompose)
    }

    pub(super) fn has_layers(&self) -> bool {
        self.surfaces[..self.surface_end].iter().any(Option::is_some)
    }

    /// Opaque layers and windows without a layer use their published pointer bounds.
    pub(super) fn covers_pointer(&self, (process, window): (u32, u32), x: i32, y: i32) -> bool {
        let Some((slot, surface)) = self.masked_surface((process, window)) else { return true };
        let [left, top, right, bottom] = surface.bounds;
        (left..right).contains(&x) && (top..bottom).contains(&y)
            && bit_is_set(surface.coverage_row(&self.pixels[slot], y).unwrap(), (x - left) as usize)
    }

    fn masked_surface(&self, identity: (u32, u32)) -> Option<(usize, Surface)> {
        self.surfaces[..FOREIGN_LAYER_LIMIT].iter().enumerate().find_map(|(slot, &surface)| {
            surface.filter(|surface| surface.masked && (surface.owner, surface.window) == identity)
                .map(|surface| (slot, surface))
        })
    }

    pub(super) fn remove_window(&mut self, window: u32) -> bool {
        #[cfg(test)]
        if self.upload.as_ref().is_some_and(|upload| upload.surface.is_some_and(|surface| surface.window == window)) {
            self.upload = None;
        }
        let Some(slot) = self.surfaces[..self.surface_end].iter().position(|entry| entry.is_some_and(|entry| entry.window == window))
        else { return false };
        self.surfaces[slot] = None;
        self.pixels[slot] = Vec::new();
        self.trim_surface_end();
        true
    }

    pub(super) fn remove_closed_pm_windows(&mut self, windows: &SessionWindows) -> bool {
        let mut removed = false;
        for (entry, pixels) in self.surfaces[..self.surface_end].iter_mut().zip(&mut self.pixels) {
            if entry.is_some_and(|surface| surface.pm && surface.window != PM_DESKTOP_SURFACE
                && windows.pm_queue(surface.window).is_none()) {
                *entry = None;
                *pixels = Vec::new();
                removed = true;
            }
        }
        if removed { self.trim_surface_end(); }
        removed
    }

    /// Preserve clean pixels when the window changes size or backing stride.
    pub(super) fn resize_pm_surface(
        &mut self, window: u32, old_height: i32, [width, height]: [i32; 2],
        plan: super::pm_queue::PmResizeCopy, dirty: &[[i32; 4]],
    ) -> Option<crate::session_windows::PmDamage> {
        use crate::session_windows::PmDamage;
        use dcpu32_gdi::{Rect, Region};

        if !(1..=HGC_WIDTH as i32).contains(&width) || !(1..=HGC_HEIGHT as i32).contains(&height) { return None; }
        let slot = self.surfaces[..self.surface_end].iter().position(|entry| {
            entry.is_some_and(|surface| surface.window == window && surface.pm)
        })?;
        let old = self.surfaces[slot]?;
        let [left, top, right, bottom] = old.bounds;
        let old_bottom = old_height.saturating_sub(bottom);
        let old_top = old_height.saturating_sub(top);
        let [sx, sy] = plan.source.map(i64::from);
        let [tx, ty] = plan.target.map(i64::from);
        let [copy_width, copy_height] = plan.size.map(i64::from);
        let dx = tx - sx;
        let dy = ty - sy;
        let client = Rect::new(0, 0, width, height);
        let bound = |value: i64, maximum: i32| value.clamp(0, i64::from(maximum)) as i32;
        let destination = Rect::new(
            bound(tx.max(i64::from(left) + dx), width),
            bound(ty.max(i64::from(old_bottom) + dy), height),
            bound((tx + copy_width).min(i64::from(right) + dx), width),
            bound((ty + copy_height).min(i64::from(old_top) + dy), height),
        );
        if destination.is_empty() { return None; }
        let mut copied = Region::rectangle(destination);
        for &[left, bottom, right, top] in dirty {
            let translated = Rect::new(
                bound(i64::from(left) + dx, width), bound(i64::from(bottom) + dy, height),
                bound(i64::from(right) + dx, width), bound(i64::from(top) + dy, height),
            );
            copied.exclude_rect(translated).ok()?;
        }
        let mut exposed = Region::rectangle(client);
        for &rect in copied.rectangles() { exposed.exclude_rect(rect).ok()?; }
        let damage = PmDamage::from_rectangles(exposed.rectangles().iter().map(|rect| {
            [rect.left, rect.top, rect.right, rect.bottom]
        })).ok()?;
        let canvas = Surface { bounds: [0, 0, width, height], ..old };
        let fresh = &mut self.pm_scratch[..canvas.len()];
        fresh.fill(0);
        let pixels = &mut self.pixels[slot];
        for rect in copied.rectangles() {
            for y in rect.top..rect.bottom {
                let old_row = (i64::from(old_height) - 1 - (i64::from(y) - dy) - i64::from(top)) as usize;
                let new_row = (height - 1 - y) as usize;
                let source = &pixels[old_row * old.stride()..];
                let target = &mut fresh[new_row * canvas.stride()..];
                for x in rect.left..rect.right {
                    let source_x = (i64::from(x) - dx - i64::from(left)) as usize;
                    write_bit(target, x as usize, bit_is_set(source, source_x));
                }
            }
        }
        Self::resize_pixels(pixels, canvas.len()).ok()?;
        pixels.copy_from_slice(fresh);
        self.install_surface(slot, canvas);
        Some(damage)
    }

    pub(super) fn pm_scroll_backing(&self, window: u32, height: i32) -> dcpu32_gdi::Rect {
        let window = if window == 1 { PM_DESKTOP_SURFACE } else { window };
        let Some(surface) = self.surfaces[..self.surface_end].iter().flatten().find(|surface| surface.window == window && surface.pm)
        else { return dcpu32_gdi::Rect::default(); };
        let [left, top, right, bottom] = surface.bounds;
        dcpu32_gdi::Rect::new(left, height.saturating_sub(bottom), right, height.saturating_sub(top))
    }

    /// Copy from a snapshot so overlapping strips always read the pre-scroll pixels.
    pub(super) fn scroll_pm_surface(
        &mut self, window: u32, height: i32, delta: dcpu32_gdi::Point, copied: &dcpu32_gdi::Region,
    ) {
        if copied.rectangles().is_empty() { return; }
        let window = if window == 1 { PM_DESKTOP_SURFACE } else { window };
        let Some(slot) = self.surfaces[..self.surface_end].iter().position(|entry| entry.is_some_and(|surface| surface.window == window && surface.pm))
        else { return; };
        let surface = self.surfaces[slot].unwrap();
        let pixels = &mut self.pixels[slot];
        let scratch = &mut self.pm_scratch[..surface.len()];
        scratch.copy_from_slice(pixels);
        let [left, top, _, _] = surface.bounds;
        let row = |y: i32| (height - 1 - y - top) as usize * surface.stride();
        for rect in copied.rectangles() {
            for y in rect.top..rect.bottom {
                let source = &scratch[row(y - delta.y)..];
                let target = &mut pixels[row(y)..];
                for x in rect.left..rect.right {
                    let light = bit_is_set(source, (x - delta.x - left) as usize);
                    write_bit(target, (x - left) as usize, light);
                }
            }
        }
    }

    pub(super) fn reset_process(&mut self, owner: u32) {
        #[cfg(test)]
        if self.upload.as_ref().is_some_and(|upload| upload.owner == owner) {
            self.upload = None;
        }
        for (entry, pixels) in self.surfaces[..self.surface_end].iter_mut().zip(&mut self.pixels) {
            if entry.is_some_and(|entry| entry.owner == owner) {
                *entry = None;
                *pixels = Vec::new();
            }
        }
        self.trim_surface_end();
    }

    pub(super) fn reset_display(&mut self) {
        self.front_pm = None;
        self.visible_base = None;
        self.base_coverage_count = [0; 2];
        for (entry, pixels) in self.surfaces[..FOREIGN_LAYER_LIMIT].iter_mut().zip(&mut self.pixels) {
            *entry = None;
            *pixels = Vec::new();
        }
        #[cfg(test)]
        { self.upload = None; }
    }

    pub(super) fn stage_base_coverage(
        &mut self, process: u32, bytes: &[u8], windows: &SessionWindows,
    ) -> Result<(), u32> {
        let (records, tail) = bytes.as_chunks::<USER_CLIENT_BOUNDS_RECORD_BYTES>();
        if !tail.is_empty() || records.len() > USER_BASE_COVERAGE_LIMIT {
            return Err(EINVAL);
        }
        let mut coverage = [BaseCover::EMPTY; USER_BASE_COVERAGE_LIMIT];
        for (entry, record) in coverage.iter_mut().zip(records) {
            let id = u32::from_le_bytes(record[..4].try_into().unwrap());
            let identity = (process, id);
            if !windows.structural_parent(identity).is_some_and(|parent| {
                parent.0 == process && windows.owns(parent.0, parent.1)
            }) {
                return Err(EPERM);
            }
            let bounds = core::array::from_fn(|edge| {
                let offset = 4 + edge * 4;
                i32::from_le_bytes(record[offset..offset + 4].try_into().unwrap())
            });
            if empty(bounds) || intersect(bounds, SCREEN) != bounds {
                return Err(EINVAL);
            }
            let (_, _, bounds) = (BaseCover { identity, bounds }).tree(windows)?;
            *entry = BaseCover { identity, bounds };
        }
        let index = self.visible_base.map_or(0, |index| 1 - index);
        self.base_coverage[index] = coverage;
        self.base_coverage_count[index] = records.len();
        Ok(())
    }

    pub(super) fn stage_base(&mut self, position: usize, bytes: &[u8]) {
        let index = self.visible_base.map_or(0, |index| 1 - index);
        self.base[index][position..position + bytes.len()].copy_from_slice(bytes);
        if position + bytes.len() == HGC_FRAME_BYTES {
            self.visible_base = Some(index);
            self.base_coverage_count[1 - index] = 0;
        }
    }

    fn visible_base_coverage(&self) -> &[BaseCover] {
        self.visible_base.map_or(&[], |index| &self.base_coverage[index][..self.base_coverage_count[index]])
    }

    pub(super) fn base_point_candidates<'a>(
        &'a self, windows: &'a SessionWindows, root: (u32, u32), x: i32, y: i32,
    ) -> impl Iterator<Item = (usize, u32, u32)> + 'a {
        self.visible_base_coverage().iter().filter_map(move |cover| {
            let (process, window) = cover.identity;
            let [left, top, right, bottom] = cover.bounds;
            if process != root.0 || !windows.accepts_hardware_input(process)
                || !(left..right).contains(&x) || !(top..bottom).contains(&y)
            {
                return None;
            }
            let (owner, depth, _) = cover.tree(windows).ok()?;
            (owner == root).then_some((depth, window, process))
        })
    }

    fn place_pm_surface(surface: Surface, windows: &SessionWindows) -> Option<PlacedPmSurface> {
        if !surface.pm { return None; }
        let desktop = surface.window == PM_DESKTOP_SURFACE;
        let placement = if desktop && windows.pm_visible(1) {
            PmSurfacePlacement { depth: 0, top_left: [0, HGC_HEIGHT as i64], clip: SCREEN.map(i64::from) }
        } else {
            windows.pm_surface_placement(surface.window)?
        };
        let [left, y] = placement.top_left;
        let height = HGC_HEIGHT as i64;
        let top = height - y;
        let [clip_left, clip_bottom, clip_right, clip_top] = placement.clip;
        let bounds = [
            (left + i64::from(surface.bounds[0])).max(clip_left).max(0),
            (top + i64::from(surface.bounds[1])).max(height - clip_top).max(0),
            (left + i64::from(surface.bounds[2])).min(clip_right).min(HGC_WIDTH as i64),
            (top + i64::from(surface.bounds[3])).min(height - clip_bottom).min(height),
        ];
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] { return None; }
        Some(PlacedPmSurface {
            window: if desktop { 1 } else { surface.window },
            depth: placement.depth,
            origin: [left + i64::from(surface.bounds[0]), top + i64::from(surface.bounds[1])],
            bounds: bounds.map(|edge| edge as i32),
        })
    }

    /// Only the last composed PM layer can cover underlying pixels wholesale.
    pub(super) fn front_pm_plane(&self) -> Option<PmPlaneSource<'_>> {
        let (slot, placed) = self.front_pm?;
        let surface = self.surfaces[slot]?;
        let bounds @ [left, top, right, bottom] = placed.bounds;
        if surface.window != placed.window || surface.window == PM_DESKTOP_SURFACE || surface.masked
            || right - left != surface.bounds[2] - surface.bounds[0]
            || bottom - top != surface.bounds[3] - surface.bounds[1]
            || right - left > 512 || bottom - top > 512
        {
            return None;
        }
        Some(PmPlaneSource { window: surface.window, bounds, packed: &self.pixels[slot][..surface.len()] })
    }

    pub(super) fn present(&mut self, windows: &SessionWindows, display: &mut impl FrameSink) {
        self.present_region(windows, display, None);
    }

    pub(super) fn present_region(&mut self, windows: &SessionWindows, display: &mut impl FrameSink, damage: Option<[i32; 4]>) {
        let [x0, y0, x1, y1] = damage.unwrap_or(SCREEN);
        if x0 >= x1 || y0 >= y1 { return; }
        self.front_pm = None;
        let base = self.visible_base.map(|index| &self.base[index]);
        if base.is_none() && !self.pm_output { return }
        let mut order = [(0, 0, 0, (0, 0), [0; 4], 0u8); FOREIGN_LAYER_LIMIT];
        let mut count = 0;
        let mut pm_order = [(0, PlacedPmSurface::default()); PM_LAYER_LIMIT];
        let mut pm_count = 0;
        for (slot, &surface) in self.surfaces[..self.surface_end].iter().enumerate() {
            let Some(surface) = surface else { continue };
            if surface.pm {
                if let Some(placed) = Self::place_pm_surface(surface, windows) {
                    pm_order[pm_count] = (slot, placed);
                    pm_count += 1;
                }
                continue;
            }
            if base.is_none() { continue; }
            let mut ancestor_masks = 0u8;
            let Some((root, depth, bounds)) = windows.foreign_layer_clip(
                surface.owner, surface.window, surface.bounds, |identity| {
                    let (slot, ancestor) = self.masked_surface(identity)?;
                    ancestor_masks |= 1 << slot;
                    Some(ancestor.bounds)
                },
            ) else { continue };
            if !empty(bounds) {
                order[count] = (depth, surface.window, slot, root, bounds, ancestor_masks);
                count += 1;
            }
        }
        if count == 0 && pm_count == 0 && damage.is_none() {
            if let Some(base) = base {
                display.stage(0, base);
                display.present();
                return;
            }
        }
        pm_order[..pm_count].sort_unstable_by(|&(_, a), &(_, b)| {
            windows.compare_pm_surfaces((a.window, a.depth), (b.window, b.depth))
        });
        self.front_pm = pm_order[..pm_count].last().copied();
        order[..count].sort_unstable_by(|&(a_depth, a_id, a_slot, a_root, ..), &(b_depth, b_id, b_slot, b_root, ..)| {
            a_root.cmp(&b_root).then_with(|| windows.compare_branches(
                (a_depth, a_id, self.surfaces[a_slot].unwrap().owner),
                (b_depth, b_id, self.surfaces[b_slot].unwrap().owner),
            ))
        });
        let base_coverage = self.visible_base_coverage();
        let mut blockers = [0u64; FOREIGN_LAYER_LIMIT];
        for (cover_index, cover) in base_coverage.iter().enumerate() {
            let Ok((root, depth, _)) = cover.tree(windows) else { continue };
            if empty(cover.bounds) {
                continue;
            }
            for &(layer_depth, layer_id, slot, layer_root, bounds, _) in &order[..count] {
                if layer_root == root && !empty(intersect(bounds, cover.bounds)) && windows.compare_branches(
                    (layer_depth, layer_id, self.surfaces[slot].unwrap().owner),
                    (depth, cover.identity.1, cover.identity.0),
                ).is_lt() {
                    blockers[slot] |= 1 << cover_index;
                }
            }
        }
        let mut row = [0; HGC_STRIDE];
        for y in y0..y1 {
            let start = y as usize * HGC_STRIDE;
            row.copy_from_slice(base.map_or(&[0; HGC_STRIDE][..], |frame| &frame[start..start + HGC_STRIDE]));
            for &(_, _, slot, root, [left, top, right, bottom], ancestor_masks) in &order[..count] {
                if !(top..bottom).contains(&y) {
                    continue;
                }
                let surface = self.surfaces[slot].unwrap();
                let offset = (y - surface.bounds[1]) as usize * surface.stride();
                let source = &self.pixels[slot][offset..];
                let coverage = surface.coverage_row(&self.pixels[slot], y);
                let masks = core::array::from_fn::<_, FOREIGN_LAYER_LIMIT, _>(|slot| {
                    let ancestor = self.surfaces[slot].filter(|_| ancestor_masks & (1 << slot) != 0)?;
                    ancestor.coverage_row(&self.pixels[slot], y).map(|row| (ancestor.bounds[0], row))
                });
                for x in left.max(x0)..right.min(x1) {
                    if windows.top_level_at(x, y) != Some(root) {
                        continue;
                    }
                    if base_covers(base_coverage, blockers[slot], x, y) {
                        continue;
                    }
                    let source_x = (x - surface.bounds[0]) as usize;
                    if coverage.is_some_and(|coverage| !bit_is_set(coverage, source_x))
                        || masks.iter().flatten().any(|&(left, mask)| !bit_is_set(mask, (x - left) as usize))
                    {
                        continue;
                    }
                    let light = bit_is_set(source, source_x);
                    write_bit(&mut row, x as usize, light);
                }
            }
            for &(slot, placed) in &pm_order[..pm_count] {
                let [source_left, source_top] = placed.origin;
                let [left, top, right, bottom] = placed.bounds;
                if !(top..bottom).contains(&y) { continue; }
                let surface = self.surfaces[slot].unwrap();
                let start = (i64::from(y) - source_top) as usize * surface.stride();
                let source = &self.pixels[slot][start..start + surface.stride()];
                let (left, right) = (left.max(x0), right.min(x1));
                if left < right {
                    copy_bits(&mut row, left as usize, source, (i64::from(left) - source_left) as usize,
                        (right - left) as usize);
                }
            }
            if damage.is_none() {
                display.stage(start, &row);
            } else {
                let first = x0 as usize / 8;
                let end = (x1 as usize).div_ceil(8);
                for index in [first, end - 1].into_iter().take(if end - first == 1 { 1 } else { 2 }) {
                    let left = (x0 as usize).saturating_sub(index * 8).min(8);
                    let right = (x1 as usize).saturating_sub(index * 8).min(8);
                    let mask = ((0xffu16 >> left) & (0xffu16 << (8 - right))) as u8;
                    if mask != 0xff {
                        let mut previous = [0];
                        display.read_visible_span(y as usize, index, &mut previous);
                        row[index] = (row[index] & mask) | (previous[0] & !mask);
                    }
                }
                display.write_visible_span(y as usize, first, &row[first..end]);
            }
        }
        if damage.is_none() { display.present(); }
    }
}

fn copy_bits(target: &mut [u8], mut dst: usize, source: &[u8], mut src: usize, count: usize) {
    let end = dst + count;
    while dst < end && dst % 8 != 0 {
        write_bit(target, dst, bit_is_set(source, src));
        dst += 1;
        src += 1;
    }
    let bytes = (end - dst) / 8;
    if bytes != 0 {
        let target = &mut target[dst / 8..dst / 8 + bytes];
        let source = &source[src / 8..];
        let shift = src % 8;
        if shift == 0 {
            target.copy_from_slice(&source[..bytes]);
        } else {
            // Shift four bytes of pixels at once, carrying bits from the byte after each word.
            let (words, tail) = target.as_chunks_mut::<4>();
            let (source_words, _) = source[..bytes].as_chunks::<4>();
            for (index, (word, input)) in words.iter_mut().zip(source_words).enumerate() {
                let carry = u32::from(source[(index + 1) * 4]) >> (8 - shift);
                *word = ((u32::from_be_bytes(*input) << shift) | carry).to_be_bytes();
            }
            let start = 4 * words.len();
            for (byte, pair) in tail.iter_mut().zip(source[start..=bytes].windows(2)) {
                *byte = (pair[0] << shift) | (pair[1] >> (8 - shift));
            }
        }
    }
    dst += 8 * bytes;
    src += 8 * bytes;
    while dst < end {
        write_bit(target, dst, bit_is_set(source, src));
        dst += 1;
        src += 1;
    }
}

fn write_bit(row: &mut [u8], column: usize, light: bool) {
    let mask = 0x80 >> (column % 8);
    let pixel = &mut row[column / 8];
    *pixel = (*pixel & !mask) | if light { mask } else { 0 };
}

fn base_covers(coverage: &[BaseCover], mut blockers: u64, x: i32, y: i32) -> bool {
    while blockers != 0 {
        let [left, top, right, bottom] = coverage[blockers.trailing_zeros() as usize].bounds;
        if (left..right).contains(&x) && (top..bottom).contains(&y) {
            return true;
        }
        blockers &= blockers - 1;
    }
    false
}

fn bit_is_set(row: &[u8], column: usize) -> bool {
    row[column / 8] & (0x80 >> (column % 8)) != 0
}

fn empty([left, top, right, bottom]: [i32; 4]) -> bool {
    left >= right || top >= bottom
}

fn intersect(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]
}


#[cfg(test)]
#[test]
fn pm_packed_copy_preserves_neighbouring_pels() {
    let source = [0x36, 0x8e, 0x5c, 0xbb, 0xe7, 0x41, 0xa2, 0x56, 0x18];
    for start in 0..8 {
        for first in 0..8 {
            for length in 0..=64 {
                let mut actual = [0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa, 0x55, 0xaa];
                let mut expected = actual;
                for bit in 0..length {
                    write_bit(&mut expected, first + bit, bit_is_set(&source, start + bit));
                }
                copy_bits(&mut actual, first, &source, start, length);
                assert_eq!(actual, expected, "source {start}, target {first}, length {length}");
            }
        }
    }
}
