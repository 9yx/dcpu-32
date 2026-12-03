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
    match unsafe { crate::transport::call_buffer(GETENTROPY_BUFFER, 0, buffer.cast(), length) } {
        Ok(count) if count == length => 0,
        Ok(_) => super::failure(crate::ENOSYS as c_int) as c_int,
        Err(error) => super::failure(error as c_int) as c_int,
    }
}
