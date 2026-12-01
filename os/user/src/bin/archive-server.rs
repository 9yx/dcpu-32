#![no_std]
#![no_main]

use dcpu32_user::{
    ninep::BootExports,
    process::{self, ProcessStatus, MAX_TASKS},
    time::{clock_gettime, CLOCK_REALTIME},
    SharedTmpRam,
};

#[path = "platform/disk.rs"]
mod disk;
#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut PROCESS_ROWS: [ProcessStatus; MAX_TASKS] = [ProcessStatus::EMPTY; MAX_TASKS];

fn run() -> i32 {
    // This single-threaded service lends the rows to its sole session for life.
    let rows = unsafe { &mut *core::ptr::addr_of_mut!(PROCESS_ROWS) };
    let exports = BootExports::new(disk::PioDisk, &mut [])
        .with_clock(|| clock_gettime(CLOCK_REALTIME))
        .with_process_snapshot(process::snapshot, rows, false);
    let exports = match SharedTmpRam::allocate().and_then(|ram| exports.with_shared_tmpfs(ram)) {
        Ok(exports) => exports,
        Err(error) => return error as i32,
    };
    ninep::serve_mounts(exports, BootExports::<disk::PioDisk>::FID_CAPACITY)
}
