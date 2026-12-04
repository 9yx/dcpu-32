#![no_std]
#![no_main]

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

use dcpu32_gdi::metafile::MetafileHandle;
use dcpu32_gdi::spool::{printer, DialogResponse, Spooler};
use dcpu32_gdi::{
    gdi_init_app, BackgroundMode, BitmapInfo, BrushHandle, ColorRef, DcHandle, DeviceCap,
    DeviceLifecycleError, DeviceProfile, DeviceRequest, DeviceTarget, EnumObjectKind, Error, Gdi,
    GdiRasterDriver, Hatch, LocalHeap, LogBrush, Object, ObjectInfo, PenHandle, PenStyle, Point,
    Rect, Rop3, StateValue,
};
use dcpu32_programs::{
    gdi_files,
    gdi_spool::{self, PosixSpoolBackend},
    hgc::{activate_device, deactivate_device, pack_frame, set_output_enabled},
    io::write_all,
    startup::Startup,
};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT as HEIGHT, HGC_WIDTH as WIDTH, LPT1_PATH};
use dcpu32_user::{
    close, exit, fork, open, open_mode, read, setuid, unlink, waitpid, EACCES, EBUSY, ENOENT,
    O_CREAT, O_EXCL, O_RDONLY, O_WRONLY,
};

const DEVICE: &[u8] = b"/dev/hgc";
const METAFILE: &[u8] = b"/tmp/gdi-demo.met";

static mut PIXELS: [u32; WIDTH * HEIGHT] = [0; WIDTH * HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];
static mut PRINTER_PIXELS: [u32; 36] = [0; 36];
static mut PRINTER_PACKED: [u8; 8] = [0; 8];
static mut PRINTER_RECORDING: [u8; 304] = [0; 304];
static mut PRINTER_UNFINISHED: [u8; 96] = [0; 96];
const OEM_PRINT: &[u8; 144] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-print.met");
static mut OEM_PRINT_BUFFER: [u8; OEM_PRINT.len()] = *OEM_PRINT;
static mut GDI: Gdi<'static> = Gdi::new();
static mut RECORDING: [u8; 240] = [0; 240];
static mut REPLAY: [u8; 240] = [0; 240];
static mut FAILED_RECORDING: [u8; 64] = [0; 64];
const OEM_METAFILE: &[u8; 364] =
    include_bytes!("../../../gdi/tests/fixtures/win101-oem-region.met");
static mut OEM_BUFFER: [u8; OEM_METAFILE.len()] = *OEM_METAFILE;
static mut OEM_PIXELS: [u32; 16 * 16] = [0; 16 * 16];
static mut TRANSFER_RECORDING: [u8; 1200] = [0; 1200];
const OEM_TRANSFERS: &[u8; 208] =
    include_bytes!("../../../gdi/tests/fixtures/win101-oem-transfer.met");
static mut OEM_TRANSFER_BUFFER: [u8; OEM_TRANSFERS.len()] = *OEM_TRANSFERS;
const OEM_SIGNED_STRETCH: &[u8; 118] =
    include_bytes!("../../../gdi/tests/fixtures/win101-oem-signed-stretch.met");
static mut OEM_SIGNED_STRETCH_BUFFER: [u8; OEM_SIGNED_STRETCH.len()] = *OEM_SIGNED_STRETCH;
const OEM_FONT: &[u8; 120] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-font.met");
static mut OEM_FONT_BUFFER: [u8; OEM_FONT.len()] = *OEM_FONT;
const OEM_ROTATED_FONT: &[u8; 120] =
    include_bytes!("../../../gdi/tests/fixtures/win101-oem-rotated-font.met");
static mut OEM_ROTATED_FONT_BUFFER: [u8; OEM_ROTATED_FONT.len()] = *OEM_ROTATED_FONT;
const PROBE_FONT: &[u8] = include_bytes!("../../../gdi/tests/fixtures/probe.fnt");
const PROBE_MODULE: &[u8; 480] = include_bytes!("../../../gdi/tests/fixtures/probe.fon");
static mut FONT_MODULE_STORAGE: [u8; PROBE_MODULE.len()] = [0; PROBE_MODULE.len()];
static mut DRIVER_TEXT_BITMAP: [u8; 12] = [0; 12];
const EGA_TRANSFER: &[u8; 106] =
    include_bytes!("../../../gdi/tests/fixtures/win101-ega-transfer.met");
static mut EGA_TRANSFER_BUFFER: [u8; EGA_TRANSFER.len()] = *EGA_TRANSFER;
static mut PACKED_EGA_BITMAP: [u8; 12] = [0; 12];
static mut EGA_CURVE_BITMAP: [u8; 3 * 4 * 24] = [0; 3 * 4 * 24];
const OEM_SHAPES: &[u8; 220] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-shapes.met");
static mut OEM_SHAPE_BUFFER: [u8; OEM_SHAPES.len()] = *OEM_SHAPES;
static mut OEM_SHAPE_PIXELS: [u32; 40 * 24] = [0; 40 * 24];
const OEM_PATHS: &[u8; 58] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-path.met");
static mut OEM_PATH_BUFFER: [u8; OEM_PATHS.len()] = *OEM_PATHS;
const OEM_FLOOD: &[u8; 30] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-flood.met");
static mut OEM_FLOOD_BUFFER: [u8; OEM_FLOOD.len()] = *OEM_FLOOD;
static mut OEM_FLOOD_SCRATCH: [u32; 990] = [0; 990];
const OEM_ESCAPE: &[u8; 62] = include_bytes!("../../../gdi/tests/fixtures/win101-oem-escape.met");
static mut OEM_ESCAPE_BUFFER: [u8; OEM_ESCAPE.len()] = *OEM_ESCAPE;

dcpu32_programs::entry!(run);

/// Lend the frame workspace to GDI before the Hercules packer needs it.
struct StartupHeap<'a>(Option<&'a mut [u8]>);

impl<'a> LocalHeap for StartupHeap<'a> {
    type Block = &'a mut [u8];

    fn allocate(&mut self, flags: u32, bytes: u32) -> Option<Self::Block> {
        let size = usize::try_from(bytes).ok()?;
        self.0.as_deref()?.get(..size)?;
        let block = self.0.take()?;
        if flags & 0x40 != 0 {
            block[..size].fill(0);
        }
        Some(block)
    }

    fn free(&mut self, block: Self::Block) {
        self.0 = Some(block);
    }
}

#[inline(never)]
fn check_gdi_startup(workspace: &mut [u8]) {
    assert!(!gdi_init_app(&mut StartupHeap(Some(
        &mut workspace[..4095]
    ))));
    workspace[4095..4097].fill(0x5a);
    let mut heap = StartupHeap(Some(workspace));
    assert!(gdi_init_app(&mut heap));
    let released = heap.0.as_deref().unwrap();
    assert_eq!(released[4095..4097], [0, 0x5a]);
    assert!(gdi_init_app(&mut heap));
    write_all(1, b"GDI startup heap verified\n").unwrap();
}

fn run(_: &Startup<'_>) -> i32 {
    // This entry point runs once, in a single-threaded process. The surfaces
    // and GDI storage occupy separate ELF data ranges.
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };

    check_gdi_startup(frame);
    let request = DeviceRequest {
        port: Some(DEVICE),
        ..DeviceRequest::from_driver_name(b"DISPLAY").unwrap()
    };
    set_output_enabled(false).unwrap();
    let information = gdi
        .open_device_context(request, DeviceTarget::Information, activate_device)
        .unwrap();
    assert_eq!(
        gdi.get_device_caps(information, DeviceCap::Width as u32),
        Ok(WIDTH as i32)
    );
    assert_eq!(
        gdi.get_device_caps(information, DeviceCap::Height as u32),
        Ok(HEIGHT as i32)
    );
    assert_eq!(
        gdi.get_device_caps(information, DeviceCap::BitsPixel as u32),
        Ok(1)
    );
    write_all(1, b"GDI information context opened\n").unwrap();
    let bitmap = gdi
        .create_compatible_bitmap(information, WIDTH as u32, HEIGHT as u32, pixels)
        .unwrap();
    gdi.delete_dc(information).unwrap();
    let dc = gdi
        .open_device_context(request, DeviceTarget::Bitmap(bitmap), activate_device)
        .unwrap();
    write_all(1, b"GDI display context opened\n").unwrap();
    let white = ColorRef::rgb(255, 255, 255);
    let bright = ColorRef::rgb(255, 0, 127);
    assert_eq!(gdi.get_nearest_color(dc, bright), Ok(white));
    let brush = gdi.create_solid_brush(bright).unwrap();
    let pen = gdi.create_pen(white).unwrap();
    gdi.select_brush(dc, brush).unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.lock_dc(dc).unwrap();
    let visible = gdi.create_rect_rgn(Rect::new(32, 32, 176, 120)).unwrap();
    gdi.set_dc_origin(dc, Point::new(32, 32)).unwrap();
    let owned_region = gdi.inquire_vis_rgn(dc).unwrap();
    gdi.select_vis_rgn(dc, Some(visible)).unwrap();
    assert_eq!(gdi.inquire_vis_rgn(dc), Ok(owned_region));
    assert_eq!(
        gdi.rgn_box(owned_region).unwrap().1,
        Rect::new(32, 32, 176, 120)
    );
    gdi.save_vis_rgn(dc).unwrap();
    let temporary_region = gdi.inquire_vis_rgn(dc).unwrap();
    assert_ne!(temporary_region, owned_region);
    gdi.restore_vis_rgn(dc).unwrap();
    assert_eq!(gdi.inquire_vis_rgn(dc), Ok(owned_region));
    assert!(gdi.rgn_box(temporary_region).is_err());
    gdi.pat_blt(dc, Rect::new(-1, -1, 145, 89), Rop3::PATCOPY)
        .unwrap();
    gdi.select_vis_rgn(dc, None).unwrap();
    gdi.set_dc_origin(dc, Point::default()).unwrap();

    let recording = unsafe { &mut *core::ptr::addr_of_mut!(RECORDING) };
    let replay = unsafe { &mut *core::ptr::addr_of_mut!(REPLAY) };
    let dashed_pen = gdi.create_styled_pen(PenStyle::Dash, 0, white).unwrap();
    let recorded_region = gdi
        .create_rect_rgn(Rect::new(70_080, -79_795, 70_083, -79_793))
        .unwrap();
    let recorded_clip = gdi.create_rect_rgn(Rect::new(80, 205, 86, 208)).unwrap();
    let recorded_frame = gdi
        .create_rect_rgn(Rect::new(70_084, -79_795, 70_088, -79_792))
        .unwrap();
    let recorded_brush = gdi.create_solid_brush(white).unwrap();
    let handle = gdi_files::record_file_metafile(gdi, METAFILE, recording, |gdi, recorder| {
        gdi.save_dc(recorder)?;
        gdi.select_pen(recorder, dashed_pen)?;
        gdi.set_background_mode(recorder, BackgroundMode::Transparent)?;
        gdi.set_window_origin(recorder, Point::new(70_000, -80_000))?;
        assert_eq!(
            gdi.gsv_selector(recorder, 0x60),
            Ok(StateValue::Point(Point::new(70_000, -80_000)))
        );
        gdi.move_to(recorder, Point::new(70_048, -79_799))?;
        gdi.line_to(recorder, Point::new(70_112, -79_799))?;
        gdi.select_clip_rgn(recorder, Some(recorded_clip))?;
        gdi.fill_rgn(recorder, recorded_region, recorded_brush)?;
        gdi.frame_rgn(recorder, recorded_frame, recorded_brush, 1, 1)?;
        gdi.restore_dc(recorder, -1)
    })
    .unwrap();
    gdi.delete_object(Object::Pen(dashed_pen)).unwrap();
    gdi.delete_object(Object::Brush(recorded_brush)).unwrap();
    gdi.delete_object(Object::Region(recorded_region)).unwrap();
    gdi.delete_object(Object::Region(recorded_clip)).unwrap();
    gdi.delete_object(Object::Region(recorded_frame)).unwrap();
    check_failed_recording(gdi);
    gdi.delete_metafile(handle).unwrap();
    let handle = gdi_files::load_metafile(gdi, METAFILE, replay).unwrap();
    unlink(METAFILE).unwrap();
    gdi.select_pen(dc, PenHandle::NULL).unwrap();
    gdi.play_metafile(dc, handle).unwrap();
    assert_eq!(gdi.select_pen(dc, pen), Ok(PenHandle::NULL));
    gdi.delete_metafile(handle).unwrap();
    let wide_pen = gdi.create_styled_pen(PenStyle::Dot, 5, white).unwrap();
    gdi.select_pen(dc, wide_pen).unwrap();
    gdi.move_to(dc, Point::new(300, 200)).unwrap();
    gdi.line_to(dc, Point::new(316, 200)).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    gdi.arc(
        dc,
        Rect::new(302, 232, 329, 251),
        Point::new(330, 241),
        Point::new(333, 241),
    )
    .unwrap();
    gdi.select_brush(dc, brush).unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.delete_object(Object::Pen(wide_pen)).unwrap();
    render_styled_curves(gdi, dc);
    render_ega_curve(gdi, dc);
    let ellipse = gdi
        .create_elliptic_rgn(Rect::new(210, 32, 250, 56))
        .unwrap();
    gdi.frame_rgn(dc, ellipse, brush, 1, 1).unwrap();
    assert_eq!(gdi.unlock_dc(dc), Ok(true));

    let hatch = gdi.create_hatch_brush(Hatch::Vertical, white).unwrap();
    gdi.set_background_color(dc, ColorRef::BLACK).unwrap();
    gdi.set_brush_origin(dc, Point::new(5, 0)).unwrap();
    gdi.select_brush(dc, hatch).unwrap();
    gdi.pat_blt(dc, Rect::new(96, 211, 104, 212), Rop3::PATCOPY)
        .unwrap();
    gdi.set_brush_origin(dc, Point::default()).unwrap();
    gdi.select_brush(dc, brush).unwrap();
    gdi.select_brush(dc, hatch).unwrap();
    gdi.pat_blt(dc, Rect::new(96, 212, 104, 213), Rop3::PATCOPY)
        .unwrap();
    gdi.select_brush(dc, brush).unwrap();
    gdi.unrealize_object(Object::Brush(hatch)).unwrap();
    let region = gdi.create_rect_rgn(Rect::new(96, 213, 104, 214)).unwrap();
    gdi.fill_rgn(dc, region, hatch).unwrap();
    render_oem_metafile(gdi, dc);
    render_oem_text(gdi, dc);
    render_packed_bitmap(gdi, dc);
    let ega = unsafe { &mut *core::ptr::addr_of_mut!(EGA_TRANSFER_BUFFER) };
    play_oem_at(gdi, dc, ega, Point::new(480, 250));
    render_oem_shapes(gdi, dc);
    render_device_escape(gdi, dc);
    check_printer(gdi, dc);

    assert!(pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    let position = gdi.current_position(dc).unwrap();
    gdi.death(dc, deactivate_device).unwrap();
    assert_eq!(dcpu32_programs::hgc::scanout().err(), Some(EBUSY));
    write_all(1, b"GDI display returned to text\n").unwrap();
    gdi.resurrect_device_context(dc, request, activate_device)
        .unwrap();
    assert_eq!(gdi.current_position(dc), Ok(position));
    assert_eq!(gdi.get_pixel(dc, Point::new(0, 0)), Ok(ColorRef::BLACK));
    assert_eq!(gdi.get_pixel(dc, Point::new(1, 0)), Ok(ColorRef::WHITE));
    write_all(1, b"GDI graphics mode restored\n").unwrap();

    assert_eq!(open(DEVICE, O_WRONLY), Err(ENOENT));
    assert_eq!(open(b"/dev/userlayer", O_WRONLY), Err(ENOENT));
    let mut buffers = dcpu32_programs::hgc::scanout().unwrap();
    assert_eq!(dcpu32_programs::hgc::scanout().err(), Some(EBUSY));
    assert_eq!(
        gdi.death(dc, deactivate_device),
        Err(DeviceLifecycleError::Driver(EBUSY))
    );
    let child = fork().unwrap();
    if child == 0 {
        setuid(1000).unwrap();
        assert_eq!(dcpu32_programs::hgc::scanout().err(), Some(EACCES));
        assert_eq!(set_output_enabled(false), Err(EACCES));
        assert_eq!(deactivate_device(DeviceProfile::Hercules), Err(EACCES));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    dcpu32_programs::hgc::present_frame(&mut buffers, frame).unwrap();
    drop(buffers);
    let mut unpublished = dcpu32_programs::hgc::scanout().unwrap();
    unpublished.write_range(0, 0, &[0xff; 257]).unwrap();
    drop(unpublished);
    write_all(1, b"native GDI frame published\n").unwrap();
    0
}

#[inline(never)]
fn check_failed_recording(gdi: &mut Gdi<'static>) {
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(FAILED_RECORDING) };
    let mut unfinished = None;
    assert_eq!(
        gdi_files::record_file_metafile(gdi, METAFILE, storage, |gdi, dc| {
            unfinished = Some(dc);
            gdi.save_dc(dc).map(|_| ())
        }),
        Err(gdi_files::GraphicsFileError::Gdi(
            dcpu32_gdi::Error::InvalidParameter
        ))
    );
    assert_eq!(
        gdi.current_position(unfinished.unwrap()),
        Err(dcpu32_gdi::Error::InvalidHandle)
    );
}

#[inline(never)]
fn check_printer(gdi: &mut Gdi<'static>, display: DcHandle) {
    const DESTINATION: &[u8] = b"/tmp/gdi-demo.pbm";
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PRINTER_PIXELS) };
    let dc = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(9, 4, pixels).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(PRINTER_RECORDING) };
    let recorder = gdi.create_metafile(storage).unwrap();
    gdi.escape_raw(recorder, printer::STARTDOC, b"GDI print\0", None)
        .unwrap();
    for point in [
        Point::new(1, 0),
        Point::new(8, 0),
        Point::new(0, 1),
        Point::new(3, 1),
    ] {
        gdi.set_pixel(recorder, point, ColorRef::BLACK).unwrap();
    }
    gdi.bit_blt(
        recorder,
        Rect::new(0, 3, 9, 4),
        recorder,
        Point::default(),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.escape_raw(recorder, printer::NEWFRAME, &[], None)
        .unwrap();
    gdi.set_pixel(recorder, Point::new(4, 2), ColorRef::BLACK)
        .unwrap();
    gdi.escape_raw(recorder, printer::NEWFRAME, &[], None)
        .unwrap();
    gdi.escape_raw(recorder, printer::ENDDOC, &[], None)
        .unwrap();
    let native = gdi.close_metafile(recorder).unwrap();

    let mut printer = printer::Printer::new(
        dc,
        DESTINATION,
        Point::new(9, 4),
        Rect::new(0, 0, 9, 4),
        Point::default(),
        2,
    )
    .unwrap();
    let mut spooler = Spooler::new(PosixSpoolBackend::new(|_: &[u8]| {
        Ok(DialogResponse::Continue)
    }));
    gdi_spool::print_pbm_metafile(
        gdi,
        native,
        &mut printer,
        &mut spooler,
        &mut [],
        &mut [0; 2],
    )
    .unwrap();
    assert_printer_output(DESTINATION);

    let packed = unsafe { &mut *core::ptr::addr_of_mut!(PRINTER_PACKED) };
    let cache = gdi
        .create_discardable_packed_bitmap(display, 9, 4, packed)
        .unwrap();
    assert_eq!(gdi.select_bitmap(dc, cache), Ok(Some(bitmap)));
    assert!(gdi.reclaim_packed_bitmap_storage(8).is_none());
    assert_eq!(gdi.select_bitmap(dc, bitmap), Ok(Some(cache)));
    let packed = gdi.reclaim_packed_bitmap_storage(8).unwrap();
    assert_eq!(
        gdi.select_bitmap(dc, cache),
        Err(dcpu32_gdi::Error::InvalidHandle)
    );
    gdi.delete_object(Object::Bitmap(cache)).unwrap();
    let packed_bitmap = gdi.create_packed_bitmap(9, 4, 1, 1, packed).unwrap();
    assert_eq!(gdi.select_bitmap(dc, packed_bitmap), Ok(Some(bitmap)));
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_PRINT_BUFFER) };
    let oem = load_oem_file(gdi, bytes);
    gdi_spool::print_pbm_metafile(gdi, oem, &mut printer, &mut spooler, &mut [], &mut [0; 2])
        .unwrap();
    assert_printer_output(DESTINATION);
    gdi.delete_metafile(oem).unwrap();

    gdi.escape(
        dc,
        dcpu32_gdi::EscapeRequest::SetAbortProcedure(Some(|_, _| false)),
    )
    .unwrap();
    assert_eq!(
        gdi_spool::print_pbm_metafile(
            gdi,
            native,
            &mut printer,
            &mut spooler,
            &mut [],
            &mut [0; 2]
        ),
        Err(gdi_spool::PrintPageError::Escape(printer::SP_APPABORT))
    );
    assert_eq!(printer.job(), None);
    assert_printer_output(DESTINATION);
    gdi.delete_metafile(native).unwrap();
    gdi.escape(dc, dcpu32_gdi::EscapeRequest::SetAbortProcedure(None))
        .unwrap();

    let storage = unsafe { &mut *core::ptr::addr_of_mut!(PRINTER_UNFINISHED) };
    let recorder = gdi.create_metafile(storage).unwrap();
    gdi.escape_raw(recorder, printer::STARTDOC, b"Unfinished", None)
        .unwrap();
    gdi.escape_raw(recorder, printer::NEWFRAME, &[], None)
        .unwrap();
    let incomplete = gdi.close_metafile(recorder).unwrap();
    assert_eq!(
        gdi_spool::print_pbm_metafile(
            gdi,
            incomplete,
            &mut printer,
            &mut spooler,
            &mut [],
            &mut [0; 2]
        ),
        Err(gdi_spool::PrintPageError::Gdi(
            dcpu32_gdi::Error::InvalidParameter
        ))
    );
    assert_eq!(printer.job(), None);
    assert_printer_output(DESTINATION);
    let storage = gdi.delete_metafile(incomplete).unwrap();
    let recorder = gdi.create_metafile(storage).unwrap();
    gdi.set_pixel(recorder, Point::default(), ColorRef::BLACK)
        .unwrap();
    let drawing = gdi.close_metafile(recorder).unwrap();
    assert_eq!(
        gdi_spool::print_pbm_metafile(
            gdi,
            drawing,
            &mut printer,
            &mut spooler,
            &mut [],
            &mut [0; 2]
        ),
        Err(gdi_spool::PrintPageError::Gdi(
            dcpu32_gdi::Error::InvalidParameter
        ))
    );
    assert_printer_output(DESTINATION);
    gdi.delete_metafile(drawing).unwrap();
    unlink(DESTINATION).unwrap();
    check_parallel_printer(gdi, dc);
    gdi.delete_dc(dc).unwrap();
    gdi.delete_packed_bitmap(packed_bitmap).unwrap();
    gdi.delete_bitmap(bitmap).unwrap();
    write_all(1, b"GDI printer file verified\n").unwrap();
}

#[inline(never)]
fn check_parallel_printer(gdi: &mut Gdi<'static>, dc: DcHandle) {
    let mut device = printer::Printer::new(
        dc,
        b"lPt1:",
        Point::new(9, 4),
        Rect::new(0, 0, 9, 4),
        Point::default(),
        2,
    )
    .unwrap();
    let mut spooler = Spooler::new(PosixSpoolBackend::new(|_: &[u8]| {
        Ok(DialogResponse::Continue)
    }));
    let fd = open(LPT1_PATH, O_WRONLY).unwrap();
    assert_eq!(open(LPT1_PATH, O_WRONLY), Err(EBUSY));
    close(fd).unwrap();
    assert_eq!(
        device.escape(
            gdi,
            &mut spooler,
            printer::QUERYESCSUPPORT,
            &printer::FLUSHOUTPUT.to_le_bytes(),
            None
        ),
        Ok(1)
    );
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::STARTDOC, b"Aborted", None),
        Ok(1)
    );
    assert_eq!(device.write(&mut spooler, b"discarded"), Ok(9));
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::FLUSHOUTPUT, &[], None),
        Ok(1)
    );
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::ABORTDOC, &[], None),
        Ok(1)
    );

    assert_eq!(
        device.escape(gdi, &mut spooler, printer::STARTDOC, b"Hercules LPT1", None),
        Ok(1)
    );
    let data: [u8; 513] = core::array::from_fn(|index| (index as u8).rotate_left(1));
    assert_eq!(device.write(&mut spooler, &data), Ok(data.len() as u32));
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::NEWFRAME, &[], None),
        Ok(1)
    );
    assert_eq!(device.write(&mut spooler, b"\r\n\x0c"), Ok(3));
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::FLUSHOUTPUT, &[], None),
        Ok(1)
    );
    write_all(1, b"GDI LPT1 job staged\n").unwrap();
    assert_eq!(
        device.escape(gdi, &mut spooler, printer::ENDDOC, &[], None),
        Ok(1)
    );
    assert_eq!(device.job(), None);
    write_all(1, b"GDI LPT1 job delivered\n").unwrap();
}

fn assert_printer_output(path: &[u8]) {
    const EXPECTED: &[u8; 30] = b"P4\n9 4\n\x40\x80\x90\0\0\0\x40\x80P4\n9 4\n\0\0\0\0\x08\0\0\0";
    let fd = open(path, O_RDONLY).unwrap();
    let mut buffer = [0; EXPECTED.len()];
    let mut filled = 0;
    while filled < buffer.len() {
        let count = read(fd, &mut buffer[filled..]).unwrap();
        assert_ne!(count, 0);
        filled += count;
    }
    assert_eq!(&buffer, EXPECTED);
    assert_eq!(read(fd, &mut [0]), Ok(0));
    close(fd).unwrap();
}

#[inline(never)]
fn render_styled_curves(gdi: &mut Gdi<'static>, dc: DcHandle) {
    let pen = gdi
        .create_styled_pen(PenStyle::Dash, 0, ColorRef::WHITE)
        .unwrap();
    gdi.save_dc(dc).unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    gdi.ellipse(dc, Rect::new(622, 102, 649, 121)).unwrap();
    gdi.round_rect(dc, Rect::new(654, 102, 681, 128), Point::new(10, 12))
        .unwrap();
    gdi.restore_dc(dc, -1).unwrap();
    gdi.delete_object(Object::Pen(pen)).unwrap();
}

#[inline(never)]
fn render_ega_curve(gdi: &mut Gdi<'static>, display: DcHandle) {
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(EGA_CURVE_BITMAP) };
    let bitmap = gdi.create_packed_bitmap(32, 24, 3, 1, storage).unwrap();
    let dc = gdi.create_compatible_dc().unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    let pen = gdi
        .create_styled_pen(PenStyle::Dash, 0, ColorRef::WHITE)
        .unwrap();
    gdi.select_pen(dc, pen).unwrap();
    gdi.select_brush(dc, BrushHandle::NULL).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    gdi.ellipse(dc, Rect::new(2, 2, 29, 21)).unwrap();
    gdi.bit_blt(
        display,
        Rect::new(620, 155, 652, 179),
        dc,
        Point::default(),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_dc(dc).unwrap();
    gdi.delete_object(Object::Pen(pen)).unwrap();
    gdi.delete_packed_bitmap(bitmap).unwrap();
}

#[inline(never)]
fn render_packed_bitmap(gdi: &mut Gdi<'static>, display: DcHandle) {
    let packed = unsafe { &mut *core::ptr::addr_of_mut!(PACKED_EGA_BITMAP) };
    let original = &EGA_TRANSFER[44..56];
    let mut read = [0; 12];
    let info = BitmapInfo {
        width_bytes: 4,
        ..BitmapInfo::with_format(5, 2, 1, 1).unwrap()
    };
    let mono = gdi
        .create_device_bitmap_indirect(info, Some(original), packed)
        .unwrap();
    assert_eq!(gdi.get_bitmap_bits(mono, &mut read), Ok(8));
    assert_eq!(read[..8], original[..8]);
    let packed = gdi.delete_packed_bitmap(mono).unwrap();
    let stock = gdi.create_device_bitmap(0, 2, 1, 1, None, &mut []).unwrap();
    assert_eq!(gdi.bitmap_dimensions(stock), Ok((1, 1)));
    let bitmap = gdi
        .create_device_bitmap(5, 2, 3, 1, Some(original), packed)
        .unwrap();
    assert_eq!(gdi.get_bitmap_bits(bitmap, &mut read), Ok(12));
    assert_eq!(read.as_slice(), original);
    assert_eq!(gdi.set_bitmap_bits(bitmap, &[0x08]), Ok(1));
    let memory = gdi.create_compatible_dc().unwrap();
    assert_eq!(
        gdi.select_object(memory, Object::Bitmap(bitmap)),
        Ok(Some(Object::Bitmap(stock)))
    );
    check_ega_objects(gdi, memory);
    assert_eq!(
        gdi.set_pixel(memory, Point::default(), ColorRef::WHITE),
        Ok(ColorRef::WHITE)
    );
    gdi.bit_blt(
        display,
        Rect::new(540, 270, 545, 272),
        memory,
        Point::default(),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_dc(memory).unwrap();
    let packed = gdi.delete_packed_bitmap(bitmap).unwrap();
    assert_eq!(
        *packed,
        [0x88, 0xff, 0x60, 0xff, 0xd8, 0xff, 0xa0, 0xff, 0xa8, 0xff, 0xc0, 0xff]
    );
}

#[inline(never)]
fn check_ega_objects(gdi: &mut Gdi<'static>, dc: DcHandle) {
    let driver = GdiRasterDriver::new(gdi, dc).unwrap();
    let mut count = 0;
    let mut last = None;
    assert_eq!(
        driver.dm_enum_obj(EnumObjectKind::Brush, &mut |brush| {
            count += 1;
            last = Some(brush);
            70_000
        }),
        Ok(70_000)
    );
    assert_eq!(count, 173);
    assert_eq!(
        last,
        Some(ObjectInfo::Brush(LogBrush::hatched(
            Hatch::Horizontal,
            ColorRef::BLACK
        )))
    );
}

#[inline(never)]
fn render_oem_metafile(gdi: &mut Gdi<'static>, display: DcHandle) {
    // These buffers belong to this one guest invocation, like the main surface.
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_BUFFER) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(OEM_PIXELS) };
    let metafile = load_oem_file(gdi, bytes);

    let memory = gdi.create_compatible_dc_from(display).unwrap();
    let bitmap = gdi
        .create_compatible_bitmap(memory, 16, 16, pixels)
        .unwrap();
    gdi.select_bitmap(memory, bitmap).unwrap();
    gdi.play_metafile(memory, metafile).unwrap();
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(TRANSFER_RECORDING) };
    let recorder = gdi.create_metafile(storage).unwrap();
    gdi.bit_blt(
        recorder,
        Rect::new(400, 250, 416, 266),
        memory,
        Point::default(),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.stretch_blt(
        recorder,
        Rect::new(430, 250, 438, 254),
        memory,
        Rect::new(0, 8, 4, 10),
        Rop3::SRCCOPY,
        &mut [],
    )
    .unwrap();
    gdi.delete_dc(memory).unwrap();
    let pixels = gdi.delete_bitmap(bitmap).unwrap();
    gdi.delete_metafile(metafile).unwrap();
    let transfer = gdi.close_metafile(recorder).unwrap();
    gdi.play_metafile(display, transfer).unwrap();
    gdi.delete_metafile(transfer).unwrap();
    render_oem_transfers(gdi, display, pixels);
}

#[inline(never)]
fn render_oem_transfers(gdi: &mut Gdi<'static>, display: DcHandle, pixels: &'static mut [u32]) {
    pixels.fill(0);
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_TRANSFER_BUFFER) };
    let metafile = load_oem_file(gdi, bytes);
    let memory = gdi.create_compatible_dc_from(display).unwrap();
    let bitmap = gdi
        .create_compatible_bitmap(memory, 16, 16, pixels)
        .unwrap();
    gdi.select_bitmap(memory, bitmap).unwrap();
    gdi.play_metafile(memory, metafile).unwrap();
    gdi.bit_blt(
        display,
        Rect::new(450, 250, 466, 266),
        memory,
        Point::default(),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_metafile(metafile).unwrap();
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_SIGNED_STRETCH_BUFFER) };
    let metafile = load_oem_file(gdi, bytes);
    gdi.set_bitmap_pixels(bitmap, &[0; 16 * 16]).unwrap();
    gdi.play_metafile(memory, metafile).unwrap();
    for (y, white_x) in [3, 3, 2, 1, 1, 0, 0].into_iter().enumerate() {
        for x in 0..5 {
            let expected = if x == white_x {
                ColorRef::WHITE
            } else {
                ColorRef::BLACK
            };
            assert_eq!(gdi.get_pixel(memory, Point::new(x, y as i32)), Ok(expected));
        }
    }
    write_all(1, b"GDI signed stretch verified\n").unwrap();
    gdi.delete_dc(memory).unwrap();
    gdi.delete_bitmap(bitmap).unwrap();
    gdi.delete_metafile(metafile).unwrap();
}

fn load_oem_file(gdi: &mut Gdi<'static>, bytes: &'static mut [u8]) -> MetafileHandle {
    let length = bytes.len();
    let metafile = gdi.get_metafile(bytes, length).unwrap();
    gdi_files::save_metafile(gdi, metafile, METAFILE).unwrap();
    let bytes = gdi.delete_metafile(metafile).unwrap();
    let metafile = gdi_files::load_metafile(gdi, METAFILE, bytes).unwrap();
    unlink(METAFILE).unwrap();
    metafile
}

#[inline(never)]
fn render_device_escape(gdi: &mut Gdi<'static>, display: DcHandle) {
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_ESCAPE_BUFFER) };
    let file = load_oem_file(gdi, bytes);
    let mut color = [0; 4];
    assert_eq!(gdi.escape_raw(display, 5, &[1, 0], Some(&mut color)), Ok(1));
    assert_eq!(u32::from_le_bytes(color), ColorRef::WHITE.raw());
    gdi.play_metafile(display, file).unwrap();

    let expected: &[(u32, &[u8])] = &[
        (0x8123, b"XYZ"),
        (4, &[1, 0, 0, 0, 0, 0]),
        (5, &[1, 0]),
        (1, &[]),
    ];
    let mut received = 0;
    gdi.play_metafile_with_driver(display, file, &mut [], &mut |dc, code, input, output| {
        assert_eq!(dc, display);
        assert_eq!((code, input), expected[received]);
        assert!(output.is_none());
        received += 1;
        Ok(1)
    })
    .unwrap();
    assert_eq!(received, expected.len());
    gdi.set_pixel(
        display,
        Point::new(600, 260),
        ColorRef::from_raw(u32::from_le_bytes(color)),
    )
    .unwrap();
    gdi.delete_metafile(file).unwrap();
}

#[inline(never)]
fn render_oem_text(gdi: &mut Gdi<'static>, display: DcHandle) {
    use dcpu32_gdi::font::LogFont;
    use dcpu32_programs::gdi_files::GraphicsFileError;

    const PATH: &[u8] = b"/tmp/gdi-demo.fon";
    assert_eq!(
        gdi_files::add_font_resource(PATH, &mut []),
        Err(GraphicsFileError::Posix(ENOENT))
    );
    assert_eq!(
        gdi_files::add_font_module(b"probe.fnt", PROBE_FONT),
        Err(GraphicsFileError::Gdi(Error::InvalidParameter))
    );
    let fd = open_mode(PATH, O_CREAT | O_EXCL | O_WRONLY, 0o600).unwrap();
    write_all(fd, PROBE_MODULE).unwrap();
    close(fd).unwrap();
    assert_eq!(
        gdi_files::add_font_resource(PATH, &mut []),
        Err(GraphicsFileError::BufferTooSmall)
    );
    assert_eq!(
        gdi_files::add_font_resource(PATH, &mut [0; PROBE_MODULE.len()]),
        Ok(2)
    );
    assert_eq!(
        gdi_files::add_font_module(b"/TMP/GDI-DEMO.FON", PROBE_MODULE),
        Ok(2)
    );
    unlink(PATH).unwrap();

    let storage = unsafe { &mut *core::ptr::addr_of_mut!(FONT_MODULE_STORAGE) };
    gdi.set_session_font_storage(storage).unwrap();
    let mut font_scratch = [0; PROBE_MODULE.len()];
    let child = fork().unwrap();
    if child == 0 {
        setuid(1000).unwrap();
        let memory = gdi.create_compatible_dc_from(display).unwrap();
        assert_eq!(gdi.enum_fonts(memory, Some(b"Probe"), |_, _, _| 1), Ok(0));
        gdi_files::refresh_session_fonts(gdi, &mut font_scratch).unwrap();
        assert_eq!(gdi.enum_fonts(memory, Some(b"Probe"), |_, _, _| 1), Ok(1));
        let font = gdi
            .create_font_indirect(&LogFont::default().with_face(b"Probe").unwrap())
            .unwrap();
        gdi.select_font(memory, font).unwrap();
        assert_eq!(gdi.text_face(memory).unwrap(), b"Probe");
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    gdi_files::refresh_session_fonts(gdi, &mut font_scratch).unwrap();

    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_FONT_BUFFER) };
    play_oem_at(gdi, display, bytes, Point::new(500, 270));
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_ROTATED_FONT_BUFFER) };
    play_oem_at(gdi, display, bytes, Point::new(610, 250));

    let memory = gdi.create_compatible_dc_from(display).unwrap();
    let request = LogFont::default().with_face(b"Probe").unwrap();
    let selected = gdi.create_font_indirect(&request).unwrap();
    gdi.select_font(memory, selected).unwrap();
    check_raster_driver(gdi, memory);
    assert_eq!(gdi_files::remove_font_resource(PATH), Ok(true));
    gdi_files::refresh_session_fonts(gdi, &mut font_scratch).unwrap();
    assert_eq!(gdi.enum_fonts(memory, Some(b"Probe"), |_, _, _| 1), Ok(1));
    assert_eq!(gdi_files::remove_font_resource(PATH), Ok(true));
    assert_eq!(gdi_files::remove_font_resource(PATH), Ok(false));
    gdi_files::refresh_session_fonts(gdi, &mut font_scratch).unwrap();
    assert_eq!(gdi.enum_fonts(memory, Some(b"Probe"), |_, _, _| 1), Ok(0));
    assert_eq!(gdi.text_face(memory).unwrap(), b"Probe");
    let new = gdi.create_font_indirect(&request).unwrap();
    assert_eq!(gdi.select_font(memory, new), Err(Error::InvalidParameter));
    gdi.delete_dc(memory).unwrap();
    gdi.delete_object(Object::Font(selected)).unwrap();
    gdi.delete_object(Object::Font(new)).unwrap();
    write_all(1, b"GDI font file verified\n").unwrap();
}

#[inline(never)]
fn check_raster_driver(gdi: &mut Gdi<'static>, dc: DcHandle) {
    use dcpu32_gdi::{
        brute, DriverOutput, DriverPrimitive, DriverRealization, DriverReply, DriverRequest,
        DriverSpanInk, DriverString, LogPen,
    };

    let bits = unsafe { &mut *core::ptr::addr_of_mut!(DRIVER_TEXT_BITMAP) };
    let bitmap = gdi.create_packed_bitmap(16, 6, 1, 1, bits).unwrap();
    gdi.select_bitmap(dc, bitmap).unwrap();
    gdi.set_background_mode(dc, BackgroundMode::Transparent)
        .unwrap();
    gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
    gdi.set_text_justification(dc, 2, 3).unwrap();
    gdi.set_text_character_extra(dc, 4).unwrap();
    let mut driver = GdiRasterDriver::new(gdi, dc).unwrap();
    let measure = DriverString::Measure(b"A");
    assert_eq!(
        brute(&mut driver, DriverRequest::StringBlt(measure)),
        Ok(DriverReply::TextExtent(Point::new(13, 6)))
    );
    assert_eq!(
        brute(
            &mut driver,
            DriverRequest::StringBlt(DriverString::Draw {
                origin: Point::default(),
                text: b"A",
                clip: None,
            })
        ),
        Ok(DriverReply::Done)
    );
    assert_eq!(
        brute(&mut driver, DriverRequest::StringBlt(measure)),
        Ok(DriverReply::TextExtent(Point::new(12, 6)))
    );
    let DriverReply::DevicePen(pen) = brute(
        &mut driver,
        DriverRequest::Realize(DriverRealization::DevicePen(LogPen::solid(ColorRef::WHITE))),
    )
    .unwrap() else {
        panic!("physical pen expected");
    };
    let scanline = DriverOutput {
        primitive: DriverPrimitive::Oem {
            style: 4,
            points: &[Point::new(0, 5), Point::new(1, 4), Point::new(6, 9)],
            scanline_ink: DriverSpanInk::DevicePen(pen),
        },
        clip: None,
    };
    assert_eq!(
        brute(&mut driver, DriverRequest::Output(scanline)),
        Ok(DriverReply::Done)
    );
    gdi.select_default_bitmap(dc).unwrap();
    assert_eq!(
        gdi.delete_packed_bitmap(bitmap).unwrap(),
        &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x73, 0x80]
    );
    gdi.set_text_justification(dc, 0, 0).unwrap();
    gdi.set_text_character_extra(dc, 0).unwrap();
}

#[inline(never)]
fn render_oem_shapes(gdi: &mut Gdi<'static>, display: DcHandle) {
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_SHAPE_BUFFER) };
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(OEM_SHAPE_PIXELS) };
    let file = load_oem_file(gdi, bytes);
    let memory = gdi.create_compatible_dc().unwrap();
    let bitmap = gdi.create_bitmap(40, 24, pixels).unwrap();
    gdi.select_bitmap(memory, bitmap).unwrap();
    gdi.play_metafile(memory, file).unwrap();
    assert_eq!(
        gdi.get_pixel(memory, Point::new(34, 7)),
        Ok(ColorRef::rgb(0x12, 0x34, 0x56))
    );
    gdi.bit_blt(
        display,
        Rect::new(560, 250, 561, 251),
        memory,
        Point::new(6, 4),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.bit_blt(
        display,
        Rect::new(570, 250, 574, 255),
        memory,
        Point::new(28, 4),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_metafile(file).unwrap();
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_PATH_BUFFER) };
    let file = load_oem_file(gdi, bytes);
    gdi.pat_blt(memory, Rect::new(0, 0, 40, 24), Rop3::BLACKNESS)
        .unwrap();
    gdi.select_pen(memory, PenHandle::WHITE).unwrap();
    gdi.play_metafile(memory, file).unwrap();
    gdi.bit_blt(
        display,
        Rect::new(560, 260, 561, 261),
        memory,
        Point::new(5, 5),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.bit_blt(
        display,
        Rect::new(561, 260, 562, 261),
        memory,
        Point::new(2, 13),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_metafile(file).unwrap();
    let bytes = unsafe { &mut *core::ptr::addr_of_mut!(OEM_FLOOD_BUFFER) };
    let scratch = unsafe { &mut *core::ptr::addr_of_mut!(OEM_FLOOD_SCRATCH) };
    let file = load_oem_file(gdi, bytes);
    gdi.pat_blt(memory, Rect::new(0, 0, 5, 7), Rop3::BLACKNESS)
        .unwrap();
    for neighbor in [
        Point::new(2, 4),
        Point::new(4, 4),
        Point::new(3, 3),
        Point::new(3, 5),
    ] {
        gdi.set_pixel(memory, neighbor, ColorRef::rgb(128, 0, 0))
            .unwrap();
    }
    gdi.play_metafile_with_scratch(memory, file, scratch)
        .unwrap();
    gdi.bit_blt(
        display,
        Rect::new(568, 260, 569, 261),
        memory,
        Point::new(3, 4),
        Rop3::SRCCOPY,
    )
    .unwrap();
    gdi.delete_dc(memory).unwrap();
    gdi.delete_bitmap(bitmap).unwrap();
    gdi.delete_metafile(file).unwrap();
}

#[inline(never)]
fn play_oem_at(gdi: &mut Gdi<'static>, display: DcHandle, bytes: &'static mut [u8], origin: Point) {
    let metafile = load_oem_file(gdi, bytes);
    gdi.set_dc_origin(display, origin).unwrap();
    gdi.play_metafile(display, metafile).unwrap();
    gdi.set_dc_origin(display, Point::default()).unwrap();
    gdi.delete_metafile(metafile).unwrap();
}
