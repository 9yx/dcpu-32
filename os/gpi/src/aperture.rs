//! OS/2 pick aperture, in presentation-page coordinates.
use crate::{Gpi, GpiError, GpiResult, Point, Rect};

use crate::device::CELL_HEIGHT;
pub(crate) const INITIAL: Rect = Rect::new(-7, -7, 7, 7);

// The original list starts with a 256-byte allocation. This profile uses
// fixed storage for direct correlation in the presentation space.
pub(crate) const DIRECT_PICK_CAPACITY: usize = 64;
const PICK_STACK_CAPACITY: usize = 128;

/// Header returned by GpiQueryPickData. Direct hits populate only the tag.
#[derive(Clone, Copy, Default)]
#[repr(C, packed(2))]
pub struct PickData {
    pub segment: i32,
    pub element: u16,
    pub tag: i32,
    pub depth: u16,
}

#[derive(Clone, Copy, Default)]
#[repr(C, packed(2))]
pub(crate) struct PickFrame {
    pub offset: u16,
    pub tag: i32,
}

pub(crate) struct SegmentPicks {
    hits: [PickData; DIRECT_PICK_CAPACITY],
    depth: [u8; DIRECT_PICK_CAPACITY + 1],
    frames: [PickFrame; PICK_STACK_CAPACITY],
    count: usize,
    full: bool,
}

impl SegmentPicks {
    pub(crate) fn new() -> Self {
        Self {
            hits: [PickData::default(); DIRECT_PICK_CAPACITY],
            depth: [0; DIRECT_PICK_CAPACITY + 1],
            frames: [PickFrame::default(); PICK_STACK_CAPACITY],
            count: 0,
            full: false,
        }
    }

    pub(crate) fn record(&mut self, hit: PickData, path: &[PickFrame]) {
        if self.full || self.count == self.hits.len() {
            return;
        }
        let start = usize::from(self.depth[self.count]);
        let end = start + path.len();
        let Some(frames) = self.frames.get_mut(start..end) else {
            self.full = true;
            return;
        };
        frames.copy_from_slice(path);
        self.hits[self.count] = hit;
        self.count += 1;
        self.depth[self.count] = end as u8;
    }

    fn write_stack(&self, index: usize, output: &mut [u8]) -> (usize, bool) {
        let path = &self.frames[usize::from(self.depth[index])..usize::from(self.depth[index + 1])];
        for (frame, dst) in path.iter().zip(output.chunks_mut(6)) {
            let mut wire = [0; 6];
            wire[..2].copy_from_slice(&frame.offset.to_le_bytes());
            wire[2..].copy_from_slice(&frame.tag.to_le_bytes());
            dst.copy_from_slice(&wire[..dst.len()]);
        }
        (path.len(), output.len() < path.len() * 6)
    }
}

pub(crate) struct DirectPick {
    pub aperture: Rect,
    pub collect_tags: bool,
    pub hit: bool,
    pub overflow: bool,
}

impl Gpi<'_> {
    #[inline(always)]
    pub fn query_pick_count(&self) -> GpiResult<usize> {
        if self.is_micro() {
            return Err(GpiError::UNSUPPORTED);
        }
        Ok(self.segment_picks.as_ref().map_or(self.pick_count, |picks| picks.count))
    }

    #[inline(always)]
    pub fn query_pick_data(&self, index: i32) -> GpiResult<PickData> {
        let index = self.pick_index(index)?;
        if let Some(picks) = &self.segment_picks {
            return picks.hits.get(index).copied().ok_or(GpiError::INVALID_PARAMETER);
        }
        let tag = *self.pick_tags.get(index).ok_or(GpiError::INVALID_PARAMETER)?;
        Ok(PickData { tag, ..PickData::default() })
    }

    #[inline(always)]
    fn pick_index(&self, index: i32) -> GpiResult<usize> {
        if !(1..=self.query_pick_count()? as i32).contains(&index) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(index as usize - 1)
    }

    /// Write as many bytes of the caller path as fit and return its full depth.
    pub fn query_stack_format0(&self, index: i32, output: &mut [u8]) -> GpiResult<(usize, bool)> {
        let index = self.pick_index(index)?;
        Ok(self.segment_picks.as_ref().map_or((0, false), |picks| picks.write_stack(index, output)))
    }

    pub(crate) fn device_aperture(&self) -> GpiResult<Rect> {
        let r = self.state.aperture;
        let low = self.viewport_convert(Point::new(r.left, r.bottom), false)?;
        let high = self.viewport_convert(Point::new(r.right, r.top), false)?;
        // Bitmap correlation includes the upper and right device pels.
        let inclusive = i32::from(self.surface.selected_bitmap.is_some());
        Ok(Rect::new(
            low.x, low.y, high.x.saturating_add(inclusive), high.y.saturating_add(inclusive),
        ))
    }

    pub fn pick_aperture_position(&self) -> Point {
        let r = self.state.aperture;
        Point::new(r.left + r.width() / 2, r.bottom + r.height() / 2)
    }

    pub fn pick_aperture_size(&self) -> Point {
        let r = self.state.aperture;
        Point::new(r.width(), r.height())
    }

    pub fn set_pick_aperture_position(&mut self, center: Point) -> GpiResult<()> {
        self.place_aperture(center, self.pick_aperture_size())
    }

    pub fn set_pick_aperture_size(&mut self, option: i32, size: Option<Point>) -> GpiResult<()> {
        let size = match option {
            0 => {
                let viewport = self.page_viewport();
                // PMGPI converts the last inclusive device pel, then adds one.
                let axis = |page: i32, low: i32, high: i32| -> GpiResult<i32> {
                    let span = i64::from(high) - i64::from(low);
                    if span == 0 && page == 0 {
                        return Ok(CELL_HEIGHT);
                    }
                    if span <= 0 {
                        return Err(GpiError::INVALID_PARAMETER);
                    }
                    i32::try_from(1 + i64::from(CELL_HEIGHT - 1) * i64::from(page) / span)
                        .map_err(|_| GpiError::INVALID_PARAMETER)
                };
                Point::new(
                    axis(self.page_size.x, viewport.left, viewport.right)?,
                    axis(self.page_size.y, viewport.bottom, viewport.top)?,
                )
            }
            2 => size.ok_or(GpiError::INVALID_PARAMETER)?,
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        self.place_aperture(self.pick_aperture_position(), size)
    }

    fn place_aperture(&mut self, center: Point, size: Point) -> GpiResult<()> {
        let axis = |c: i32, size: i32| -> GpiResult<(i32, i32)> {
            if size < 0 {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let low = c.checked_sub(size / 2).ok_or(GpiError::INVALID_PARAMETER)?;
            Ok((
                low,
                low.checked_add(size).ok_or(GpiError::INVALID_PARAMETER)?,
            ))
        };
        let (left, right) = axis(center.x, size.x)?;
        let (bottom, top) = axis(center.y, size.y)?;
        self.state.aperture = Rect::new(left, bottom, right, top);
        Ok(())
    }
}
