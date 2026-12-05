#![no_std]
#![no_main]

use dcpu32_user::{archive::NoDisk, exchange_archive, ninep::{ArchiveFrame, ArchiveMount}, server::Server};

#[path = "platform/posix.rs"]
mod posix;

static mut SCRATCH: [u8; posix::IMAGE_SCRATCH_BYTES] = [0; posix::IMAGE_SCRATCH_BYTES];
static mut FRAME: ArchiveFrame = ArchiveFrame::ZERO;
static mut ARCHIVE: ArchiveMount<'static> = ArchiveMount::new(
    unsafe { &mut (*core::ptr::addr_of_mut!(FRAME)).0.bytes },
    exchange_archive,
).with_tmpfs();
static mut SERVER: Server<'static> = posix::service(
    NoDisk,
    unsafe { &mut *core::ptr::addr_of_mut!(SCRATCH) },
)
.with_archive(unsafe { &mut *core::ptr::addr_of_mut!(ARCHIVE) });

dcpu32_user::entry!(run);

fn run() -> i32 {
    posix::run(unsafe { &mut *core::ptr::addr_of_mut!(SERVER) }, true)
}
