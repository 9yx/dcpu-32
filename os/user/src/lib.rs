#![no_std]

//! User-side interfaces for the DCPU-32 microkernel.

mod descriptors;
mod protocol;
pub mod server;
mod terminal;
pub mod termios;
pub use protocol::Message;
pub const EBADF: u32 = 9;
pub const EMFILE: u32 = 24;
const EIO: u32 = 5;
const EINVAL: u32 = 22;

#[cfg(any(target_arch = "dcpu32", test))]
mod client;
#[cfg(target_arch = "dcpu32")]
mod transport;
#[cfg(target_arch = "dcpu32")]
pub mod ffi;
#[cfg(target_arch = "dcpu32")]
pub use client::{close, dup, dup2, getpid, read, tcgetattr, tcsetattr, write};
#[cfg(target_arch = "dcpu32")]
pub use transport::{exit, receive, reply, wait_for_uart};

#[macro_export]
macro_rules! entry {
    ($run:path) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn _start() -> ! {
            $crate::exit($run())
        }

        #[panic_handler]
        fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
            $crate::exit(127)
        }
    };
}
