//! The raster port used by presentation spaces associated with a window DC.

use alloc::{boxed::Box, rc::Rc};
use core::{cell::{Cell, RefCell}, num::NonZeroU32};

use crate::{region::Region, GpiError, GpiResult, Point, Rect};

/// Size of the client and the optional opaque HDC assigned by its device service.
pub struct WindowGeometry {
    pub size: Point,
    pub handle: Option<NonZeroU32>,
}

/// Supplies the current clip and transfers indexed pels in client coordinates.
pub trait WindowRaster {
    /// Replace the clip with the current visible region in client coordinates.
    fn geometry(&self, clip: &mut Region) -> GpiResult<WindowGeometry>;
    fn read_span(&self, start: Point, pels: &mut [u8]) -> GpiResult<()>;
    fn write_span(&self, start: Point, pels: &[u8]) -> GpiResult<()>;
}

const ROW_PELS: usize = 256;

struct PendingRow {
    start: Point,
    length: usize,
    pels: [u8; ROW_PELS],
}

pub(crate) struct WindowTarget {
    raster: Rc<dyn WindowRaster>,
    geometry: RefCell<Box<Region>>,
    size: Cell<Point>,
    handle: Option<NonZeroU32>,
    depth: Cell<usize>,
    error: Cell<Option<GpiError>>,
    row: RefCell<PendingRow>,
}

impl WindowTarget {
    pub(crate) fn new(raster: Rc<dyn WindowRaster>) -> GpiResult<Self> {
        let mut clip = Box::new(Region::EMPTY);
        let WindowGeometry { size, handle } = Self::snapshot(&*raster, &mut clip)?;
        Ok(Self {
            raster,
            geometry: RefCell::new(clip),
            size: Cell::new(size),
            handle,
            depth: Cell::new(0),
            error: Cell::new(None),
            row: RefCell::new(PendingRow { start: Point::default(), length: 0, pels: [0; ROW_PELS] }),
        })
    }

    fn snapshot(raster: &dyn WindowRaster, clip: &mut Region) -> GpiResult<WindowGeometry> {
        let geometry = raster.geometry(clip)?;
        let size = geometry.size;
        let bounds = Rect::new(0, 0, size.x, size.y);
        if size.x < 0 || size.y < 0 || clip.rectangles().any(|r| r.intersection(bounds) != Some(r)) {
            return Err(GpiError::INVALID_SURFACE);
        }
        Ok(geometry)
    }

    pub(crate) fn refresh(&self) -> GpiResult<()> {
        if self.depth.get() != 0 { return Ok(()); }
        let mut clip = self.geometry.borrow_mut();
        clip.load_disjoint_rects(core::iter::empty()).map_err(|_| GpiError::INVALID_SURFACE)?;
        let WindowGeometry { size, handle } = Self::snapshot(&*self.raster, &mut clip)?;
        if self.handle != handle { return Err(GpiError::INVALID_HANDLE); }
        self.size.set(size);
        Ok(())
    }

    pub(crate) fn size(&self) -> Point {
        self.size.get()
    }

    pub(crate) fn handle(&self) -> Option<NonZeroU32> {
        self.handle
    }

    pub(crate) fn contains(&self, point: Point) -> bool {
        self.geometry.borrow().contains(point)
    }

    pub(crate) fn for_visible_parts(
        &self, rect: Rect, mut visit: impl FnMut(Rect) -> GpiResult<()>,
    ) -> GpiResult<()> {
        for part in self.geometry.borrow().rectangles() {
            if let Some(overlap) = rect.intersection(part) { visit(overlap)?; }
        }
        Ok(())
    }

    pub(crate) fn begin(&self) -> GpiResult<()> {
        if self.depth.get() == 0 {
            self.refresh()?;
            self.error.set(None);
        }
        self.depth.set(self.depth.get() + 1);
        Ok(())
    }

    pub(crate) fn end(&self) -> GpiResult<()> {
        self.depth.set(self.depth.get() - 1);
        if self.depth.get() == 0 {
            self.flush();
            if let Some(error) = self.error.take() { return Err(error); }
        }
        Ok(())
    }

    pub(crate) fn read(&self, point: Point) -> GpiResult<u8> {
        let row = self.row.borrow();
        if row.length != 0 && row.start.y == point.y {
            let at = i64::from(point.x) - i64::from(row.start.x);
            if (0..row.length as i64).contains(&at) { return Ok(row.pels[at as usize]); }
        }
        let mut pel = [0];
        self.raster.read_span(point, &mut pel)?;
        Ok(pel[0].min(1))
    }

    fn flush(&self) {
        let mut row = self.row.borrow_mut();
        if row.length != 0 {
            if let Err(error) = self.raster.write_span(row.start, &row.pels[..row.length]) {
                self.error.set(Some(error));
            }
            row.length = 0;
        }
    }

    pub(crate) fn write(&self, point: Point, pel: u8) {
        if self.depth.get() == 0 {
            if let Err(error) = self.raster.write_span(point, &[pel]) { self.error.set(Some(error)); }
            return;
        }
        let mut row = self.row.borrow_mut();
        if row.length != 0 && row.start.y == point.y {
            let at = i64::from(point.x) - i64::from(row.start.x);
            if (0..=row.length as i64).contains(&at) && (at as usize) < ROW_PELS {
                let at = at as usize;
                row.pels[at] = pel;
                row.length = row.length.max(at + 1);
                return;
            }
        }
        drop(row);
        self.flush();
        let mut row = self.row.borrow_mut();
        row.start = point;
        row.length = 1;
        row.pels[0] = pel;
    }

    pub(crate) fn record_error(&self, error: GpiError) {
        self.error.set(Some(error));
    }
}
