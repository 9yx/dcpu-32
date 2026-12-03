//! Device-control entry point for the guest C ABI.

use core::ffi::{c_int, c_void};
use core::mem::size_of;

use crate::termios::{Termios, WinSize, TCSANOW};
use crate::{EINVAL, ENOTTY};

const TCGETATTR: c_int = 1;
const TCSETATTR: c_int = 2;
const TCGETWINSIZE: c_int = 3;
const TCSETWINSIZE: c_int = 4;

/// # Safety
/// When the buffer is present and large enough for a supported command, it
/// must be writable for a get command or initialized for a set command.
#[no_mangle]
pub unsafe extern "C" fn posix_devctl(
    fd: c_int,
    command: c_int,
    data: *mut c_void,
    bytes: usize,
    _device_info: *mut c_int,
) -> c_int {
    let attributes = !data.is_null() && bytes >= size_of::<Termios>();
    let window = !data.is_null() && bytes >= size_of::<WinSize>();
    let result = match command {
        TCGETATTR if attributes => crate::tcgetattr(fd)
            .map(|value| unsafe { data.cast::<Termios>().write_unaligned(value) }),
        TCSETATTR if attributes => {
            let value = unsafe { data.cast::<Termios>().read_unaligned() };
            crate::tcsetattr(fd, TCSANOW, &value)
        }
        TCGETWINSIZE if window => crate::tcgetwinsize(fd)
            .map(|value| unsafe { data.cast::<WinSize>().write_unaligned(value) }),
        TCSETWINSIZE if window => {
            let value = unsafe { data.cast::<WinSize>().read_unaligned() };
            crate::tcsetwinsize(fd, &value)
        }
        // Preserve the descriptor and device errors for malformed requests.
        _ => match crate::isatty(fd) {
            Ok(true) => Err(EINVAL),
            Ok(false) => Err(ENOTTY),
            Err(error) => Err(error),
        },
    };
    result.err().map_or(0, |error| error as c_int)
}
