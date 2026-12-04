#![no_std]
#![no_main]

extern crate alloc;

use dcpu32_gdi::{ColorRef, DeviceRequest, DeviceTarget, Gdi, Point};
use dcpu32_programs::{hgc, io::write_all, opentype::OpenTypeFace, startup::Startup};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH};

dcpu32_programs::entry!(run, report_panic);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

static mut PIXELS: [u32; HGC_WIDTH * HGC_HEIGHT] = [0; HGC_WIDTH * HGC_HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];
static mut GDI: Gdi<'static> = Gdi::new();

fn report_panic(info: &core::panic::PanicInfo<'_>) {
    use core::fmt::{self, Write};
    struct Stderr;
    impl Write for Stderr {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            write_all(2, text.as_bytes()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Stderr, "font-demo: {info}");
}

fn run(start: &Startup<'_>) -> i32 {
    let path = start.operands().next().unwrap_or(b"/font.ttf");
    let font = OpenTypeFace::open(path, 0).unwrap();
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let gdi = unsafe { &mut *core::ptr::addr_of_mut!(GDI) };
    let bitmap = gdi.create_bitmap(HGC_WIDTH as u32, HGC_HEIGHT as u32, pixels).unwrap();
    let dc = gdi.open_device_context(DeviceRequest::from_driver_name(b"DISPLAY").unwrap(),
        DeviceTarget::Bitmap(bitmap), hgc::activate_device).unwrap();
    let end = font.draw_text(gdi, dc, Point::new(16, 68), "Fontations • GDI", 40, ColorRef::WHITE).unwrap();
    assert!(end > 16);
    assert!(hgc::pack_frame(gdi.bitmap_pixels(bitmap).unwrap(), frame));
    assert!(frame.iter().any(|&byte| byte != 0));
    hgc::present_frame(&mut hgc::scanout().unwrap(), frame).unwrap();
    write_all(1, b"Fontations frame presented\n").unwrap();
    0
}
