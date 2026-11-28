#![no_std]
#![no_main]

use dcpu32_user::{ninep::BootExports, time::{clock_gettime, CLOCK_REALTIME}, TMPFS_BYTES};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut TMPFS: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];

fn run() -> i32 {
    let ram = unsafe { &mut *core::ptr::addr_of_mut!(TMPFS) };
    let exports = BootExports::new(disk::PioDisk, ram).with_clock(|| clock_gettime(CLOCK_REALTIME));
    ninep::serve_mounts(exports, BootExports::<disk::PioDisk>::FID_CAPACITY)
}
