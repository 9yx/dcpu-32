//! POSIX adapter for a GPI window raster owned by the graphics service.

extern crate alloc;

use alloc::{rc::Rc, vec::Vec};
use core::{cell::{Cell, RefCell}, num::NonZeroU32};

use dcpu32_gpi::{device::{CachedWindowPs, NativeDc}, region::Region, window_raster::{WindowGeometry, WindowRaster}, GpiError, GpiResult, Point, Rect};
use dcpu32_gpi::{font::ImageFont, logical_font::FontCatalog, Gpi};
use dcpu32_user::{
    close, ninep::pm_window_dc as wire, open, read, write, EBADF, EINTR, O_CLOEXEC, O_RDWR,
};

struct WindowDcFile {
    fd: i32,
    hwnd: Option<u32>,
    origin: Cell<Point>,
    packet: RefCell<Vec<u8>>,
}

static SYSTEM_FONT: [ImageFont<'static>; 1] = [ImageFont::hercules(
    include_bytes!("../../../crates/hgc/assets/mda9.f14"),
)];

pub(crate) fn system_font_cell() -> Point {
    let glyph = SYSTEM_FONT[0].glyph(u16::from(b' '));
    Point::new(glyph.advance, i32::from(glyph.height))
}

pub(crate) fn select_system_font(ps: &mut Gpi<'_>) -> GpiResult<()> {
    if ps.char_set() == 0 && ps.current_font().is_err() {
        ps.set_font_catalog(FontCatalog { public: &SYSTEM_FONT, private: &[] })?;
    }
    Ok(())
}

impl Drop for WindowDcFile {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

impl WindowDcFile {
    fn read_record(&self, output: &mut [u8]) -> GpiResult<usize> {
        loop {
            match read(self.fd, output) {
                Ok(count) => return Ok(count),
                Err(EINTR) => (),
                Err(EBADF) => return Err(GpiError::INVALID_HANDLE),
                Err(_) => return Err(GpiError::DEVICE_ERROR),
            }
        }
    }

    fn write_record(&self, record: &[u8]) -> GpiResult<()> {
        loop {
            match write(self.fd, record) {
                Ok(count) if count == record.len() => return Ok(()),
                Err(EINTR) => (),
                Err(EBADF) => return Err(GpiError::INVALID_HANDLE),
                _ => return Err(GpiError::DEVICE_ERROR),
            }
        }
    }
}

impl WindowRaster for WindowDcFile {
    fn window(&self) -> Option<u32> { self.hwnd }

    fn screen_origin(&self) -> Point { self.origin.get() }

    fn geometry(&self, clip: &mut Region) -> GpiResult<WindowGeometry> {
        let mut packet = self.packet.try_borrow_mut().map_err(|_| GpiError::DEVICE_ERROR)?;
        let reply = &mut packet[..wire::GEOMETRY_BYTES];
        let length = self.read_record(reply)?;
        let (header, bytes) = reply.get(..length)
            .and_then(|reply| reply.split_first_chunk::<{wire::GEOMETRY_HEADER_BYTES}>())
            .ok_or(GpiError::DEVICE_ERROR)?;
        let [w, h, x, y, count, handle] = header.as_chunks::<4>().0 else { unreachable!() };
        let (rects, tail) = bytes.as_chunks::<{wire::CLIP_RECTANGLE_BYTES}>();
        if !tail.is_empty() || u32::from_le_bytes(*count) as usize != rects.len() {
            return Err(GpiError::DEVICE_ERROR);
        }
        let [x, y] = [*x, *y].map(i32::from_le_bytes);
        clip.load_disjoint_rects(rects.iter().map(|record| {
            let fields = record.as_chunks::<2>().0;
            let [l, b, r, t] = core::array::from_fn(|i| i32::from(u16::from_le_bytes(fields[i])));
            Rect::new(l.saturating_sub(x), b.saturating_sub(y), r.saturating_sub(x), t.saturating_sub(y))
        })).map_err(|_| GpiError::DEVICE_ERROR)?;
        let handle = NonZeroU32::new(u32::from_le_bytes(*handle))
            .filter(|handle| handle.get() % wire::HANDLE_STEP == wire::FIRST_HANDLE.get())
            .ok_or(GpiError::DEVICE_ERROR)?;
        self.origin.set(Point::new(x, y));
        Ok(WindowGeometry { size: Point::new(i32::from_le_bytes(*w), i32::from_le_bytes(*h)),
            handle: Some(handle) })
    }

    fn read_span(&self, start: Point, pels: &mut [u8]) -> GpiResult<()> {
        for (index, span) in pels.chunks_mut(wire::MAX_SPAN).enumerate() {
            let x = start.x.checked_add((index * wire::MAX_SPAN) as i32).ok_or(GpiError::CAPACITY)?;
            self.write_record(&wire::span_header(wire::READ_SPAN, x, start.y, span.len() as u32))?;
            if self.read_record(span)? != span.len() { return Err(GpiError::DEVICE_ERROR); }
        }
        Ok(())
    }

    fn write_span(&self, start: Point, pels: &[u8]) -> GpiResult<()> {
        let mut packet = self.packet.try_borrow_mut().map_err(|_| GpiError::DEVICE_ERROR)?;
        for (index, span) in pels.chunks(wire::MAX_SPAN).enumerate() {
            let x = start.x.checked_add((index * wire::MAX_SPAN) as i32).ok_or(GpiError::CAPACITY)?;
            let record = &mut packet[..wire::SPAN_HEADER_BYTES + span.len()];
            record[..wire::SPAN_HEADER_BYTES].copy_from_slice(
                &wire::span_header(wire::WRITE_SPAN, x, start.y, span.len() as u32),
            );
            record[wire::SPAN_HEADER_BYTES..].copy_from_slice(span);
            self.write_record(record)?;
        }
        Ok(())
    }
}

/// Give a caller-owned native HDC a lease on the window raster.
pub fn open_window_device(hwnd: u32, dc: &NativeDc<'_>) -> GpiResult<()> {
    dc.open_window(hwnd, open_window_raster(wire::PATH, hwnd)?)
}

pub(crate) fn open_engine_display(dc: &NativeDc<'_>) -> GpiResult<()> {
    let raster = open_raster(wire::CACHE_PATH, dcpu32_win_user::pmwin::HWND_DESKTOP, None)?;
    raster.write_record(&wire::cache_clip(0))?;
    dc.open_display_raster(raster)
}

pub(crate) fn open_cached_ps<'slot, 'storage>(
    hwnd: u32, flags: Option<u32>, slot: &'slot mut CachedWindowPs<'storage>,
) -> GpiResult<&'slot mut dcpu32_gpi::Gpi<'storage>> {
    use dcpu32_user::ninep::{HGC_HEIGHT, HGC_WIDTH};

    let raster = open_window_raster(wire::CACHE_PATH, hwnd)?;
    if let Some(flags) = flags { raster.write_record(&wire::cache_clip(flags))?; }
    let ps = slot.open(Point::new(HGC_WIDTH as i32, HGC_HEIGHT as i32), raster)?;
    select_system_font(ps)?;
    Ok(ps)
}

fn open_window_raster(prefix: &[u8], hwnd: u32) -> GpiResult<Rc<WindowDcFile>> {
    open_raster(prefix, hwnd, Some(hwnd))
}

fn open_raster(prefix: &[u8], target: u32, hwnd: Option<u32>) -> GpiResult<Rc<WindowDcFile>> {
    let mut digits = [0; 20];
    let id = crate::io::number(u64::from(target), &mut digits);
    let mut path = [0; wire::PATH.len() + wire::CACHE_PATH.len() + 10];
    let length = prefix.len() + id.len();
    path[..prefix.len()].copy_from_slice(prefix);
    path[prefix.len()..length].copy_from_slice(id);
    let packet_size = wire::GEOMETRY_BYTES.max(wire::SPAN_HEADER_BYTES + wire::MAX_SPAN);
    let mut packet = Vec::new();
    packet.try_reserve_exact(packet_size).map_err(|_| GpiError::CAPACITY)?;
    packet.resize(packet_size, 0);
    let fd = open(&path[..length], O_RDWR | O_CLOEXEC).map_err(|_| GpiError::INVALID_HANDLE)?;
    Ok(Rc::new(WindowDcFile { fd, hwnd, origin: Cell::new(Point::default()), packet: RefCell::new(packet) }))
}
