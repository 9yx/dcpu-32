use core::ffi::{c_int, c_void};

use crate::protocol::{ENTROPY_MAX, GETENTROPY_BUFFER};

/// # Safety
/// For a nonzero length up to the limit, the buffer must be writable.
#[no_mangle]
pub unsafe extern "C" fn getentropy(buffer: *mut c_void, length: usize) -> c_int {
    if length > ENTROPY_MAX {
        return super::failure(crate::EINVAL as c_int) as c_int;
    }
    if length == 0 {
        return 0;
    }
    if buffer.is_null() {
        return super::failure(super::EFAULT) as c_int;
    }
    match entropy_chunk(buffer.cast(), length) {
        Ok(()) => 0,
        Err(error) => super::failure(error as c_int) as c_int,
    }
}

// The broker copies through a checked grant. No file descriptor is allocated.
fn entropy_chunk(buffer: *mut u8, length: usize) -> Result<(), u32> {
    match unsafe { crate::transport::call_buffer(GETENTROPY_BUFFER, 0, buffer, length) } {
        Ok(count) if count == length => Ok(()),
        Ok(_) => Err(crate::ENOSYS),
        Err(error) => Err(error),
    }
}

/// Read from the board's initialized cryptographic entropy source.
#[no_mangle]
pub extern "C" fn getrandom(buffer: *mut c_void, length: usize, flags: u32) -> isize {
    const NONBLOCK: u32 = 1;
    const RANDOM: u32 = 2;
    const INSECURE: u32 = 4;
    if flags & !(NONBLOCK | RANDOM | INSECURE) != 0 || flags & (RANDOM | INSECURE) == RANDOM | INSECURE {
        return super::failure(crate::EINVAL as c_int);
    }
    let limit = length.min(isize::MAX as usize);
    let mut done = 0;
    while done < limit {
        let n = ENTROPY_MAX.min(limit - done);
        let address = buffer.cast::<u8>().wrapping_add(done);
        if let Err(error) = entropy_chunk(address, n) {
            if done != 0 { break; }
            return super::failure(error as c_int);
        }
        done += n;
    }
    done as isize
}
