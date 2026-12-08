//! Variadic C entry points. The renderer works with typed arguments and a byte sink.
use core::{ffi::{c_char, c_int, c_void, VaList}, ptr, slice};

use crate::{
    format::Output,
    printf::{self, Argument, Kind},
    EBADF, EILSEQ, EINVAL, F_GETFL, O_ACCMODE, O_RDWR, O_WRONLY,
};

use super::{c_string, checkpoint_io, pthread_testcancel, report, with_cancellable_file, write_bytes,
    Buffering, File, Orientation, IO_CANCELED, EOF, WRITE};
use crate::ffi::{allocation::grow_buffer, multibyte::Wchar, wide_strings::wcslen};
use super::wide::write_wide;
use super::super::locale::{numeric_locale, charmap};

unsafe fn argument(args: &mut VaList<'_>, kind: Kind) -> Argument {
    use Argument::{Address, Integer};
    unsafe {
        match kind {
            Kind::Int => Integer(args.next_arg::<i32>() as u64),
            Kind::UInt => Integer(u64::from(args.next_arg::<u32>())),
            Kind::LongLong => Integer(args.next_arg::<i64>() as u64),
            Kind::ULongLong => Integer(args.next_arg::<u64>()),
            Kind::Double => Integer(args.next_arg::<f64>().to_bits()),
            Kind::String => Address(args.next_arg::<*mut c_char>().cast()),
            Kind::WideString | Kind::Count32 => Address(args.next_arg::<*mut i32>().cast()),
            Kind::Pointer => Address(args.next_arg::<*mut c_void>()),
            Kind::Count8 => Address(args.next_arg::<*mut i8>().cast()),
            Kind::Count16 => Address(args.next_arg::<*mut i16>().cast()),
            Kind::Count64 => Address(args.next_arg::<*mut i64>().cast()),
        }
    }
}

unsafe fn render(
    format: *const c_char, args: &mut VaList<'_>, out: &mut impl Output<Error = u32>,
) -> Result<c_int, u32> {
    let format = unsafe { c_string(format) }?;
    unsafe { printf::format(format, charmap(), numeric_locale(), |kind| argument(args, kind), out) }
}

pub(in crate::ffi) unsafe fn render_syslog(
    format: *const c_char, args: &mut VaList<'_>, error: &[u8], out: &mut impl Output<Error = u32>,
) -> Result<(), u32> {
    let format = unsafe { c_string(format) }?;
    unsafe { printf::format_syslog(format, charmap(), numeric_locale(), |kind| argument(args, kind), error, out) }.map(|_| ())
}

unsafe fn to_file(
    file: &mut File, index: usize, format: *const c_char, args: &mut VaList<'_>,
) -> Result<c_int, u32> {
    if file.access & WRITE == 0 {
        file.state.error = true;
        return Err(EBADF);
    }
    let mut out = |bytes: &[u8]| write_bytes(file, index, bytes, true).map(|_| ()).map_err(|(_, error)| error);
    unsafe { render(format, args, &mut out) }.inspect_err(|&error| {
        if error == EILSEQ {
            file.state.error = true;
        }
    })
}

unsafe fn stream(
    file: *mut File, format: *const c_char, args: &mut VaList<'_>,
) -> c_int {
    let result = with_cancellable_file(file, Orientation::Byte, |file, index| unsafe {
        to_file(file, index, format, args)
    });
    report(result, EOF)
}

unsafe fn descriptor(fd: c_int, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    pthread_testcancel();
    let result = (|| {
        let flags = crate::fcntl(fd, F_GETFL, 0)? as u32;
        if !matches!(flags & O_ACCMODE, O_WRONLY | O_RDWR) {
            return Err(EBADF);
        }
        let mut file = File::new(fd, WRITE, Buffering::Full);
        let result = unsafe { to_file(&mut file, usize::MAX, format, args) };
        if result == Err(IO_CANCELED) { return result; }
        let flush = file.with_io(usize::MAX, true, |state, io, buffer, _| state.flush_output(io, buffer));
        if flush == Err(IO_CANCELED) { return Err(IO_CANCELED); }
        result.and_then(|count| flush.map(|()| count))
    })();
    report(checkpoint_io(result), EOF)
}

struct Array {
    address: *mut u8,
    capacity: usize,
    stored: usize,
}

impl Output for Array {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        let count = bytes.len().min(self.capacity - self.stored);
        if count != 0 {
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), self.address.add(self.stored), count) };
            self.stored += count;
        }
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        let count = count.min(self.capacity - self.stored);
        if count != 0 {
            unsafe { self.address.add(self.stored).write_bytes(byte, count) };
            self.stored += count;
        }
        Ok(())
    }
}

unsafe fn array(
    address: *mut c_char, size: usize, format: *const c_char, args: &mut VaList<'_>,
) -> c_int {
    if address.is_null() && size != 0 {
        return report(Err(EINVAL), EOF);
    }
    let mut out = Array { address: address.cast(), capacity: size.saturating_sub(1), stored: 0 };
    let result = unsafe { render(format, args, &mut out) };
    if size != 0 {
        unsafe { out.address.add(out.stored).write(0) };
    }
    report(result, EOF)
}

#[no_mangle]
pub unsafe extern "C" fn printf(format: *const c_char, mut args: ...) -> c_int {
    unsafe { stream(super::stdout, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vprintf(format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { stream(super::stdout, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn fprintf(file: *mut File, format: *const c_char, mut args: ...) -> c_int {
    unsafe { stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vfprintf(file: *mut File, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn dprintf(fd: c_int, format: *const c_char, mut args: ...) -> c_int {
    unsafe { descriptor(fd, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vdprintf(fd: c_int, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { descriptor(fd, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn snprintf(output: *mut c_char, size: usize, format: *const c_char, mut args: ...) -> c_int {
    unsafe { array(output, size, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vsnprintf(
    output: *mut c_char, size: usize, format: *const c_char, mut args: VaList<'_>,
) -> c_int {
    unsafe { array(output, size, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn sprintf(output: *mut c_char, format: *const c_char, mut args: ...) -> c_int {
    unsafe { array(output, usize::MAX, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vsprintf(output: *mut c_char, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { array(output, usize::MAX, format, &mut args) }
}

struct Allocated {
    address: *mut u8,
    capacity: usize,
    stored: usize,
}

impl Allocated {
    fn reserve(&mut self, bytes: usize) -> Result<(), u32> {
        let needed = self.stored.checked_add(bytes).and_then(|n| n.checked_add(1)).ok_or(crate::EOVERFLOW)?;
        if self.capacity < needed {
            (self.address, self.capacity) = unsafe { grow_buffer(self.address, needed)? };
        }
        Ok(())
    }
}

impl Drop for Allocated {
    fn drop(&mut self) {
        unsafe { crate::allocator::release(self.address) };
    }
}

impl Output for Allocated {
    type Error = u32;

    fn bytes(&mut self, bytes: &[u8]) -> Result<(), u32> {
        if !bytes.is_empty() {
            self.reserve(bytes.len())?;
            unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), self.address.add(self.stored), bytes.len()) };
            self.stored += bytes.len();
        }
        Ok(())
    }

    fn repeat(&mut self, byte: u8, count: usize) -> Result<(), u32> {
        if count != 0 {
            self.reserve(count)?;
            unsafe { self.address.add(self.stored).write_bytes(byte, count) };
            self.stored += count;
        }
        Ok(())
    }
}

unsafe fn allocated(output: *mut *mut c_char, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        if output.is_null() {
            return Err(EINVAL);
        }
        unsafe { output.write(ptr::null_mut()) };
        let mut out = Allocated { address: ptr::null_mut(), capacity: 0, stored: 0 };
        let length = unsafe { render(format, args, &mut out) }?;
        out.reserve(0)?;
        unsafe { out.address.add(out.stored).write(0) };
        unsafe { output.write(core::mem::replace(&mut out.address, ptr::null_mut()).cast()) };
        Ok(length)
    })(), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn asprintf(output: *mut *mut c_char, format: *const c_char, mut args: ...) -> c_int {
    unsafe { allocated(output, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vasprintf(output: *mut *mut c_char, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { allocated(output, format, &mut args) }
}


unsafe fn render_wide(
    format: *const Wchar, args: &mut VaList<'_>, out: impl FnMut(&[Wchar]) -> Result<(), u32>,
) -> Result<c_int, u32> {
    if format.is_null() {
        return Err(EINVAL);
    }
    let format = unsafe { slice::from_raw_parts(format, wcslen(format)) };
    unsafe { printf::format_wide(format, charmap(), numeric_locale(), |kind| argument(args, kind), out) }
}

unsafe fn wide_stream(file: *mut File, format: *const Wchar, args: &mut VaList<'_>) -> c_int {
    let result = with_cancellable_file(file, Orientation::Wide, |file, index| {
        if file.access & WRITE == 0 {
            file.state.error = true;
            return Err(EBADF);
        }
        unsafe { render_wide(format, args, |data| write_wide(file, index, data, true)) }
            .inspect_err(|&error| file.state.error |= error != IO_CANCELED)
    });
    report(result, EOF)
}

unsafe fn wide_array(
    output: *mut Wchar, size: usize, format: *const Wchar, args: &mut VaList<'_>,
) -> c_int {
    if size == 0 {
        return report(Err(crate::EOVERFLOW), EOF);
    }
    if output.is_null() {
        return report(Err(EINVAL), EOF);
    }
    let mut used = 0;
    let result = unsafe { render_wide(format, args, |data| {
        if data.contains(&(crate::ffi::WEOF as Wchar)) {
            return Err(crate::EILSEQ);
        }
        if data.len() > size - 1 - used {
            return Err(crate::EOVERFLOW);
        }
        if !data.is_empty() {
            ptr::copy_nonoverlapping(data.as_ptr(), output.add(used), data.len());
            used += data.len();
        }
        Ok(())
    }) };
    unsafe { output.add(used).write(0) };
    report(result, EOF)
}

#[no_mangle]
pub unsafe extern "C" fn wprintf(format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_stream(super::stdout, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vwprintf(format: *const Wchar, mut args: VaList<'_>) -> c_int {
    unsafe { wide_stream(super::stdout, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn fwprintf(file: *mut File, format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vfwprintf(file: *mut File, format: *const Wchar, mut args: VaList<'_>) -> c_int {
    unsafe { wide_stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn swprintf(output: *mut Wchar, size: usize, format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_array(output, size, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vswprintf(
    output: *mut Wchar, size: usize, format: *const Wchar, mut args: VaList<'_>,
) -> c_int {
    unsafe { wide_array(output, size, format, &mut args) }
}
