#![no_std]
#![no_main]

use dcpu32_os_abi::{EXEC_IMAGE_MAX, IO_BUFFER_MAX};
use dcpu32_user::{
    archive::NoDisk, exchange_archive, ninep::ArchiveMount, server::Server, TMPFS_BYTES,
};

#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; EXEC_IMAGE_MAX] = [0; EXEC_IMAGE_MAX];
static mut TMPFS: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
static mut FRAME: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
static mut ARCHIVE: ArchiveMount<'static> = ArchiveMount::new(
    unsafe { &mut *core::ptr::addr_of_mut!(FRAME) },
    exchange_archive,
);
static mut SERVER: Server<'static> = posix::service(
    NoDisk,
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
    unsafe { &mut *core::ptr::addr_of_mut!(TMPFS) },
)
.with_archive(unsafe { &mut *core::ptr::addr_of_mut!(ARCHIVE) });

dcpu32_user::entry!(run);

fn run() -> i32 {
    posix::run(unsafe { &mut *core::ptr::addr_of_mut!(SERVER) })
}
