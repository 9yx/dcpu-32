//! POSIX records that grow a caller-owned C buffer as needed.
use core::{ffi::{c_char, c_int}, mem::MaybeUninit, slice};

use crate::{EBADF, EINVAL, EOVERFLOW};

use super::{report, with_cancellable_file, Orientation, IO_CANCELED, READ};
use crate::ffi::allocation::grow_buffer;

#[no_mangle]
pub unsafe extern "C" fn getdelim(
    line: *mut *mut c_char, capacity: *mut usize, delimiter: c_int, stream: *mut super::File,
) -> isize {
    let result = with_cancellable_file(stream, Orientation::Byte, |file, index| {
        let result = (|| {
            if line.is_null() || capacity.is_null() {
                return Err(EINVAL);
            }
            let delimiter = u8::try_from(delimiter).map_err(|_| EINVAL)?;
            if file.access & READ == 0 {
                return Err(EBADF);
            }
            if file.state.eof {
                return Ok(-1);
            }
            let mut address: *mut u8 = unsafe { line.read() }.cast();
            let mut available = if address.is_null() { 0 } else { unsafe { capacity.read() } };
            if available > isize::MAX as usize {
                return Err(EOVERFLOW);
            }
            let mut length = 0;
            loop {
                if available.saturating_sub(length) <= 1 {
                    let required = length.checked_add(2).filter(|&n| n <= isize::MAX as usize).ok_or(EOVERFLOW)?;
                    (address, available) = unsafe { grow_buffer(address, required)? };
                    unsafe {
                        line.write(address.cast());
                        capacity.write(available);
                    }
                }
                let output: &mut [MaybeUninit<u8>] = unsafe {
                    slice::from_raw_parts_mut(address.add(length).cast(), available - length - 1)
                };
                let received = file.with_io(index, true, |state, io, buffer, _| {
                    state.read_until(io, buffer, output, Some(delimiter))
                });
                let count = match received {
                    Ok(count) => count,
                    Err((count, error)) => {
                        unsafe { address.add(length + count).write(0) };
                        return Err(error);
                    }
                };
                length += count;
                unsafe { address.add(length).write(0) };
                if file.state.eof || count == 0
                    || unsafe { address.add(length - 1).read() } == delimiter
                {
                    return Ok(if length == 0 { -1 } else { length as isize });
                }
            }
        })();
        file.state.error |= matches!(result, Err(error) if error != IO_CANCELED);
        result
    });
    report(result, -1)
}

#[no_mangle]
pub unsafe extern "C" fn getline(line: *mut *mut c_char, capacity: *mut usize, stream: *mut super::File) -> isize {
    unsafe { getdelim(line, capacity, c_int::from(b'\n'), stream) }
}
