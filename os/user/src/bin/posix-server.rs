#![no_std]
#![no_main]

use dcpu32_os_abi::EXEC_IMAGE_MAX;
use dcpu32_user::{server::Server, TMPFS_BYTES};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; EXEC_IMAGE_MAX] = [0; EXEC_IMAGE_MAX];
static mut TMPFS: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
static mut SERVER: Server<'static, disk::PioDisk> = posix::service(
    disk::PioDisk,
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
    unsafe { &mut *core::ptr::addr_of_mut!(TMPFS) },
);

dcpu32_user::entry!(run);

fn run() -> i32 {
    posix::run(unsafe { &mut *core::ptr::addr_of_mut!(SERVER) }, false)
}
