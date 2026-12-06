//! OS/2 1.1 DevQueryCaps indices for the native direct raster display.
use core::cell::{Cell, Ref, RefCell};
use crate::bitmap::Bitmap;
use crate::{marker::DEFAULT_MARKER_SIZE, DeviceContext, Gpi, GpiError, GpiResult, Point, Rect, Rgb, SurfaceKind};
use crate::metafile::{CoordinateFormat, Metafile, Recorder};
use crate::printer::{self, RasterPrinter};
use crate::transform::MatrixLf;

pub use crate::printer::{PAGE_BYTES as IBM4201_PAGE_BYTES, PAGE_PELS as IBM4201_PAGE_PELS};

const CELL_WIDTH: i32 = 9;
pub(crate) const CELL_HEIGHT: i32 = 14;

pub const GRES_ATTRS: u32 = 1;
pub const GRES_SEGMENTS: u32 = 2;
pub const GRES_ALL: u32 = 4;
pub const PU_ARBITRARY: u32 = 0x04;
pub const PU_LOMETRIC: u32 = 0x0c;
pub const PU_HIMETRIC: u32 = 0x10;
pub const PU_LOENGLISH: u32 = 0x14;
pub const PU_HIENGLISH: u32 = 0x18;
pub const PU_TWIPS: u32 = 0x1c;
pub const PU_PELS: u32 = 0x0008;
pub const GPIF_SHORT: u32 = 0x0100;
pub const GPIF_LONG: u32 = 0x0200;
pub const GPIT_MICRO: u32 = 0x1000;
pub const GPIA_ASSOC: u32 = 0x4000;
pub const OD_QUEUED: i32 = 2;
pub const OD_DIRECT: i32 = 5;
pub const OD_INFO: i32 = 6;
pub const OD_METAFILE: i32 = 7;
pub const OD_MEMORY: i32 = 8;
const HERCULES_COLORS: &[Rgb] = &[Rgb::BLACK, Rgb::WHITE];

pub const CAPS_FAMILY: i32 = 0;
pub const CAPS_IO_CAPS: i32 = 1;
pub const CAPS_TECHNOLOGY: i32 = 2;
pub const CAPS_WIDTH: i32 = 4;
pub const CAPS_HEIGHT: i32 = 5;
pub const CAPS_WIDTH_IN_CHARS: i32 = 6;
pub const CAPS_HEIGHT_IN_CHARS: i32 = 7;
pub const CAPS_HORIZONTAL_RESOLUTION: i32 = 8;
pub const CAPS_VERTICAL_RESOLUTION: i32 = 9;
pub const CAPS_CHAR_WIDTH: i32 = 10;
pub const CAPS_CHAR_HEIGHT: i32 = 11;
pub const CAPS_SMALL_CHAR_WIDTH: i32 = 12;
pub const CAPS_SMALL_CHAR_HEIGHT: i32 = 13;
pub const CAPS_COLORS: i32 = 14;
pub const CAPS_COLOR_PLANES: i32 = 15;
pub const CAPS_COLOR_BITCOUNT: i32 = 16;
pub const CAPS_COLOR_TABLE_SUPPORT: i32 = 17;
pub const CAPS_FOREGROUND_MIX_SUPPORT: i32 = 19;
pub const CAPS_BACKGROUND_MIX_SUPPORT: i32 = 20;
pub const CAPS_WINDOW_BYTE_ALIGNMENT: i32 = 22;
pub const CAPS_BITMAP_FORMATS: i32 = 23;
pub const CAPS_RASTER_CAPS: i32 = 24;
pub const CAPS_MARKER_HEIGHT: i32 = 25;
pub const CAPS_MARKER_WIDTH: i32 = 26;
pub const CAPS_COLOR_INDEX: i32 = 34;
pub const CAPS_GRAPHICS_CHAR_WIDTH: i32 = 35;
pub const CAPS_GRAPHICS_CHAR_HEIGHT: i32 = 36;

// Appendix B of the 1.1 Programmer's Reference ends with CAPS_VERTICAL_FONT_RES.
pub const CAP_COUNT: usize = 39;

enum DcState<'a> {
    Closed,
    ClosedMetafile(Metafile<'a>),
    Printer { family: i32, document: Cell<PrinterDocument>, associated: bool },
    Available(DeviceContext<'a>),
    Associated(DeviceCaps),
}

#[derive(Clone, Copy)]
enum PrinterDocument {
    Ready,
    Open,
    Finished,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DriverKind {
    Raster,
    Hercules,
    Metafile,
    Printer(i32),
}

pub enum DriverInfoTarget<'handle, 'storage> {
    Device(&'handle NativeDc<'storage>),
    Bitmap(&'handle Bitmap<'storage>),
}

/// Send bytes immediately and report whether the direct printer accepted them.
pub type DirectPrinter = fn(&[u8]) -> bool;

/// Append one block to the printer driver's journal.
pub type PrinterJournal<'a> = dyn Fn(&[u8]) -> bool + 'a;

/// One staging destination for a queued printer context.
pub trait PrinterQueue {
    fn start(&self, title: &[u8]) -> bool;
    /// Append the entire block or leave it safe for the caller to retry.
    fn append(&self, bytes: &[u8]) -> bool;
    /// Consume the job even on failure. A successful submission can report an ID.
    fn finish(&self, submit: bool) -> Option<u16>;
}

struct StandardSpool<'a> {
    publish: &'a dyn Fn(&[u8]) -> bool,
    storage: RefCell<Option<&'a mut [u8]>>,
    document: Cell<PrinterDocument>,
}

/// Caller-owned HDC storage. A presentation space temporarily owns the raster.
pub struct NativeDc<'a> {
    state: RefCell<DcState<'a>>,
    direct_printer: Option<DirectPrinter>,
    raster_printer: Option<RasterPrinter<'a>>,
    printer_queue: Option<&'a dyn PrinterQueue>,
    printer_journal: Option<&'a PrinterJournal<'a>>,
    standard_spool: Option<StandardSpool<'a>>,
    driver_info: Cell<u32>,
    standard_close: Cell<bool>,
    #[cfg(feature = "pm-paint")]
    window: RefCell<Option<(u32, alloc::rc::Rc<crate::window_raster::WindowTarget>)>>,
}

const _: () = assert!(core::mem::align_of::<NativeDc<'_>>() >= 4);

impl<'a> Default for NativeDc<'a> {
    fn default() -> Self {
        Self {
            state: RefCell::new(DcState::Closed),
            direct_printer: None,
            raster_printer: None,
            printer_queue: None,
            printer_journal: None,
            standard_spool: None,
            driver_info: Cell::new(0),
            standard_close: Cell::new(false),
            #[cfg(feature = "pm-paint")]
            window: RefCell::new(None),
        }
    }
}

pub const DC_OPEN: u32 = 1;
pub const DC_STANDARD_CLOSE: u32 = 2;

impl<'a> NativeDc<'a> {
    pub fn with_direct_printer(printer: DirectPrinter) -> Self {
        let mut dc = Self::default();
        dc.direct_printer = Some(printer);
        dc
    }

    /// Bind an IBM 4201 graphics page and a buffer for its encoded print stream.
    pub fn with_raster_printer(
        port: DirectPrinter, page: &'a mut [u8], encoded: &'a mut [u8],
    ) -> GpiResult<Self> {
        let mut dc = Self::with_direct_printer(port);
        dc.raster_printer = Some(RasterPrinter::new(page, encoded).ok_or(GpiError::CAPACITY)?);
        Ok(dc)
    }

    /// Supply the staging destination used by `DevOpenDC(OD_QUEUED)`.
    pub fn with_printer_queue(mut self, queue: &'a dyn PrinterQueue) -> Self {
        self.printer_queue = Some(queue);
        self
    }

    /// Record IBM_Q_STD on an OD_QUEUED HDC. Publish receives one complete MET.
    pub fn with_standard_spool(storage: &'a mut [u8], publish: &'a dyn Fn(&[u8]) -> bool) -> Self {
        let mut dc = Self::default();
        dc.standard_spool = Some(StandardSpool {
            publish, storage: RefCell::new(Some(storage)), document: Cell::new(PrinterDocument::Ready),
        });
        dc
    }

    /// Bind an append destination for DEVESC_STD_JOURNAL.
    pub fn with_printer_journal(mut self, append: &'a PrinterJournal<'a>) -> Self {
        self.printer_journal = Some(append);
        self
    }

    pub fn has_direct_printer(&self) -> bool {
        self.direct_printer.is_some()
    }

    /// Open a window-owned DC. Only the window endpoint can revoke its lease.
    #[cfg(feature = "pm-paint")]
    pub fn open_window(
        &self, window: u32, raster: alloc::rc::Rc<dyn crate::window_raster::WindowRaster>,
    ) -> GpiResult<()> {
        if window == 0 { return Err(GpiError::INVALID_HANDLE); }
        self.open_raster_context(Some(window), raster)
    }

    #[cfg(feature = "pm-paint")]
    pub fn open_display_raster(&self, raster: alloc::rc::Rc<dyn crate::window_raster::WindowRaster>) -> GpiResult<()> {
        self.open_raster_context(None, raster)
    }

    #[cfg(feature = "pm-paint")]
    fn open_raster_context(
        &self, window: Option<u32>, raster: alloc::rc::Rc<dyn crate::window_raster::WindowRaster>,
    ) -> GpiResult<()> {
        use alloc::rc::Rc;

        if self.standard_spool.is_some() { return Err(GpiError::INVALID_HANDLE); }
        let mut state = self.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        if !matches!(*state, DcState::Closed) { return Err(GpiError::INVALID_HANDLE); }
        let target = Rc::new(crate::window_raster::WindowTarget::new(raster, None)?);
        let context = DeviceContext::window_raster(target.clone());
        if let Some(window) = window {
            self.window.replace(Some((window, target)));
        }
        *state = DcState::Available(context);
        Ok(())
    }

    #[cfg(feature = "pm-paint")]
    pub fn window_handle(&self) -> Option<u32> {
        let context = self.window.try_borrow().ok()?;
        let (window, target) = context.as_ref()?;
        target.refresh().ok()?;
        Some(*window)
    }

    /// Opaque HDC used by GpiQueryDevice and PMWIN.
    pub fn handle(&self) -> *const () {
        #[cfg(feature = "pm-paint")]
        if let Some(handle) = self.window.borrow().as_ref().and_then(|(_, target)| target.handle()) {
            return core::ptr::without_provenance(handle.get() as usize);
        }
        core::ptr::from_ref(self).cast()
    }

    #[inline]
    pub fn is_open(&self) -> bool {
        #[cfg(feature = "pm-paint")]
        if self.window.borrow().is_some() { return self.window_handle().is_some(); }
        self.state.try_borrow().is_ok_and(|state| {
            matches!(*state, DcState::Available(_) | DcState::Associated(_) | DcState::Printer { .. })
        })
    }

    #[inline]
    pub fn lifecycle_flags(&self) -> Option<u32> {
        self.is_open().then(|| DC_OPEN | (u32::from(self.standard_close.get()) * DC_STANDARD_CLOSE))
    }

    #[inline]
    pub fn set_lifecycle_flags(&self, flags: u32) -> bool {
        if flags & !DC_STANDARD_CLOSE != DC_OPEN || !self.is_open() {
            return false;
        }
        self.standard_close.set(flags & DC_STANDARD_CLOSE != 0);
        true
    }

    pub fn capabilities(&self) -> Option<DeviceCaps> {
        let caps = match &*self.state.try_borrow().ok()? {
            DcState::Closed | DcState::ClosedMetafile(_) => None,
            DcState::Printer { family, .. } => Some(DeviceCaps::printer(*family)),
            DcState::Available(context) => Some(context.hdc_capabilities()),
            DcState::Associated(caps) => Some(*caps),
        }?;
        #[cfg(feature = "pm-paint")]
        if let Some((_, target)) = self.window.try_borrow().ok()?.as_ref() {
            target.refresh().ok()?;
            let Point { x: width, y: height } = target.size();
            return Some(DeviceCaps { width, height, ..caps });
        }
        Some(caps)
    }

    /// Read or replace a driver's private word, returning the previous value.
    pub fn driver_info(&self, target: &DriverInfoTarget<'_, '_>, value: Option<u32>) -> Option<u32> {
        let driver = self.capabilities()?.driver;
        if matches!(driver, DriverKind::Printer(_)) {
            return None;
        }
        let (owner, info) = match target {
            DriverInfoTarget::Device(dc) => (dc.capabilities()?.driver, &dc.driver_info),
            DriverInfoTarget::Bitmap(bitmap) => (bitmap.driver, &bitmap.driver_info),
        };
        if driver != owner {
            return None;
        }
        Some(match value {
            Some(value) => info.replace(value),
            None => info.get(),
        })
    }

    fn context(&self) -> Option<Ref<'_, DeviceContext<'a>>> {
        Ref::filter_map(self.state.try_borrow().ok()?, |state| match state {
            DcState::Available(context) => Some(context),
            _ => None,
        }).ok()
    }

    fn take_for_ps(&self, units: u32, size: Point, display: bool) -> GpiResult<(DeviceContext<'a>, Point, Rect)> {
        let mut state = self.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        if let DcState::Printer { family, associated, .. } = &mut *state {
            let raster = self.raster_printer.as_ref().filter(|_| !*associated)
                .ok_or(GpiError::INVALID_HANDLE)?;
            let extent = Point::new(printer::WIDTH as i32, printer::HEIGHT as i32);
            let mut surface = DeviceContext::from_valid_surface(
                &mut [], extent, &[Rgb::WHITE, Rgb::BLACK], SurfaceKind::Indexed,
            );
            surface.printer = Some((*family, raster.pels));
            let (size, viewport) = surface.page_geometry(units, size)?;
            *associated = true;
            return Ok((surface, size, viewport));
        }
        let DcState::Available(context) = &mut *state else { return Err(GpiError::INVALID_HANDLE) };
        context.refresh_window()?;
        let (size, viewport) = context.page_geometry(units, size)?;
        if let Some(recorder) = &mut context.recorder {
            recorder.describe_picture(units, size, MatrixLf::IDENTITY)?;
            recorder.set_display(display)?;
            recorder.initialize_view(Rect::new(0, 0, size.x, size.y), MatrixLf::IDENTITY);
        }
        let caps = context.hdc_capabilities();
        let DcState::Available(context) = core::mem::replace(&mut *state, DcState::Associated(caps)) else {
            unreachable!();
        };
        Ok((context, size, viewport))
    }
}

/// Caller-owned storage for a temporary PM presentation space.
#[cfg(feature = "pm-paint")]
#[derive(Default)]
pub struct CachedWindowPs<'a> {
    ps: Option<Gpi<'a>>,
}

#[cfg(feature = "pm-paint")]
impl<'a> CachedWindowPs<'a> {
    pub fn presentation(&mut self) -> Option<&mut Gpi<'a>> {
        self.ps.as_mut()
    }

    pub fn open(
        &mut self, display: Point, raster: alloc::rc::Rc<dyn crate::window_raster::WindowRaster>,
    ) -> GpiResult<&mut Gpi<'a>> {
        use alloc::rc::Rc;
        use crate::window_raster::WindowTarget;

        if self.ps.is_some() { return Err(GpiError::INVALID_HANDLE); }
        if display.x <= 0 || display.y <= 0 { return Err(GpiError::INVALID_PARAMETER); }
        let target = Rc::new(WindowTarget::new(raster, Some(display))?);
        let handle = target.handle().ok_or(GpiError::INVALID_HANDLE)?;
        let surface = DeviceContext::window_raster(target);
        let ps = self.ps.insert(Gpi::from_surface(surface, 850));
        ps.apply_page_geometry(PU_PELS, display, Rect::new(0, 0, display.x, display.y));
        ps.micro = true;
        ps.coordinate_format = CoordinateFormat::PcLong;
        ps.native_hdc = handle.get() as usize;
        Ok(ps)
    }

    pub fn release(&mut self, hps: *const ()) -> bool {
        if self.ps.as_ref().is_some_and(|ps| core::ptr::from_ref(ps).cast() == hps) {
            self.ps = None;
            return true;
        }
        false
    }
}

impl Drop for NativeDc<'_> {
    fn drop(&mut self) {
        if let DcState::Printer { family: OD_QUEUED, document, .. } = self.state.get_mut() {
            if matches!(document.get(), PrinterDocument::Open) {
                let _ = self.printer_queue.and_then(|queue| queue.finish(false));
            }
        }
    }
}

/// A caller-owned presentation slot with a default HDC for GpiCreatePS.
pub struct NativeDevice<'a, 'slot> {
    device: &'slot NativeDc<'a>,
    associated: Option<&'slot NativeDc<'a>>,
    presentation: &'slot mut Option<Gpi<'a>>,
}

/// Caller-owned storage for opening a device. For `OD_METAFILE`, `pixels`
/// supplies optional MET storage and `size` supplies the presentation extent.
pub struct DeviceOpen<'a> {
    pub pixels: Option<&'a mut [u8]>,
    pub size: Point,
    pub colors: &'a [Rgb],
}

pub struct MetafileOpen<'a, 'request> {
    pub storage: Option<&'a mut [u8]>,
    pub description: &'request [u8],
}

/// Count-only queries leave the corresponding output slots untouched.
pub struct DeviceNames<'a> {
    pub driver: &'a [u8],
    pub name_count: i32,
    pub names: &'a mut [[u8; 32]],
    pub descriptions: &'a mut [[u8; 64]],
    pub data_type_count: i32,
    pub data_types: &'a mut [[u8; 16]],
}

pub const IBM4201_DRIVER: &[u8] = b"IBM4201";

pub const DPDM_ERROR: i32 = -1;
pub const DPDM_NONE: i32 = 0;

pub struct DeviceModes<'a> {
    pub driver: &'a [u8],
    pub device: &'a [u8],
    pub logical_address: &'a [u8],
    pub mode: u32,
    pub driver_data: Option<&'a mut [u8]>,
}

impl DeviceModes<'_> {
    /// Hercules has no configurable device modes or driver data.
    pub fn post_hercules(&self) -> i32 {
        if self.driver.eq_ignore_ascii_case(b"DISPLAY")
            && self.device.eq_ignore_ascii_case(b"HGC")
            && matches!(self.logical_address, b"" | b"/dev/hgc")
            && self.mode <= 2
        {
            DPDM_NONE
        } else {
            DPDM_ERROR
        }
    }
}

impl DeviceNames<'_> {
    /// Enumerate the display device after the adapter confirms it is available.
    pub fn query_hercules(&mut self) -> GpiResult<()> {
        if !self.driver.eq_ignore_ascii_case(b"DISPLAY") || self.name_count < 0 || self.data_type_count < 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.name_count != 0 {
            let (Some(name), Some(description)) = (self.names.first_mut(), self.descriptions.first_mut()) else {
                return Err(GpiError::CAPACITY);
            };
            *name = [0; 32];
            name[..3].copy_from_slice(b"HGC");
            *description = [0; 64];
            let text = b"Hercules Graphics Card";
            description[..text.len()].copy_from_slice(text);
        }
        self.name_count = 1;
        // The display driver exposes no spooler data types.
        self.data_type_count = 0;
        Ok(())
    }

    pub fn query_ibm4201(&mut self) -> GpiResult<()> {
        const NAME: &[u8] = b"IBM4201\0";
        const DESCRIPTIONS: [&[u8]; 2] = [b"IBM 4201 Proprinter\0", b"IBM 4201 Proprinter II\0"];
        const TYPES: [&[u8]; 2] = [b"IBM_Q_STD\0", b"IBM_Q_RAW\0"];
        if !self.driver.eq_ignore_ascii_case(IBM4201_DRIVER) || self.name_count < 0 || self.data_type_count < 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }

        let names = (self.name_count as usize).min(DESCRIPTIONS.len());
        let types = (self.data_type_count as usize).min(TYPES.len());
        if self.names.len() < names || self.descriptions.len() < names || self.data_types.len() < types {
            return Err(GpiError::CAPACITY);
        }

        for ((name, description), &model) in self.names[..names].iter_mut()
            .zip(&mut self.descriptions[..names])
            .zip(&DESCRIPTIONS)
        {
            name[..NAME.len()].copy_from_slice(NAME);
            description[..model.len()].copy_from_slice(model);
        }
        for (slot, &data_type) in self.data_types[..types].iter_mut().zip(&TYPES) {
            slot[..data_type.len()].copy_from_slice(data_type);
        }
        self.name_count = if names == 0 { DESCRIPTIONS.len() } else { names } as i32;
        self.data_type_count = if types == 0 { TYPES.len() } else { types } as i32;
        Ok(())
    }
}

impl<'a, 'slot> NativeDevice<'a, 'slot> {
    pub fn new(
        context: DeviceContext<'a>,
        device: &'slot NativeDc<'a>,
        presentation: &'slot mut Option<Gpi<'a>>,
    ) -> GpiResult<Self> {
        if device.standard_spool.is_some() {
            return Err(GpiError::INVALID_HANDLE);
        }
        let slot = Self::unopened(device, presentation)?;
        let mut state = device.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        if !matches!(*state, DcState::Closed) {
            return Err(GpiError::INVALID_HANDLE);
        }
        *state = DcState::Available(context);
        Ok(slot)
    }

    pub fn unopened(device: &'slot NativeDc<'a>, presentation: &'slot mut Option<Gpi<'a>>) -> GpiResult<Self> {
        if presentation.is_some() {
            return Err(GpiError::INVALID_HANDLE);
        }
        Ok(Self { device, associated: None, presentation })
    }

    pub fn device_slot(&self) -> &'slot NativeDc<'a> {
        self.device
    }

    /// Validate the complete request before taking the caller's pixel buffer.
    pub fn open(&mut self, kind: i32, request: &mut DeviceOpen<'a>) -> GpiResult<()> {
        let mut state = self.device.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        if !matches!(*state, DcState::Closed) {
            return Err(GpiError::INVALID_HANDLE);
        }
        if let Some(spool) = &self.device.standard_spool {
            if kind != OD_QUEUED {
                return Err(GpiError::UNSUPPORTED);
            }
            if request.pixels.is_some() {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let extent = Point::new(printer::WIDTH as i32, printer::HEIGHT as i32);
            *state = DcState::Available(DeviceContext::from_valid_surface(
                &mut [], extent, &[Rgb::WHITE, Rgb::BLACK], SurfaceKind::QueuedMetafile,
            ));
            spool.document.set(PrinterDocument::Ready);
            return Ok(());
        }
        if self.device.has_direct_printer() {
            if !matches!(kind, OD_DIRECT | OD_INFO | OD_QUEUED) {
                return Err(GpiError::UNSUPPORTED);
            }
            if request.pixels.is_some() {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if let Some(raster) = &self.device.raster_printer {
                raster.clear();
            }
            let family = if kind == OD_QUEUED && self.device.printer_queue.is_none() {
                OD_DIRECT
            } else {
                kind
            };
            *state = DcState::Printer { family, document: Cell::new(PrinterDocument::Ready), associated: false };
            return Ok(());
        }
        if kind == OD_METAFILE {
            if request.size.x <= 0 || request.size.y <= 0 {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if let Some(storage) = request.pixels.as_deref() {
                Recorder::check_open(storage, b"")?;
            }
            let mut context = DeviceContext::from_valid_surface(
                &mut [], request.size, HERCULES_COLORS, SurfaceKind::Metafile,
            );
            if let Some(storage) = request.pixels.take() {
                context.recorder = Some(Recorder::begin_hdc(storage, b"")?);
            }
            *state = DcState::Available(context);
            return Ok(());
        }
        let (profile, size, colors) = match kind {
            OD_DIRECT => (SurfaceKind::Hercules, hercules_size(), HERCULES_COLORS),
            OD_MEMORY => (SurfaceKind::Memory, request.size, request.colors),
            _ => return Err(GpiError::UNSUPPORTED),
        };
        let length = request.pixels.as_deref().ok_or(GpiError::INVALID_PARAMETER)?.len();
        DeviceContext::validate_surface(size, length, colors)?;
        let pixels = request.pixels.take().unwrap();
        *state = DcState::Available(DeviceContext::from_valid_surface(pixels, size, colors, profile));
        Ok(())
    }

    pub fn close(&mut self) -> GpiResult<()> {
        #[cfg(feature = "pm-paint")]
        if self.device.window.borrow().is_some() { return Err(GpiError::INVALID_HANDLE); }
        let mut state = self.device.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        if let DcState::Printer { family, document, associated: false } = &*state {
            let discarded = *family != OD_QUEUED
                || !matches!(document.get(), PrinterDocument::Open)
                || self.device.printer_queue.and_then(|queue| queue.finish(false)).is_some();
            *state = DcState::Closed;
            self.device.standard_close.set(false);
            return if discarded { Ok(()) } else { Err(GpiError::INVALID_HANDLE) };
        }
        let DcState::Available(context) = &mut *state else { return Err(GpiError::INVALID_HANDLE) };
        if let Some(spool) = &self.device.standard_spool {
            if let Some(recorder) = context.recorder.take() {
                spool.storage.replace(Some(recorder.into_buffer()));
            }
            *state = DcState::Closed;
            self.device.standard_close.set(false);
            return Ok(());
        }
        *state = if let Some(recorder) = context.recorder.as_ref().filter(|_| !self.device.standard_close.get()) {
            recorder.check_finish()?;
            DcState::ClosedMetafile(context.recorder.take().ok_or(GpiError::INVALID_HANDLE)?.finish()?)
        } else {
            DcState::Closed
        };
        self.device.driver_info.set(0);
        self.device.standard_close.set(false);
        Ok(())
    }

    /// Close an engine raster DC while returning ownership of any selected bitmap.
    pub fn close_engine_dc(
        &mut self, handle: *const (), released: &mut Option<crate::bitmap::Bitmap<'a>>,
    ) -> GpiResult<()> {
        #[cfg(feature = "pm-paint")]
        if self.device.window.borrow().is_some() { return Err(GpiError::INVALID_HANDLE); }
        if handle != self.device.handle()
            || self.presentation.as_ref().is_some_and(|ps| ps.native_device_handle() != handle)
        {
            return Err(GpiError::INVALID_HANDLE);
        }
        self.with_context_mut(|context| {
            if context.metafile_device || !(context.hercules_display || context.memory_extent.is_some()) {
                return Err(GpiError::INVALID_HANDLE);
            }
            if context.selected_bitmap.is_some() {
                if released.is_some() { return Err(GpiError::INVALID_PARAMETER); }
                *released = context.selected_bitmap.take();
            }
            Ok(())
        })?;
        if self.presentation.is_some() {
            self.destroy(None)?;
        }
        self.close()
    }

    pub fn with_context<T>(&self, f: impl FnOnce(&DeviceContext<'a>) -> T) -> Option<T> {
        if self.associated.is_some_and(|dc| core::ptr::eq(dc, self.device)) {
            return self.presentation.as_ref().and_then(Gpi::associated_device).map(f);
        }
        self.device.context().map(|context| f(&context))
    }

    fn with_context_mut<T>(&mut self, f: impl FnOnce(&mut DeviceContext<'a>) -> GpiResult<T>) -> GpiResult<T> {
        if self.associated.is_some_and(|dc| core::ptr::eq(dc, self.device)) {
            let ps = self.presentation.as_mut().ok_or(GpiError::INVALID_HANDLE)?;
            return f(&mut ps.surface);
        }
        let mut state = self.device.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        let DcState::Available(context) = &mut *state else { return Err(GpiError::INVALID_HANDLE) };
        f(context)
    }

    pub fn open_metafile(&mut self, request: &mut MetafileOpen<'a, '_>) -> GpiResult<()> {
        let picture = self.presentation.as_ref().and_then(|ps| {
            self.associated
                .is_some_and(|dc| core::ptr::eq(dc, self.device))
                .then(|| (ps.page_units, ps.page_size, ps.display_enabled, ps.state))
        });
        self.with_context_mut(|context| {
            if !context.metafile_device || context.queued_metafile {
                return Err(GpiError::UNSUPPORTED);
            }
            if context.recorder.is_some() {
                return Err(GpiError::INVALID_HANDLE);
            }
            let storage = request.storage.as_deref().ok_or(GpiError::INVALID_PARAMETER)?;
            if let Some((_, _, _, state)) = &picture {
                Recorder::check_open_for_ps(storage, request.description, state)?;
            } else {
                Recorder::check_open(storage, request.description)?;
            }
            let storage = request.storage.take().ok_or(GpiError::INVALID_PARAMETER)?;
            let mut recorder = Recorder::begin_hdc(storage, request.description)?;
            if let Some((units, size, display, state)) = &picture {
                recorder.describe_picture(*units, *size, state.view)?;
                recorder.set_code_page(state.code_page)?;
                recorder.set_display(*display)?;
                recorder.initialize_view(state.field, state.default_view);
                if state.color_format != crate::color::ColorFormat::Default {
                    recorder.snapshot_colors(state)?;
                }
            }
            context.recorder = Some(recorder);
            Ok(())
        })
    }

    pub fn close_metafile(&mut self) -> GpiResult<Metafile<'a>> {
        {
            let mut state = self.device.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
            if matches!(&*state, DcState::ClosedMetafile(_)) {
                let DcState::ClosedMetafile(metafile) = core::mem::replace(&mut *state, DcState::Closed) else {
                    unreachable!();
                };
                return Ok(metafile);
            }
        }
        self.with_context_mut(|context| {
            if context.queued_metafile {
                return Err(GpiError::UNSUPPORTED);
            }
            context.recorder.as_ref().ok_or(GpiError::INVALID_HANDLE)?.check_finish()?;
            context.recorder.take().ok_or(GpiError::INVALID_HANDLE)?.finish()
        })
    }

    pub fn set_metafile_recording(&mut self, recording: bool) -> GpiResult<()> {
        if self.device.standard_spool.is_some()
            || self.associated.is_some_and(|dc| dc.standard_spool.is_some())
        {
            return Err(GpiError::UNSUPPORTED);
        }
        if self.associated.is_some_and(|dc| core::ptr::eq(dc, self.device)) {
            let ps = self.presentation.as_mut().ok_or(GpiError::INVALID_HANDLE)?;
            let active = ps.surface.recorder.as_ref().ok_or(GpiError::INVALID_HANDLE)?.is_recording();
            if active != recording && (!ps.path.is_empty() || ps.attr_depth != 0) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let font = if recording && !active { ps.metafile_font(ps.char_set())? } else { None };
            let recorder = ps.surface.recorder.as_mut().ok_or(GpiError::INVALID_HANDLE)?;
            if recording && !active {
                let fonts = Gpi::metafile_fonts(ps.fonts, &ps.set_ids);
                if fonts.clone().next().is_some() {
                    recorder.capture_resources(&ps.state, fonts)?;
                }
            }
            return recorder.set_recording(recording, Some((&ps.state, ps.display_enabled, font)));
        }
        self.with_context_mut(|context| {
            context.recorder.as_mut().ok_or(GpiError::INVALID_HANDLE)?.set_recording(recording, None)
        })
    }

    pub fn create(&mut self, size: Point, options: u32) -> GpiResult<&mut Gpi<'a>> {
        self.create_with_compatibility(size, options, false)
    }

    pub fn create_with_compatibility(
        &mut self, size: Point, options: u32, compatible_segments: bool,
    ) -> GpiResult<&mut Gpi<'a>> {
        let units = options & 0xfc;
        let storage = options & (GPIF_LONG | GPIF_SHORT);
        let kind = options & GPIT_MICRO;
        let association = options & GPIA_ASSOC;
        if options != (units | storage | kind | association) || (kind != 0 && association == 0) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let format = match (kind, storage) {
            (0, 0 | GPIF_SHORT) => CoordinateFormat::PcShort,
            (0, GPIF_LONG) | (GPIT_MICRO, 0) => CoordinateFormat::PcLong,
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        if self.presentation.is_some() {
            return Err(GpiError::INVALID_HANDLE);
        }
        let (surface, size, viewport) = if association != 0 {
            let geometry = self.device.take_for_ps(units, size, true)?;
            self.associated = Some(self.device);
            geometry
        } else {
            if size.x <= 0 || size.y <= 0 || !(PU_ARBITRARY..=PU_TWIPS).contains(&units) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            (empty_surface(), size, Rect::new(0, 0, size.x, size.y))
        };
        let ps = self.presentation.insert(Gpi::from_surface(surface, 850));
        ps.apply_page_geometry(units, size, viewport);
        ps.coordinate_format = format;
        ps.micro = kind == GPIT_MICRO;
        ps.compatible_segments = compatible_segments && !ps.micro;
        ps.associated = association != 0;
        if ps.associated {
            ps.native_hdc = self.device.handle().expose_provenance();
        }
        Ok(ps)
    }

    pub fn associate(
        &mut self,
        device: Option<&'slot NativeDc<'a>>,
        segments: &mut crate::segments::SegmentStore<'_>,
    ) -> GpiResult<()> {
        let ps = self.presentation.as_mut().ok_or(GpiError::INVALID_HANDLE)?;
        if ps.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        let viewport = if let Some(device) = device {
            if self.associated.is_some() {
                return Err(GpiError::INVALID_HANDLE);
            }
            let (surface, _, viewport) = device.take_for_ps(ps.page_units, ps.page_size, ps.display_enabled)?;
            ps.surface = surface;
            ps.associated = true;
            ps.native_hdc = device.handle().expose_provenance();
            self.associated = Some(device);
            viewport
        } else {
            let Some(device) = self.associated.take() else {
                return Ok(());
            };
            release_dc(device, ps);
            Rect::new(0, 0, ps.page_size.x, ps.page_size.y)
        };
        ps.reset_association(segments, viewport);
        Ok(())
    }

    pub fn presentation(&mut self) -> Option<&mut Gpi<'a>> {
        self.presentation.as_mut()
    }

    pub fn destroy(&mut self, segments: Option<&mut crate::segments::SegmentStore<'_>>) -> GpiResult<()> {
        let ps = self.presentation.as_mut().ok_or(GpiError::INVALID_HANDLE)?;
        // Move only the device out; the large presentation state is dropped in its slot.
        if let Some(device) = self.associated.take() {
            release_dc(device, ps);
        }
        *self.presentation = None;
        if let Some(segments) = segments {
            segments.reset_ps_segments(true);
        }
        Ok(())
    }
}

impl Drop for NativeDevice<'_, '_> {
    fn drop(&mut self) {
        if self.presentation.is_some() {
            let _ = self.destroy(None);
        }
    }
}

fn release_dc<'a>(device: &NativeDc<'a>, ps: &mut Gpi<'a>) {
    let surface = core::mem::replace(&mut ps.surface, empty_surface());
    let mut state = device.state.borrow_mut();
    if let DcState::Printer { associated, .. } = &mut *state {
        *associated = false;
    } else {
        *state = DcState::Available(surface);
    }
    ps.associated = false;
    ps.native_hdc = 0;
}

fn empty_surface<'a>() -> DeviceContext<'a> {
    DeviceContext::from_valid_surface(&mut [], Point::default(), &[Rgb::BLACK], SurfaceKind::Indexed)
}

impl<'a> Gpi<'a> {
    /// Memory presentation space. The caller supplies its page dimensions and
    /// one scratch byte per pel of the largest bitmap it intends to select.
    pub fn new_memory(pixels: &'a mut [u8], width: u32, height: u32, colors: &'a [crate::Rgb]) -> GpiResult<Self> {
        Self::new_surface(pixels, width, height, colors, 850, SurfaceKind::Memory)
    }

    /// Bind the native Hercules graphics mode with its fixed two-colour palette.
    pub fn new_hercules(pixels: &'a mut [u8]) -> GpiResult<Self> {
        Ok(Self::from_surface(DeviceContext::hercules(pixels)?, 850))
    }

    #[inline]
    pub fn query_device(&self) -> &DeviceContext<'a> {
        &self.surface
    }

    pub fn associated_device(&self) -> Option<&DeviceContext<'a>> {
        self.associated.then_some(&self.surface)
    }

    /// Opaque identity of the attached HDC in the native API.
    pub fn native_device_handle(&self) -> *const () {
        core::ptr::with_exposed_provenance(self.native_hdc)
    }

    pub fn dc_origin(&self) -> Point {
        self.surface.dc_origin
    }

    pub fn set_dc_origin(&mut self, origin: Point) -> GpiResult<()> {
        self.surface.set_dc_origin(origin)
    }

    fn reset_association(&mut self, segments: &mut crate::segments::SegmentStore<'_>, viewport: Rect) {
        let bounds = self.surface.default_clip();
        self.state = crate::SavedState::initial(
            self.initial_code_page, self.surface.default_logical_palette(), bounds,
            self.surface.default_marker_box(),
        );
        self.apply_page_geometry(self.page_units, self.page_size, viewport);
        self.attr_depth = 0;
        self.attr_base = 0;
        self.depth = 0;
        self.path.reset_bracket(true);
        segments.reset_ps_segments(false);
        self.open_segment_draw_mode = None;
    }

    /// Reset the PS and its retained segment store without rendering to the device.
    pub fn reset_ps(
        &mut self,
        segments: &mut crate::segments::SegmentStore<'_>,
        option: u32,
    ) -> GpiResult<()> {
        self.reset_ps_state(option)?;
        segments.reset_ps_segments(option & (GRES_SEGMENTS | GRES_ALL) != 0);
        Ok(())
    }

    pub(crate) fn reset_ps_state(&mut self, option: u32) -> GpiResult<()> {
        if option == 0 || option & !(GRES_ATTRS | GRES_SEGMENTS | GRES_ALL) != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let clear_segments = option & (GRES_SEGMENTS | GRES_ALL) != 0;
        let clear_resources = option & GRES_ALL != 0;
        let bounds = self.surface.default_clip();
        let palette = if clear_resources {
            self.surface.default_logical_palette()
        } else {
            self.state.palette
        };
        let mut defaults = crate::SavedState::initial(
            self.initial_code_page, palette, bounds, self.surface.default_marker_box(),
        );
        defaults.field = crate::Rect::new(0, 0, self.page_size.x, self.page_size.y);
        defaults.viewport = self.default_viewport;
        defaults.device_field = defaults.viewport;
        #[cfg(feature = "pm-paint")]
        if self.surface.window.is_some() { defaults.device_field = bounds; }
        if !clear_resources {
            defaults.color_format = self.state.color_format;
            defaults.realizable = self.state.realizable;
            defaults.loaded_colors = self.state.loaded_colors;
        } else {
            if let Some(recorder) = self.surface.recorder.as_mut() {
                recorder.clear_fonts(true)?;
            }
            self.set_ids.fill_with(|| None);
        }
        if !clear_segments {
            defaults.clip = self.state.clip;
            defaults.clip_default = self.state.clip_default;
            defaults.field = self.state.field;
            defaults.device_field = self.state.device_field;
            defaults.field_default = self.state.field_default;
            defaults.region = self.state.region;
            defaults.segment_view = self.state.segment_view;
            if self.open_segment_draw_mode.is_none() {
                defaults.view = self.state.view;
            }
            defaults.default_view = self.state.default_view;
            defaults.viewport = self.state.viewport;
            defaults.aperture = self.state.aperture;
        } else {
            self.boundary_enabled = false;
            self.boundary = crate::EMPTY_BOUNDARY;
            self.surface.user_bounds_enabled = false;
            self.surface.user_bounds = crate::EMPTY_BOUNDARY;
            self.erase_before_draw = false;
            self.display_enabled = true;
            self.correlate_enabled = false;
            self.pick_count = 0;
            self.segment_picks = None;
            self.depth = 0;
        }
        self.state = defaults;
        self.attr_depth = 0;
        self.attr_base = 0;
        if clear_segments {
            self.set_pick_aperture_size(0, None)?;
        }
        self.path.reset_bracket(clear_segments);
        self.open_segment_draw_mode = None;
        Ok(())
    }

    pub fn set_ps(
        &mut self,
        segments: &mut crate::segments::SegmentStore<'_>,
        size: Point,
        options: u32,
    ) -> GpiResult<()> {
        crate::pmgre::gre_entry6(
            self,
            options,
            size.x,
            size.y as u32,
            0,
            crate::pmgre::SET_PS,
        )?;
        self.reset_ps(segments, GRES_ALL)
    }

    pub(crate) fn set_device_page(&mut self, options: u32, size: Point) -> GpiResult<()> {
        let units = options & 0xfc;
        let (size, viewport) = self.surface.page_geometry(units, size)?;
        self.apply_page_geometry(units, size, viewport);
        Ok(())
    }

    fn apply_page_geometry(&mut self, units: u32, size: Point, viewport: Rect) {
        self.page_size = size;
        self.page_units = units;
        self.default_viewport = viewport;
        self.state.viewport = viewport;
        self.state.field = Rect::new(0, 0, size.x, size.y);
        self.state.device_field = viewport;
        self.state.field_default = true;
        #[cfg(feature = "pm-paint")]
        if self.surface.window.is_some() { self.state.device_field = self.surface.default_clip(); }
    }

    /// The default graphics character box is an inclusive pel rectangle.
    pub fn query_def_char_box(&self) -> GpiResult<Point> {
        self.default_cell_extent(crate::transform::Space::World)
    }

    pub(super) fn default_cell_extent(&self, space: crate::transform::Space) -> GpiResult<Point> {
        use crate::transform::Space;
        let mut cell = [0; 2];
        if let Some(size) = self.surface.capabilities().printer_cell() {
            cell = [size.x, size.y];
        } else {
            self.query_device_caps(CAPS_GRAPHICS_CHAR_WIDTH, &mut cell)?;
        }
        let mut corners = [Point::default(), Point::new(cell[0] - 1, cell[1] - 1)];
        self.convert(Space::Device, space, &mut corners)?;
        inclusive_cell_extent(corners)
    }

    pub fn query_ps(&self, page_size: &mut Point) -> GpiResult<u32> {
        crate::pmgre::gre_entry4_query_ps(self, page_size, 0, crate::pmgre::QUERY_PS)
            .map(|options| options & !GPIA_ASSOC)
    }

    pub fn coordinate_format(&self) -> CoordinateFormat {
        self.coordinate_format
    }

    pub fn is_micro(&self) -> bool {
        self.micro
    }

    #[inline(always)]
    pub fn allows_segment_name(&self, id: i32) -> bool {
        id >= 0 || self.compatible_segments
    }

    #[inline]
    pub fn allows_segment_name_range(&self, first: i32, last: i32) -> bool {
        !self.micro && (self.compatible_segments || first > 0 && last > 0)
    }

    pub fn query_device_caps(&self, first: i32, out: &mut [i32]) -> GpiResult<()> {
        self.query_device().query_device_caps(first, out)
    }
}

impl<'a> DeviceContext<'a> {
    pub fn memory(pixels: &'a mut [u8], width: u32, height: u32, colors: &'a [Rgb]) -> GpiResult<Self> {
        Self::new_surface(pixels, width, height, colors, SurfaceKind::Memory)
    }

    #[cfg(feature = "pm-paint")]
    fn window_raster(target: alloc::rc::Rc<crate::window_raster::WindowTarget>) -> Self {
        let mut surface = Self::from_valid_surface(&mut [], target.size(), HERCULES_COLORS, SurfaceKind::Hercules);
        surface.window = Some(target);
        surface
    }

    pub fn hercules(pixels: &'a mut [u8]) -> GpiResult<Self> {
        let size = hercules_size();
        Self::new_surface(pixels, size.x as u32, size.y as u32, HERCULES_COLORS, SurfaceKind::Hercules)
    }

    fn page_geometry(&self, units: u32, size: Point) -> GpiResult<(Point, Rect)> {
        let ratio = match units {
            PU_ARBITRARY | PU_PELS => None,
            PU_LOMETRIC => Some((10, 1)),
            PU_HIMETRIC => Some((100, 1)),
            PU_LOENGLISH => Some((1000, 254)),
            PU_HIENGLISH => Some((10000, 254)),
            PU_TWIPS => Some((14400, 254)),
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        let mm = dcpu32_gdi::DeviceProfile::Hercules
            .metrics()
            .unwrap()
            .millimeters();
        let axis = |requested: i32, pixels: i32, millimeters: i32, printer_resolution: i64|
            -> GpiResult<(i32, i32)> {
            if requested < 0 || (requested == 0 && units == PU_ARBITRARY) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if let Some((num, den)) = ratio {
                let (span, den) = if self.printer.is_some() || self.queued_metafile {
                    (i64::from(pixels) * num * 1000, den * printer_resolution)
                } else if self.hercules_display {
                    (i64::from(millimeters) * num, den)
                } else {
                    return Err(GpiError::UNSUPPORTED);
                };
                if requested == 0 {
                    return Ok((((span + den / 2) / den) as i32, pixels));
                }
                let extent = (i64::from(requested) * i64::from(pixels) * den + span / 2) / span;
                let extent = i32::try_from(extent).map_err(|_| GpiError::INVALID_PARAMETER)?;
                return Ok((requested, extent.max(1)));
            }
            let extent = if requested == 0 { pixels } else { requested };
            Ok((extent, extent))
        };
        let extent = self.device_extent();
        let (width, right) = axis(size.x, extent.x, mm.x, 4724)?;
        let (height, top) = axis(size.y, extent.y, mm.y, 2835)?;
        Ok((Point::new(width, height), Rect::new(0, 0, right, top)))
    }
}

fn hercules_size() -> Point {
    let size = dcpu32_gdi::DeviceProfile::Hercules.metrics().unwrap().pixels();
    Point::new(size.x, size.y)
}

/// Convert opposite inclusive pel corners to a graphics character cell size.
#[inline(always)]
pub fn inclusive_cell_extent([first, last]: [Point; 2]) -> GpiResult<Point> {
    let extent = |first: i32, last: i32| {
        i32::try_from(i64::from(last) - i64::from(first) + 1)
            .map_err(|_| GpiError::INVALID_PARAMETER)
    };
    Ok(Point::new(extent(first.x, last.x)?, extent(first.y, last.y)?))
}

impl DeviceContext<'_> {
    pub(crate) fn driver_kind(&self) -> DriverKind {
        if let Some((family, _)) = self.printer {
            DriverKind::Printer(family)
        } else if self.queued_metafile {
            DriverKind::Printer(OD_QUEUED)
        } else if self.hercules_display {
            DriverKind::Hercules
        } else if self.metafile_device {
            DriverKind::Metafile
        } else {
            DriverKind::Raster
        }
    }

    pub fn query_device_caps(&self, first: i32, out: &mut [i32]) -> GpiResult<()> {
        let count = i32::try_from(out.len()).map_err(|_| GpiError::INVALID_PARAMETER)?;
        crate::pmgre::gre_device_caps(self, first, out, count, 0, crate::pmgre::QUERY_DEVICE_CAPS)
            .map(|_| ())
    }

    pub(crate) fn device_caps(&self, first: i32, out: &mut [i32]) -> GpiResult<()> {
        self.capabilities().query(first, out)
    }

    pub fn capabilities(&self) -> DeviceCaps {
        if let DriverKind::Printer(family) = self.driver_kind() {
            return DeviceCaps::printer(family);
        }
        DeviceCaps {
            width: self.raster_extent().x,
            height: self.raster_extent().y,
            driver: self.driver_kind(),
            programmable: self.programmable.is_some(),
            colors: self.colors.len() as i32,
            depths: self.bitmap_depths(),
        }
    }

    fn hdc_capabilities(&self) -> DeviceCaps {
        if self.queued_metafile {
            return self.capabilities();
        }
        let extent = self.device_extent();
        DeviceCaps { width: extent.x, height: extent.y, ..self.capabilities() }
    }
}

/// Raster device properties that can be queried without borrowing its drawing surface.
#[derive(Clone, Copy)]
pub struct DeviceCaps {
    width: i32,
    height: i32,
    driver: DriverKind,
    programmable: bool,
    colors: i32,
    depths: [i32; 4],
}

pub const DEVESC_QUERYESCSUPPORT: i32 = 0;
pub const DEVESC_GETSCALINGFACTOR: i32 = 1;
pub const DEVESC_QUERYVIOCELLSIZES: i32 = 2;
pub const DEVESC_STARTDOC: i32 = 8150;
pub const DEVESC_ENDDOC: i32 = 8151;
pub const DEVESC_NEXTBAND: i32 = 8152;
pub const DEVESC_ABORTDOC: i32 = 8153;
pub const DEVESC_NEWFRAME: i32 = 16300;
pub const DEVESC_DRAFTMODE: i32 = 16301;
pub const DEVESC_FLUSHOUTPUT: i32 = 16302;
pub const DEVESC_RAWDATA: i32 = 16303;
pub const DEVESC_STD_JOURNAL: i32 = 32600;
const PRINTER_DOCUMENT_FINISHED: i32 = 1712;
const PRINTER_JOURNAL_WRITE_ERROR: i32 = 1713;

pub struct DeviceEscape<'a, 'surface> {
    pub input: &'a [u8],
    pub output: &'a mut [u8],
    pub written: usize,
    /// Borrow the attached PS when its recorder must receive this escape.
    pub presentation: Option<&'a mut Gpi<'surface>>,
}

impl<'a> NativeDc<'a> {
    pub(crate) fn play_escape(&self, code: i32, input: &[u8]) -> GpiResult<()> {
        let mut data = DeviceEscape { input, output: &mut [], written: 0, presentation: None };
        let status = self.escape(code, &mut data);
        if status < 0 || status == PRINTER_JOURNAL_WRITE_ERROR {
            return Err(GpiError::DEVICE_ERROR);
        }
        Ok(())
    }

    fn write_printer(&self, family: i32, bytes: &[u8]) -> bool {
        match family {
            OD_INFO => true,
            OD_QUEUED => self.printer_queue.is_some_and(|queue| queue.append(bytes)),
            _ => self.direct_printer.is_some_and(|port| port(bytes)),
        }
    }

    fn finish_printer_page(&self, family: i32, raster: &RasterPrinter<'_>) -> bool {
        if family == OD_INFO {
            raster.clear();
            return true;
        }
        raster.emit(|bytes| self.write_printer(family, bytes)).is_some()
    }

    pub fn escape(&self, code: i32, data: &mut DeviceEscape<'_, 'a>) -> i32 {
        if let Some(spool) = &self.standard_spool {
            return self.standard_escape(spool, code, data);
        }
        let Ok(state) = self.state.try_borrow() else { return -1 };
        let DcState::Printer { family, document, .. } = &*state else {
            let caps = self.capabilities();
            drop(state);
            return caps.map_or(-1, |caps| {
                if caps.driver == DriverKind::Metafile {
                    if (32600..32768).contains(&code) {
                        return -1;
                    }
                    if matches!(code, 8150..=24449 | 40960..=57343)
                        && self.record_metafile_escape(code, data).is_err()
                    {
                        return -1;
                    }
                }
                caps.escape(code, data)
            });
        };
        match code {
            DEVESC_QUERYESCSUPPORT => {
                let Ok(bytes) = <[u8; 4]>::try_from(data.input) else { return -1 };
                i32::from(matches!(i32::from_le_bytes(bytes),
                    DEVESC_QUERYESCSUPPORT | DEVESC_STARTDOC | DEVESC_ENDDOC | DEVESC_ABORTDOC
                    | DEVESC_NEXTBAND | DEVESC_NEWFRAME | DEVESC_DRAFTMODE | DEVESC_FLUSHOUTPUT
                    | DEVESC_RAWDATA | DEVESC_STD_JOURNAL))
            }
            DEVESC_STARTDOC | DEVESC_ENDDOC | DEVESC_ABORTDOC => {
                let current = document.get();
                let (next, status) = match (code, current) {
                    (DEVESC_STARTDOC, PrinterDocument::Open) => (PrinterDocument::Open, 1710),
                    (DEVESC_STARTDOC, current) if data.input.is_empty() => (current, 1711),
                    (DEVESC_STARTDOC, _) => (PrinterDocument::Open, 1),
                    (_, PrinterDocument::Finished) => (PrinterDocument::Finished, PRINTER_DOCUMENT_FINISHED),
                    _ => (PrinterDocument::Finished, 1),
                };
                if status == 1 {
                    let queue = self.printer_queue.filter(|_| *family == OD_QUEUED);
                    if code == DEVESC_STARTDOC && queue.is_some_and(|queue| !queue.start(data.input)) {
                        return -1;
                    }
                    if let Some(raster) = &self.raster_printer {
                        match code {
                            DEVESC_ABORTDOC => raster.clear(),
                            DEVESC_ENDDOC if matches!(current, PrinterDocument::Open) => {
                                if !self.finish_printer_page(*family, raster) {
                                    return -1;
                                }
                            }
                            _ => (),
                        }
                    }
                    if let Some(queue) = queue.filter(|_| code != DEVESC_STARTDOC
                        && matches!(current, PrinterDocument::Open))
                    {
                        // Submission consumes the staging file and must never
                        // be replayed after a partial write to the port.
                        document.set(next);
                        let Some(id) = queue.finish(code == DEVESC_ENDDOC) else { return -1; };
                        if code == DEVESC_ENDDOC && id != 0 && data.output.len() >= 2 {
                            data.output[..2].copy_from_slice(&id.to_le_bytes());
                            data.written = 2;
                        }
                    }
                }
                document.set(next);
                status
            }
            DEVESC_NEWFRAME | DEVESC_RAWDATA if *family == OD_QUEUED
                && !matches!(document.get(), PrinterDocument::Open) => -1,
            // IBM4201 in 4.99 advertises NEXTBAND, but rejects caller-managed banding.
            DEVESC_NEXTBAND => -1,
            DEVESC_NEWFRAME => {
                if self.raster_printer.as_ref().is_none_or(|raster| self.finish_printer_page(*family, raster)) {
                    1
                } else {
                    -1
                }
            }
            DEVESC_FLUSHOUTPUT if matches!(document.get(), PrinterDocument::Finished) => PRINTER_DOCUMENT_FINISHED,
            DEVESC_FLUSHOUTPUT => {
                if let Some(raster) = &self.raster_printer {
                    raster.clear();
                }
                1
            }
            DEVESC_DRAFTMODE => 1,
            DEVESC_RAWDATA if self.write_printer(*family, data.input) => 1,
            DEVESC_RAWDATA => -1,
            DEVESC_STD_JOURNAL if data.input.is_empty()
                || self.printer_journal.is_some_and(|append| append(data.input)) => 1,
            DEVESC_STD_JOURNAL => PRINTER_JOURNAL_WRITE_ERROR,
            0..=65535 => 0,
            _ => -1,
        }
    }

    fn record_metafile_escape(&self, code: i32, data: &mut DeviceEscape<'_, '_>) -> GpiResult<()> {
        let mut state = self.state.try_borrow_mut().map_err(|_| GpiError::INVALID_HANDLE)?;
        match &mut *state {
            DcState::Available(context) =>
                context.recorder.as_mut().map_or(Ok(()), |recorder| recorder.device_escape(code, data.input)),
            DcState::Associated(_) => {
                let ps = data.presentation.as_deref_mut().ok_or(GpiError::INVALID_HANDLE)?;
                if ps.native_device_handle() != self.handle() {
                    return Err(GpiError::INVALID_HANDLE);
                }
                ps.surface.recorder.as_mut().map_or(Ok(()), |recorder| recorder.device_escape(code, data.input))
            }
            _ => Err(GpiError::INVALID_HANDLE),
        }
    }

    fn standard_escape(&self, spool: &StandardSpool<'a>, code: i32, data: &mut DeviceEscape<'_, 'a>) -> i32 {
        let Ok(mut state) = self.state.try_borrow_mut() else { return -1; };
        if !matches!(*state, DcState::Available(_) | DcState::Associated(_)) {
            return -1;
        }
        let recorded = |code| matches!(code, DEVESC_NEWFRAME | DEVESC_RAWDATA | DEVESC_DRAFTMODE | DEVESC_FLUSHOUTPUT);
        if code == DEVESC_QUERYESCSUPPORT {
            let Ok(bytes) = <[u8; 4]>::try_from(data.input) else { return -1; };
            let requested = i32::from_le_bytes(bytes);
            return i32::from(recorded(requested) || matches!(requested,
                DEVESC_QUERYESCSUPPORT | DEVESC_STARTDOC | DEVESC_ENDDOC | DEVESC_ABORTDOC));
        }
        if !recorded(code) && !matches!(code, DEVESC_STARTDOC | DEVESC_ENDDOC | DEVESC_ABORTDOC) {
            return if (0..=65535).contains(&code) { 0 } else { -1 };
        }
        let current = spool.document.get();
        match (code, current) {
            (DEVESC_STARTDOC, PrinterDocument::Open) => return 1710,
            (DEVESC_STARTDOC, _) if data.input.is_empty() => return 1711,
            (DEVESC_ENDDOC | DEVESC_ABORTDOC | DEVESC_FLUSHOUTPUT, PrinterDocument::Finished) =>
                return PRINTER_DOCUMENT_FINISHED,
            (DEVESC_ABORTDOC, PrinterDocument::Ready) => {
                spool.document.set(PrinterDocument::Finished);
                return 1;
            }
            (DEVESC_FLUSHOUTPUT, PrinterDocument::Ready) => return 1,
            (_, PrinterDocument::Ready | PrinterDocument::Finished) if code != DEVESC_STARTDOC => return -1,
            _ => (),
        }

        match &mut *state {
            DcState::Available(context) => spool.change_recording(code, data.input, &mut context.recorder, None),
            DcState::Associated(_) => {
                let Some(ps) = data.presentation.as_deref_mut().filter(|ps| ps.native_device_handle() == self.handle()) else {
                    return -1;
                };
                let picture = if code == DEVESC_STARTDOC {
                    if !ps.path.is_empty() || ps.attr_depth != 0 {
                        return -1;
                    }
                    let Ok(font) = ps.metafile_font(ps.char_set()) else { return -1; };
                    Some((ps.page_units, ps.page_size, ps.display_enabled, ps.state, font))
                } else {
                    None
                };
                spool.change_recording(code, data.input, &mut ps.surface.recorder, picture)
            }
            _ => -1,
        }
    }
}

impl<'a> StandardSpool<'a> {
    fn change_recording(
        &self, code: i32, input: &[u8], active: &mut Option<Recorder<'a>>,
        picture: Option<(u32, Point, bool, crate::SavedState<'a>, Option<crate::metafile::FontMapping<'a>>)>,
    ) -> i32 {
        if code == DEVESC_STARTDOC {
            let title = input.split(|&byte| byte == 0).next().unwrap_or_default();
            let mut slot = self.storage.borrow_mut();
            let Some(storage) = slot.as_deref() else { return -1; };
            if Recorder::check_open(storage, title).is_err() {
                return -1;
            }
            let buf = slot.take().unwrap();
            let mut recorder = Recorder::begin_hdc(buf, title).expect("preflight covered the document header");
            if let Some((units, size, display, state, font)) = picture {
                let configured = recorder.describe_picture(units, size, state.view)
                    .and_then(|()| recorder.set_display(display))
                    .and_then(|()| recorder.record_resume_state(&state, font));
                if configured.is_err() {
                    *slot = Some(recorder.into_buffer());
                    return -1;
                }
            }
            *active = Some(recorder);
            self.document.set(PrinterDocument::Open);
            return 1;
        }
        if matches!(code, DEVESC_ENDDOC | DEVESC_ABORTDOC) {
            let Some(mut recorder) = active.take() else { return -1; };
            let ok = code == DEVESC_ABORTDOC || recorder.seal_standard_spool().is_ok_and(self.publish);
            self.storage.replace(Some(recorder.into_buffer()));
            self.document.set(PrinterDocument::Finished);
            return if ok { 1 } else { -1 };
        }
        if active.as_mut().is_some_and(|recorder| recorder.device_escape(code, input).is_ok()) {
            1
        } else {
            -1
        }
    }
}

/// OS/2 HCINFO form descriptor.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(C)]
pub struct HardcopyInfo {
    pub form_name: [u8; 32],
    pub size: Point,
    pub clip: Rect,
    pub pels: Point,
    pub attributes: i32,
}

impl DeviceCaps {
    fn printer(family: i32) -> Self {
        Self {
            driver: DriverKind::Printer(family), width: printer::HEIGHT as i32, height: printer::WIDTH as i32,
            colors: 2, depths: [1, 0, 0, 0], programmable: false,
        }
    }

    #[inline(always)]
    pub fn printer_cell(&self) -> Option<Point> {
        matches!(self.driver, DriverKind::Printer(_)).then_some(Point::new(12, 9))
    }

    #[inline(always)]
    pub fn query_hardcopy_caps(&self, first: i32, count: i32, has_output: bool) -> GpiResult<i32> {
        if first < 0 || count < 0 || count > 0 && !has_output {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if matches!(self.driver, DriverKind::Printer(_)) {
            return Err(GpiError::UNSUPPORTED);
        }
        // The native raster and metafile devices have no hardcopy forms.
        Ok(0)
    }

    #[inline(always)]
    pub fn escape(&self, code: i32, data: &mut DeviceEscape<'_, '_>) -> i32 {
        match code {
            DEVESC_QUERYESCSUPPORT => {
                let Ok(bytes) = <[u8; 4]>::try_from(data.input) else { return -1; };
                let query = i32::from_le_bytes(bytes);
                i32::from(query == DEVESC_QUERYESCSUPPORT
                    || self.driver == DriverKind::Hercules && query == DEVESC_QUERYVIOCELLSIZES)
            }
            DEVESC_QUERYVIOCELLSIZES if self.driver == DriverKind::Hercules => {
                let output = &mut data.output;
                let written = if output.len() >= 16 { 16 } else { (output.len() / 4 * 4).min(8) };
                let count = i32::from(written == 16);
                let Some(output) = output.get_mut(..written) else { return -1; };
                for (bytes, value) in output.chunks_exact_mut(4)
                    .zip([1_i32, count, CELL_WIDTH, CELL_HEIGHT])
                {
                    bytes.copy_from_slice(&value.to_le_bytes());
                }
                data.written = written;
                1
            }
            0..=65535 => 0,
            _ => -1,
        }
    }

    pub fn query(&self, first: i32, out: &mut [i32]) -> GpiResult<()> {
        if let DriverKind::Printer(family) = self.driver {
            // IBM4201 in OS/2 4.99 numbers this table from one.
            let values = [
                family, 2, 3, 65536, self.width, self.height, 88, 80, 2835, 4724, 9, 12,
                0, 0, self.colors, 1, self.depths[0], 0, 0, 127, 127, 0, 0, 1,
                23, 8, 8, 1, 0, 0, 0, 0, 2, 2, 2, 63,
            ];
            let start = usize::try_from(first).ok().and_then(|index| index.checked_sub(1))
                .ok_or(GpiError::INVALID_PARAMETER)?;
            let values = values.get(start..).and_then(|tail| tail.get(..out.len()))
                .filter(|values| !values.is_empty())
                .ok_or(GpiError::INVALID_PARAMETER)?;
            out.copy_from_slice(values);
            return Ok(());
        }
        let start = usize::try_from(first).map_err(|_| GpiError::INVALID_PARAMETER)?;
        if start >= CAP_COUNT || out.len() > CAP_COUNT - start {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let mut values = [0; CAP_COUNT];
        for (i, slot) in values[..out.len()].iter_mut().enumerate() {
            *slot = match first + i as i32 {
                CAPS_FAMILY => 5,                    // OD_DIRECT
                CAPS_IO_CAPS | CAPS_TECHNOLOGY => 2, // output, raster display
                CAPS_WIDTH => self.width,
                CAPS_HEIGHT => self.height,
                CAPS_WIDTH_IN_CHARS => self.width / CELL_WIDTH,
                CAPS_HEIGHT_IN_CHARS => self.height / CELL_HEIGHT,
                CAPS_HORIZONTAL_RESOLUTION | CAPS_VERTICAL_RESOLUTION if self.driver == DriverKind::Hercules => {
                    let mm = dcpu32_gdi::DeviceProfile::Hercules
                        .metrics()
                        .unwrap()
                        .millimeters();
                    let (pels, length) = if first + i as i32 == CAPS_HORIZONTAL_RESOLUTION {
                        (self.width, mm.x)
                    } else {
                        (self.height, mm.y)
                    };
                    (pels * 1000 + length / 2) / length
                }
                CAPS_CHAR_WIDTH | CAPS_GRAPHICS_CHAR_WIDTH => CELL_WIDTH,
                CAPS_CHAR_HEIGHT | CAPS_GRAPHICS_CHAR_HEIGHT => CELL_HEIGHT,
                CAPS_SMALL_CHAR_WIDTH | CAPS_SMALL_CHAR_HEIGHT => 0,
                CAPS_COLOR_TABLE_SUPPORT => if self.programmable { 8 } else { 0 },
                CAPS_COLORS => self.colors,
                CAPS_COLOR_PLANES => 1,
                CAPS_COLOR_BITCOUNT => self.depths[0],
                CAPS_FOREGROUND_MIX_SUPPORT => 1 | 2 | 8 | 16 | 32 | 64,
                CAPS_BACKGROUND_MIX_SUPPORT => 1 | 2 | 8 | 16,
                CAPS_WINDOW_BYTE_ALIGNMENT => 2, // no alignment required
                CAPS_BITMAP_FORMATS => self.depths.len() as i32,
                CAPS_RASTER_CAPS => 1 | 4 | 16 | 32, // BitBlt, scaling, SetPel, raster fonts
                CAPS_MARKER_HEIGHT | CAPS_MARKER_WIDTH => DEFAULT_MARKER_SIZE,
                CAPS_COLOR_INDEX => i32::from(u8::MAX),
                _ => return Err(GpiError::UNSUPPORTED),
            };
        }
        out.copy_from_slice(&values[..out.len()]);
        Ok(())
    }
}
