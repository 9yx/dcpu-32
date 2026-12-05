//! C variadic adapters and input sources for the byte and wide scanf families.

use core::{ffi::{c_char, c_int, c_void, VaList}, mem::size_of, ptr, slice};

use crate::{
    ffi::{allocation::grow_buffer, float_parse::wide_decimal, free, malloc, multibyte::Wchar, wide_strings::wcslen},
    float_parse::Format,
    scanf::{self, Input, Scratch, Target, Value},
    EINVAL, ENOMEM, EOVERFLOW,
};

use super::{c_string, get_byte, report, stdin, wide::{get_character, push_character},
    with_oriented_file, File, Orientation, EOF};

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

unsafe fn store<T: Copy + Into<i32>>(target: Target, output: *mut c_void, value: Value<'_, T>) -> Result<(), u32> {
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
            Value::Text(bytes, terminate) => {
                let wide = matches!(target, Wide | AllocWide);
                let allocate = matches!(target, AllocBytes | AllocWide);
                let storage = if allocate {
                    let unit = if wide { size_of::<Wchar>() } else { 1 };
                    let size = bytes.len().checked_add(usize::from(terminate))
                        .and_then(|len| len.checked_mul(unit)).ok_or(EOVERFLOW)?;
                    let storage = malloc(size);
                    if storage.is_null() {
                        return Err(ENOMEM);
                    }
                    storage
                } else {
                    output
                };
                if wide {
                    let address = storage.cast::<Wchar>();
                    for (index, &byte) in bytes.iter().enumerate() {
                        address.add(index).write(byte.into());
                    }
                    if terminate {
                        address.add(bytes.len()).write(0);
                    }
                    if allocate {
                        output.cast::<*mut Wchar>().write(address);
                    }
                } else {
                    let address = storage.cast::<u8>();
                    // The scanner validated that every element can be represented as a byte.
                    for (index, &value) in bytes.iter().enumerate() {
                        address.add(index).write(value.into() as u8);
                    }
                    if terminate {
                        address.add(bytes.len()).write(0);
                    }
                    if allocate {
                        output.cast::<*mut c_char>().write(address.cast());
                    }
                }
            }
        }
    }
    Ok(())
}

unsafe fn scan<T: Copy + Default + Into<i32>>(
    input: &mut Input<T, impl FnMut() -> Result<Option<T>, u32>>,
    format: &[T],
    args: &mut VaList<'_>,
    decimal: impl FnMut(Format, &[T]) -> Result<Option<u64>, u32>,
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
    Ok(scanf::scan(input, format, &mut TokenBuffer::new(), decimal, |position, target, value| {
        let pointer = match position {
            Some(index) => pointers[index],
            None => unsafe { destination(args, target) },
        };
        unsafe { store(target, pointer, value) }
    }))
}

fn byte_decimal(format: Format, text: &[u8]) -> Result<Option<u64>, u32> {
    Ok(format.decimal(text))
}

unsafe fn string_units<T: Copy + Default + Into<i32>>(
    data: &[T], format: &[T], args: &mut VaList<'_>,
    decimal: impl FnMut(Format, &[T]) -> Result<Option<u64>, u32>,
) -> Result<c_int, u32> {
    let mut data = data.iter().copied();
    let mut input = Input::new(|| Ok(data.next()));
    let result = unsafe { scan(&mut input, format, args, decimal) }?;
    if let Some(error) = result.failure {
        crate::ffi::failure(error as c_int);
    }
    Ok(result.assigned)
}

unsafe fn string(input: *const c_char, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let data = unsafe { c_string(input) }?;
        let format = unsafe { c_string(format) }?;
        unsafe { string_units(data, format, args, byte_decimal) }
    })(), EOF)
}

unsafe fn stream_units<T: Copy + Default + Into<i32>>(
    stream: *mut File, format: &[T], args: &mut VaList<'_>, orientation: Orientation,
    read: fn(&mut File, usize) -> Result<Option<T>, u32>,
    push_back: fn(&mut File, T) -> Result<bool, u32>,
    decimal: impl FnMut(Format, &[T]) -> Result<Option<u64>, u32>,
) -> Result<c_int, u32> {
    with_oriented_file(stream, orientation, |file, index| {
        let (result, pending) = {
            let mut input = Input::new(|| read(file, index));
            let result = unsafe { scan(&mut input, format, args, decimal) };
            (result, input.pending())
        };
        if let Some(value) = pending {
            let restored = push_back(file, value)?;
            debug_assert!(restored, "the cursor consumed its lookahead");
        }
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
                |file, byte| Ok(file.state.push_back(byte)), byte_decimal)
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
        unsafe { string_units(data, format, args, wide_decimal) }
    })(), EOF)
}

unsafe fn wide_stream(file: *mut File, format: *const Wchar, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let format = unsafe { wide_c_string(format) }?;
        unsafe { stream_units(file, format, args, Orientation::Wide, get_character, push_character, wide_decimal) }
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
