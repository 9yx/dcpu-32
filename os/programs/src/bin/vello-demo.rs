#![no_std]
#![no_main]

use dcpu32_programs::{
    hgc,
    io::write_all,
    startup::Startup,
    vello::{
        color::palette::css,
        kurbo::{BezPath, Rect},
        pack_hgc, Pixmap, RenderContext, Resources,
    },
};
use dcpu32_user::ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH};

dcpu32_programs::entry!(run, report_panic);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

static mut FRAME: [u8; HGC_FRAME_BYTES] = [0; HGC_FRAME_BYTES];

fn report_panic(info: &core::panic::PanicInfo<'_>) {
    use core::fmt::{self, Write};
    struct Stderr;
    impl Write for Stderr {
        fn write_str(&mut self, text: &str) -> fmt::Result {
            write_all(2, text.as_bytes()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Stderr, "vello-demo: {info}");
}

fn run(_: &Startup<'_>) -> i32 {
    let (width, height) = (HGC_WIDTH as u16, HGC_HEIGHT as u16);
    let mut scene = RenderContext::new(width, height);
    let mut lens = BezPath::new();
    lens.move_to((100.0, 174.0));
    lens.curve_to((185.0, 60.0), (315.0, 60.0), (400.0, 174.0));
    lens.curve_to((315.0, 288.0), (185.0, 288.0), (100.0, 174.0));
    lens.close_path();
    scene.set_paint(css::WHITE);
    scene.fill_path(&lens);
    scene.set_paint(css::BLACK);
    scene.fill_rect(&Rect::new(220.0, 146.0, 280.0, 202.0));
    scene.flush();

    let mut pixmap = Pixmap::new(width, height);
    scene.render(&mut pixmap, &mut Resources::new());
    let frame = unsafe { &mut *core::ptr::addr_of_mut!(FRAME) };
    assert!(pack_hgc(&pixmap, frame));
    hgc::present_frame(&mut hgc::scanout().unwrap(), frame).unwrap();
    write_all(1, b"Vello frame presented\n").unwrap();
    0
}
