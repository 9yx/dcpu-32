#![no_std]
#![no_main]

use dcpu32_os_abi::EXEC_IMAGE_MAX;
use dcpu32_user::{server::Server, SharedTmpRam};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; EXEC_IMAGE_MAX] = [0; EXEC_IMAGE_MAX];
static mut SERVER: Server<'static, disk::Disk> = posix::service(
    disk::Disk::new(),
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
);

dcpu32_user::entry!(run);

fn run() -> i32 {
    let server = unsafe { &mut *core::ptr::addr_of_mut!(SERVER) };
    if let Err(error) = SharedTmpRam::allocate().and_then(|ram| server.install_shared_tmpfs(ram)) {
        return error as i32;
    }
    posix::run(server, false)
}
