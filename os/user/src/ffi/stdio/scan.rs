//! C variadic adapters and input sources for the byte and wide scanf families.

use core::{ffi::{c_char, c_int, c_void, VaList}, mem::size_of, ptr, slice};

use crate::{
    encoding::multibyte::{decode, encode},
    ffi::{allocation::grow_buffer, float_parse::{byte_decimal, normalized_decimal}, free, malloc, multibyte::Wchar, wide_strings::wcslen},
    float_parse::Format,
    scanf::{self, Input, Locale, Scratch, Target, Value},
    EILSEQ, EINVAL, ENOMEM, EOVERFLOW,
};

use super::{c_string, get_byte, report, stdin, wide::{get_character, push_character},
    with_reading_file, File, Orientation, CANCEL_PENDING, EOF};
use super::super::{ctype::byte_whitespace, locale::{charmap, numeric_locale}, wctype::wide_whitespace};

struct TokenBuffer<T> {
    local: [T; 128],
    heap: *mut T,
    capacity: usize,
    length: usize,
}

impl<T: Copy + Default> TokenBuffer<T> {
    fn new() -> Self {
        Self { local: [T::default(); 128], heap: ptr::null_mut(), capacity: 0, length: 0 }
    }
}

impl<T: Copy + Default> Scratch<T> for TokenBuffer<T> {
    fn clear(&mut self) {
        self.length = 0;
    }

    fn push(&mut self, byte: T) -> Result<(), u32> {
        if self.heap.is_null() && self.length < self.local.len() {
            self.local[self.length] = byte;
        } else {
            if self.length >= self.capacity {
                let unit = size_of::<T>();
                let needed = self.length.checked_add(1)
                    .and_then(|length| length.checked_mul(unit)).ok_or(EOVERFLOW)?;
                let was_local = self.heap.is_null();
                let (address, capacity) = unsafe { grow_buffer(self.heap.cast(), needed)? };
                self.heap = address.cast();
                self.capacity = capacity / unit;
                if was_local {
                    unsafe { self.heap.copy_from_nonoverlapping(self.local.as_ptr(), self.length) };
                }
            }
            unsafe { self.heap.add(self.length).write(byte) };
        }
        self.length += 1;
        Ok(())
    }

    fn data(&self) -> &[T] {
        if self.heap.is_null() {
            &self.local[..self.length]
        } else {
            unsafe { slice::from_raw_parts(self.heap, self.length) }
        }
    }
}

impl<T> Drop for TokenBuffer<T> {
    fn drop(&mut self) {
        unsafe { free(self.heap.cast()) };
    }
}

unsafe fn destination(args: &mut VaList<'_>, target: Target) -> *mut c_void {
    use Target::*;
    unsafe {
        match target {
            Signed8 => args.next_arg::<*mut i8>().cast(),
            Signed16 => args.next_arg::<*mut i16>().cast(),
            Signed32 => args.next_arg::<*mut i32>().cast(),
            Signed64 => args.next_arg::<*mut i64>().cast(),
            Unsigned8 => args.next_arg::<*mut u8>().cast(),
            Unsigned16 => args.next_arg::<*mut u16>().cast(),
            Unsigned32 => args.next_arg::<*mut u32>().cast(),
            Unsigned64 => args.next_arg::<*mut u64>().cast(),
            Float => args.next_arg::<*mut f32>().cast(),
            Double => args.next_arg::<*mut f64>().cast(),
            Pointer => args.next_arg::<*mut *mut c_void>().cast(),
            Bytes => args.next_arg::<*mut c_char>().cast(),
            Wide => args.next_arg::<*mut Wchar>().cast(),
            AllocBytes => args.next_arg::<*mut *mut c_char>().cast(),
            AllocWide => args.next_arg::<*mut *mut Wchar>().cast(),
        }
    }
}

unsafe fn store<T: Copy + Into<i32>>(
    target: Target, output: *mut c_void, value: Value<'_, T>, locale: Locale,
) -> Result<(), u32> {
    use Target::*;
    if output.is_null() {
        return Err(EINVAL);
    }
    unsafe {
        match value {
            Value::Bits(bits) => match target {
                Signed8 => output.cast::<i8>().write(bits as i8),
                Signed16 => output.cast::<i16>().write(bits as i16),
                Signed32 => output.cast::<i32>().write(bits as i32),
                Signed64 => output.cast::<i64>().write(bits as i64),
                Unsigned8 => output.cast::<u8>().write(bits as u8),
                Unsigned16 => output.cast::<u16>().write(bits as u16),
                Unsigned32 => output.cast::<u32>().write(bits as u32),
                Unsigned64 => output.cast::<u64>().write(bits),
                Float => output.cast::<f32>().write(f32::from_bits(bits as u32)),
                Double => output.cast::<f64>().write(f64::from_bits(bits)),
                Pointer => output.cast::<*mut c_void>().write(bits as usize as *mut c_void),
                _ => return Err(EINVAL),
            },
            Value::Text(data, terminate, length) => {
                let wide = matches!(target, Wide | AllocWide);
                let allocate = matches!(target, AllocBytes | AllocWide);
                let storage = if allocate {
                    let unit = if wide { size_of::<Wchar>() } else { 1 };
                    let size = length.checked_add(usize::from(terminate))
                        .and_then(|len| len.checked_mul(unit)).ok_or(EOVERFLOW)?;
                    let storage = malloc(size);
                    if storage.is_null() {
                        return Err(ENOMEM);
                    }
                    storage
                } else {
                    output
                };
                if let Err(error) = write_text(storage, wide, data, terminate, length, locale) {
                    if allocate {
                        free(storage);
                    }
                    return Err(error);
                }
                if allocate {
                    if wide {
                        output.cast::<*mut Wchar>().write(storage.cast());
                    } else {
                        output.cast::<*mut c_char>().write(storage.cast());
                    }
                }
            }
        }
    }
    Ok(())
}

unsafe fn write_text<T: Copy + Into<i32>>(
    storage: *mut c_void, wide: bool, data: &[T], terminate: bool, length: usize, locale: Locale,
) -> Result<(), u32> {
    unsafe {
        if wide {
            let address = storage.cast::<Wchar>();
            if !locale.wide_input {
                let mut input = data.iter().map(|&value| value.into() as u8);
                let mut state = 0;
                for index in 0..length {
                    let character = decode(locale.charmap, &mut state, || Ok(input.next()))?.ok_or(EILSEQ)?;
                    address.add(index).write(character as Wchar);
                }
            } else {
                for (index, &value) in data.iter().enumerate() {
                    address.add(index).write(value.into());
                }
            }
            if terminate {
                address.add(length).write(0);
            }
        } else {
            let address = storage.cast::<u8>();
            if locale.wide_input {
                let mut offset = 0;
                let mut scalar = [0; 4];
                for &value in data {
                    let bytes = encode(locale.charmap, value.into(), &mut scalar).ok_or(EILSEQ)?;
                    ptr::copy_nonoverlapping(bytes.as_ptr(), address.add(offset), bytes.len());
                    offset += bytes.len();
                }
            } else {
                for (index, &value) in data.iter().enumerate() {
                    address.add(index).write(value.into() as u8);
                }
            }
            if terminate {
                address.add(length).write(0);
            }
        }
    }
    Ok(())
}

fn scan_locale(wide_input: bool) -> Locale {
    let charmap = charmap();
    Locale {
        charmap,
        wide_input,
        whitespace: if wide_input { wide_whitespace } else { byte_whitespace },
    }
}

unsafe fn scan<T: Copy + Default + Into<i32> + PartialEq>(
    input: &mut Input<T, impl FnMut() -> Result<Option<T>, u32>>,
    format: &[T],
    args: &mut VaList<'_>,
    locale: Locale,
    radix: &[T],
    decimal: impl FnMut(Format, &[T], Option<core::ops::Range<usize>>) -> Result<Option<u64>, u32>,
) -> Result<scanf::ResultCount, u32> {
    let positions = scanf::positions(format)?;
    let mut pointers = positions.map(|_| ptr::null_mut());
    if let Some(last) = positions.iter().rposition(Option::is_some) {
        for (pointer, target) in pointers.iter_mut().zip(&positions[..=last]) {
            *pointer = match target {
                Some(target) => unsafe { destination(args, *target) },
                // POSIX requires pointer arguments in the leading positions.
                None => unsafe { args.next_arg::<*mut c_void>() },
            };
        }
    }
    Ok(scanf::scan(input, format, locale, radix, &mut TokenBuffer::new(), decimal, |position, target, value| {
        let pointer = match position {
            Some(index) => pointers[index],
            None => unsafe { destination(args, target) },
        };
        unsafe { store(target, pointer, value, locale) }
    }))
}

unsafe fn string_units<T: Copy + Default + Into<i32> + PartialEq>(
    data: &[T], format: &[T], args: &mut VaList<'_>, wide: bool,
    radix: &[T],
    decimal: impl FnMut(Format, &[T], Option<core::ops::Range<usize>>) -> Result<Option<u64>, u32>,
) -> Result<c_int, u32> {
    let mut data = data.iter().copied();
    let mut input = Input::new(|| Ok(data.next()));
    let result = unsafe { scan(&mut input, format, args, scan_locale(wide), radix, decimal) }?;
    if let Some(error) = result.failure {
        crate::ffi::failure(error as c_int);
    }
    Ok(result.assigned)
}

unsafe fn string(input: *const c_char, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let data = unsafe { c_string(input) }?;
        let format = unsafe { c_string(format) }?;
        unsafe { string_units(data, format, args, false, numeric_locale().radix.to_bytes(), byte_decimal) }
    })(), EOF)
}

unsafe fn stream_units<T: Copy + Default + Into<i32> + PartialEq>(
    stream: *mut File, format: &[T], args: &mut VaList<'_>, orientation: Orientation,
    read: fn(&mut File, usize) -> Result<Option<T>, u32>,
    push_back: fn(&mut File, &[T]) -> Result<bool, u32>,
    radix: &[T],
    decimal: impl FnMut(Format, &[T], Option<core::ops::Range<usize>>) -> Result<Option<u64>, u32>,
) -> Result<c_int, u32> {
    with_reading_file(stream, orientation, |file, index| {
        let (result, pending) = {
            let mut input = Input::new(|| read(file, index));
            let result = unsafe { scan(&mut input, format, args, scan_locale(orientation == Orientation::Wide), radix, decimal) };
            let mut pending = [T::default(); 4];
            let length = input.pending().len();
            pending[..length].copy_from_slice(input.pending());
            (result, (pending, length))
        };
        let (bytes, length) = pending;
        let restored = if length == 0 { Ok(true) } else { push_back(file, &bytes[..length]) };
        let failure = result.as_ref().map_or_else(|&error| Some(error), |scan| scan.failure);
        if failure == Some(CANCEL_PENDING) {
            return Err(CANCEL_PENDING);
        }
        if !restored? { return Err(crate::EIO); }
        let result = result?;
        if let Some(error) = result.failure {
            file.state.error = true;
            crate::ffi::failure(error as c_int);
        }
        Ok(result.assigned)
    })
}

unsafe fn stream(file: *mut File, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let format = unsafe { c_string(format) }?;
        unsafe {
            stream_units(file, format, args, Orientation::Byte, get_byte,
                |file, bytes| Ok(file.state.restore_read(bytes)), numeric_locale().radix.to_bytes(), byte_decimal)
        }
    })(), EOF)
}

unsafe fn wide_c_string<'a>(input: *const Wchar) -> Result<&'a [Wchar], u32> {
    if input.is_null() {
        return Err(EINVAL);
    }
    Ok(unsafe { slice::from_raw_parts(input, wcslen(input)) })
}

unsafe fn wide_string(input: *const Wchar, format: *const Wchar, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let data = unsafe { wide_c_string(input) }?;
        let format = unsafe { wide_c_string(format) }?;
        let radix = [numeric_locale().radix_character as Wchar];
        unsafe { string_units(data, format, args, true, &radix, normalized_decimal) }
    })(), EOF)
}

unsafe fn wide_stream(file: *mut File, format: *const Wchar, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let format = unsafe { wide_c_string(format) }?;
        let radix = [numeric_locale().radix_character as Wchar];
        unsafe { stream_units(file, format, args, Orientation::Wide, get_character,
            |file, pending| push_character(file, pending[0]), &radix, normalized_decimal) }
    })(), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn sscanf(input: *const c_char, format: *const c_char, mut args: ...) -> c_int {
    unsafe { string(input, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vsscanf(input: *const c_char, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { string(input, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn fscanf(file: *mut File, format: *const c_char, mut args: ...) -> c_int {
    unsafe { stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vfscanf(file: *mut File, format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn scanf(format: *const c_char, mut args: ...) -> c_int {
    unsafe { stream(stdin, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vscanf(format: *const c_char, mut args: VaList<'_>) -> c_int {
    unsafe { stream(stdin, format, &mut args) }
}


#[no_mangle]
pub unsafe extern "C" fn swscanf(input: *const Wchar, format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_string(input, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vswscanf(input: *const Wchar, format: *const Wchar, mut args: VaList<'_>) -> c_int {
    unsafe { wide_string(input, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn fwscanf(file: *mut File, format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vfwscanf(file: *mut File, format: *const Wchar, mut args: VaList<'_>) -> c_int {
    unsafe { wide_stream(file, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn wscanf(format: *const Wchar, mut args: ...) -> c_int {
    unsafe { wide_stream(stdin, format, &mut args) }
}

#[no_mangle]
pub unsafe extern "C" fn vwscanf(format: *const Wchar, mut args: VaList<'_>) -> c_int {
    unsafe { wide_stream(stdin, format, &mut args) }
}
