#![no_std]
#![no_main]

extern crate alloc;

use dcpu32_gpi::{Gpi, Point, Rgb};
use dcpu32_programs::{hgc, io::write_all, opentype::OpenTypeFace, startup::Startup};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH};

dcpu32_programs::entry!(run, report_panic);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

static mut PIXELS: [u8; HGC_WIDTH * HGC_HEIGHT] = [0; HGC_WIDTH * HGC_HEIGHT];
static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];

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
    use core::{ffi::c_void, ptr};
    use dcpu32_user::ffi::{pthread_attr_setstacksize, pthread_create, PthreadAttr};

    unsafe extern "C" fn worker(context: *mut c_void) -> *mut c_void {
        let start = unsafe { &*context.cast::<Startup<'_>>() };
        ptr::without_provenance_mut(render(start) as usize)
    }

    // Building the native presentation space and rasterizing a font can
    // exceed the 64 KiB initial stack. Use a guarded POSIX thread stack.
    let mut attributes = PthreadAttr::default();
    assert_eq!(unsafe { pthread_attr_setstacksize(&mut attributes, 256 * 1024) }, 0);
    let mut thread = 0;
    // The startup data remains valid until the paint thread has joined.
    let context = ptr::from_ref(start).cast_mut().cast();
    assert_eq!(unsafe { pthread_create(&mut thread, &attributes, worker, context) }, 0);
    loop {
        match dcpu32_user::pthread::thread_join(thread) {
            Ok(status) => return status as i32,
            Err(dcpu32_user::EINTR) => (),
            Err(_) => dcpu32_user::exit(1),
        }
    }
}

fn render(start: &Startup<'_>) -> i32 {
    use dcpu32_user::ffi::{setlocale, LC_CTYPE};

    assert!(!unsafe { setlocale(LC_CTYPE, c"".as_ptr()) }.is_null());
    let mut operands = start.operands();
    let path = operands.next().unwrap_or(b"/font.ttf");
    let text = operands.next().unwrap_or(b"Fontations GPI");
    let font = OpenTypeFace::open(path, 0).unwrap();
    let pixels = unsafe { &mut *core::ptr::addr_of_mut!(PIXELS) };
    if operands.next() == Some(b"overlay") {
        return show_overlay(&font, text, pixels);
    }
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    let mut ps = Gpi::new(pixels, HGC_WIDTH as u32, HGC_HEIGHT as u32, &[Rgb::BLACK, Rgb::WHITE]).unwrap();
    ps.set_foreground(-2).unwrap();
    let end = font.draw_gpi_locale_text(&mut ps, Point::new(16, HGC_HEIGHT as i32 - 68), text, 40).unwrap();
    assert!(end > 16);
    hgc::publish_gpi_frame(&ps, frame).unwrap();
    assert!(frame.iter().any(|&byte| byte != 0));
    report_codeset();
    write_all(1, b"Fontations frame presented\n").unwrap();
    0
}

fn report_codeset() {
    write_all(1, b"Fontations LC_CTYPE ").unwrap();
    write_all(1, dcpu32_user::ffi::ctype_codeset().name()).unwrap();
    write_all(1, b"\n").unwrap();
}

fn show_overlay(font: &OpenTypeFace, text: &[u8], pixels: &mut [u8]) -> i32 {
    use dcpu32_user::sysmem::{Collection, Constraints, GPU_HEIGHT, GPU_SCANOUT, GPU_WIDTH, XRGB8888};

    const WIDTH: u32 = 420;
    const HEIGHT: u32 = 96;
    let palette = [Rgb::new(22, 39, 65), Rgb::WHITE];
    let mut ps = Gpi::new(
        &mut pixels[..(WIDTH * HEIGHT) as usize], WIDTH, HEIGHT,
        &palette,
    ).unwrap();
    ps.set_foreground(-2).unwrap();
    assert!(font.draw_gpi_locale_text(&mut ps, Point::new(16, 29), text, 32).unwrap() > 16);
    let primary = Collection::create(Constraints::exact(XRGB8888, GPU_WIDTH, GPU_HEIGHT, 1), GPU_SCANOUT).unwrap();
    primary.present_rect(0, 0, 0, 1, 1).unwrap();
    let mut layer = Collection::create(Constraints::exact(XRGB8888, WIDTH, HEIGHT, 1), 0).unwrap();
    dcpu32_programs::gpu::write_gpi_overlay(&mut layer, 0, &ps).unwrap();
    primary.present_overlay(0, &layer, 0, [0, 0, WIDTH, HEIGHT], [90, 45], [WIDTH, HEIGHT], 255).unwrap();
    report_codeset();
    write_all(1, b"Fontations overlay presented\n").unwrap();
    // Keep the scanout lease until the demo is dismissed.
    let _ = dcpu32_user::read(0, &mut [0]);
    0
}
