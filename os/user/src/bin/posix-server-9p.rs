#![no_std]
#![no_main]

use dcpu32_os_abi::{EXEC_IMAGE_MAX, IO_BUFFER_MAX};
use dcpu32_user::{archive::NoDisk, exchange_archive, ninep::{ArchiveMount, ReadFrameBuffer}, server::Server};

#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; EXEC_IMAGE_MAX] = [0; EXEC_IMAGE_MAX];
static mut FRAME: ReadFrameBuffer<IO_BUFFER_MAX> = ReadFrameBuffer::ZERO;
static mut ARCHIVE: ArchiveMount<'static> = ArchiveMount::new(
    unsafe { &mut (*core::ptr::addr_of_mut!(FRAME)).bytes },
    exchange_archive,
).with_tmpfs();
static mut SERVER: Server<'static> = posix::service(
    NoDisk,
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
    &mut [],
)
.with_archive(unsafe { &mut *core::ptr::addr_of_mut!(ARCHIVE) });

dcpu32_user::entry!(run);

fn run() -> i32 {
    posix::run(unsafe { &mut *core::ptr::addr_of_mut!(SERVER) }, true)
}
