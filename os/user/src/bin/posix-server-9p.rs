#![no_std]
#![no_main]

use dcpu32_os_abi::{EXEC_IMAGE_MAX, IO_BUFFER_MAX};
use dcpu32_user::{
    archive::NoDisk, exchange_archive, exchange_graphics, ninep::ArchiveMount, server::Server,
    ENODEV,
};

#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; EXEC_IMAGE_MAX] = [0; EXEC_IMAGE_MAX];
static mut FRAME: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut ARCHIVE: ArchiveMount<'static> = ArchiveMount::new(
    unsafe { &mut *core::ptr::addr_of_mut!(FRAME) },
    exchange_archive,
).with_tmpfs();
static mut GRAPHICS_FRAME: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut GRAPHICS: ArchiveMount<'static> = ArchiveMount::graphics(
    unsafe { &mut *core::ptr::addr_of_mut!(GRAPHICS_FRAME) },
    exchange_graphics,
);
static mut SERVER: Server<'static> = posix::service(
    NoDisk,
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
    &mut [],
)
.with_archive(unsafe { &mut *core::ptr::addr_of_mut!(ARCHIVE) });

dcpu32_user::entry!(run);

fn run() -> i32 {
    let server = unsafe { &mut *core::ptr::addr_of_mut!(SERVER) };
    let graphics = unsafe { &mut *core::ptr::addr_of_mut!(GRAPHICS) };
    if graphics.connect() != Err(ENODEV) {
        server.mount_graphics(graphics);
    }
    posix::run(server)
}
