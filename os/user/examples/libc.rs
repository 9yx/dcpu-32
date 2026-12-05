//! Archive for POSIX guest C applications and freestanding callers.
#![cfg_attr(target_arch = "dcpu32", no_std)]

#[cfg(target_arch = "dcpu32")]
pub use dcpu32_user::ffi::*;

#[cfg(target_arch = "dcpu32")]
#[path = "libc/collation.rs"]
mod collation;

#[cfg(target_arch = "dcpu32")]
#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

#[cfg(target_arch = "dcpu32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    dcpu32_user::exit(127)
}
