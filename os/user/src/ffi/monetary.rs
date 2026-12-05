use core::ffi::{c_char, CStr, VaList};

use crate::{format::Output, monetary::MonetaryLocale, E2BIG, EINVAL};
use super::locale::{monetary_locale, monetary_locale_for};

struct Buffer {
    output: *mut u8,
    capacity: usize,
    length: usize,
}

impl Buffer {
    fn reserve(&mut self, count: usize) -> Result<*mut u8, u32> {
        if count > self.capacity - self.length {
            return Err(E2BIG);
        }
        let position = unsafe { self.output.add(self.length) };
        self.length += count;
        Ok(position)
    }
}

impl Output for Buffer {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        let position = self.reserve(bytes.len())?;
        unsafe { position.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        let position = self.reserve(count)?;
        unsafe { position.write_bytes(byte, count) };
        Ok(())
    }
}

unsafe fn render(
    output: *mut c_char,
    size: usize,
    format: *const c_char,
    args: &mut VaList<'_>,
    locale: &MonetaryLocale,
) -> isize {
    if size == 0 || size > isize::MAX as usize {
        return super::failure(E2BIG as i32);
    }
    if output.is_null() || format.is_null() {
        return super::failure(EINVAL as i32);
    }
    let mut buffer = Buffer {
        output: output.cast(),
        capacity: size - 1,
        length: 0,
    };
    let specification = unsafe { CStr::from_ptr(format) }.to_bytes();
    if let Err(error) = crate::monetary::format(
        specification,
        locale,
        || unsafe { args.next_arg::<f64>() },
        &mut buffer,
    ) {
        return super::failure(error as i32);
    }
    unsafe { buffer.output.add(buffer.length).write(0) };
    buffer.length as isize
}

/// # Safety
/// The format, buffer and arguments must satisfy the strfmon contract.
#[no_mangle]
pub unsafe extern "C" fn strfmon(
    output: *mut c_char,
    size: usize,
    format: *const c_char,
    mut args: ...
) -> isize {
    unsafe { render(output, size, format, &mut args, monetary_locale()) }
}

/// # Safety
/// The locale must be a live locale handle. The format, buffer and
/// arguments must satisfy the strfmon contract.
#[no_mangle]
pub unsafe extern "C" fn strfmon_l(
    output: *mut c_char,
    size: usize,
    locale: *mut super::Locale,
    format: *const c_char,
    mut args: ...
) -> isize {
    if locale.is_null() || locale == super::LC_GLOBAL_LOCALE {
        return super::failure(EINVAL as i32);
    }
    unsafe { render(output, size, format, &mut args, monetary_locale_for(locale)) }
}
