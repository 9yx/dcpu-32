//! Archive for freestanding C applications providing their own _start.
#![cfg_attr(target_arch = "dcpu32", no_std)]

#[cfg(target_arch = "dcpu32")]
pub use dcpu32_user::ffi::*;

#[cfg(target_arch = "dcpu32")]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    dcpu32_user::exit(127)
}
