#![no_std]
#![no_main]

use dcpu32_user::{ninep::TmpExport, time::{clock_gettime, CLOCK_REALTIME}, TMPFS_BYTES};

#[path = "platform/ninep.rs"]
mod ninep;

dcpu32_user::entry!(run);

static mut STORAGE: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];

fn run() -> i32 {
    // The boot image grants the POSIX endpoint exclusive access to this
    // service. It binds this export to the initial authenticated account.
    let storage = unsafe { &mut *core::ptr::addr_of_mut!(STORAGE) };
    ninep::serve(TmpExport::new(storage, 1000, 100, &[200]).with_clock(|| clock_gettime(CLOCK_REALTIME)))
}
