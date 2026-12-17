#![no_std]
#![no_main]

use core::fmt::{self, Write};
use dcpu32_user::{
    EINVAL, ninep::{HGC_FRAME_BYTES, HGC_HEIGHT, HGC_WIDTH},
    sysmem::{Collection, Constraints, HGC_SCANOUT, MONO1, NV12, XRGB8888}, write,
};

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    struct Stderr;

    impl Write for Stderr {
        fn write_str(&mut self, message: &str) -> fmt::Result {
            write(2, message.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }

    let _ = writeln!(Stderr, "sysmem probe: {info}");
    dcpu32_user::exit(127)
}

fn run() -> i32 {
    let nv12 = Collection::create(Constraints::exact(NV12, 640, 480, 2), 0).unwrap();
    assert_eq!(nv12.layout().stride, 640);
    assert_eq!(nv12.layout().frame_bytes, 640 * 480 * 3 / 2);
    drop(nv12);
    assert!(matches!(Collection::create(Constraints::exact(NV12, 640, 480, 2), HGC_SCANOUT), Err(EINVAL)));

    let mut buffers = Collection::create(
        Constraints::exact(MONO1, HGC_WIDTH as u32, HGC_HEIGHT as u32, 2), HGC_SCANOUT,
    ).unwrap();
    assert_eq!(buffers.layout().count, 2);
    assert_eq!(buffers.layout().frame_bytes, HGC_FRAME_BYTES as u32);
    let mut frame = [0; HGC_FRAME_BYTES];
    frame[0] = 0x80;
    frame[HGC_FRAME_BYTES - 1] = 1;
    buffers.write(1, &frame).unwrap();
    buffers.present(1).unwrap();
    write(1, b"sysmem visible\n").unwrap();
    drop(buffers);

    let dimensions = (HGC_WIDTH as u32, HGC_HEIGHT as u32);
    let mut nv12 = Collection::create(
        Constraints::exact(NV12, dimensions.0, dimensions.1, 1), HGC_SCANOUT,
    ).unwrap();
    nv12.write_range(0, 1, &[200]).unwrap();
    nv12.present(0).unwrap();
    write(1, b"sysmem nv12\n").unwrap();
    drop(nv12);

    let mut rgb = Collection::create(
        Constraints::exact(XRGB8888, dimensions.0, dimensions.1, 1), HGC_SCANOUT,
    ).unwrap();
    rgb.write_range(0, 8, &[0, 255, 0, 0]).unwrap();
    rgb.present(0).unwrap();
    write(1, b"sysmem rgb\n").unwrap();
    0
}
