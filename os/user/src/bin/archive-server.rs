#![no_std]
#![no_main]

use dcpu32_user::{ninep::BootExports, time::{clock_gettime, CLOCK_REALTIME}, SharedTmpRam};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

fn run() -> i32 {
    let exports = BootExports::new(disk::PioDisk, &mut []).with_clock(|| clock_gettime(CLOCK_REALTIME));
    let exports = match SharedTmpRam::allocate().and_then(|ram| exports.with_shared_tmpfs(ram)) {
        Ok(exports) => exports,
        Err(error) => return error as i32,
    };
    ninep::serve_mounts(exports, BootExports::<disk::PioDisk>::FID_CAPACITY)
}
