//! C variadic adapters and input sources for the byte scanf family.

use core::{ffi::{c_char, c_int, c_void, VaList}, mem::size_of, ptr, slice};

use crate::{
    ffi::{allocation::grow_buffer, free, malloc, multibyte::Wchar},
    scanf::{self, Input, Scratch, Target, Value},
    EINVAL, ENOMEM, EOVERFLOW,
};

use super::{c_string, get_byte, report, stdin, with_oriented_file, File, Orientation, EOF};

struct TokenBuffer {
    local: [u8; 128],
    heap: *mut u8,
    capacity: usize,
    length: usize,
}

impl TokenBuffer {
    fn new() -> Self {
        Self { local: [0; 128], heap: ptr::null_mut(), capacity: 0, length: 0 }
    }
}

impl Scratch for TokenBuffer {
    fn clear(&mut self) {
        self.length = 0;
    }

    fn push(&mut self, byte: u8) -> Result<(), u32> {
        if self.heap.is_null() && self.length < self.local.len() {
            self.local[self.length] = byte;
        } else {
            if self.length >= self.capacity {
                let needed = self.length.checked_add(1).ok_or(EOVERFLOW)?;
                let was_local = self.heap.is_null();
                (self.heap, self.capacity) = unsafe { grow_buffer(self.heap, needed)? };
                if was_local {
                    unsafe { self.heap.copy_from_nonoverlapping(self.local.as_ptr(), self.length) };
                }
            }
            unsafe { self.heap.add(self.length).write(byte) };
        }
        self.length += 1;
        Ok(())
    }

    fn bytes(&self) -> &[u8] {
        if self.heap.is_null() {
            &self.local[..self.length]
        } else {
            unsafe { slice::from_raw_parts(self.heap, self.length) }
        }
    }
}

impl Drop for TokenBuffer {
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

unsafe fn store(target: Target, output: *mut c_void, value: Value<'_>) -> Result<(), u32> {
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
                        address.add(index).write(Wchar::from(byte));
                    }
                    if terminate {
                        address.add(bytes.len()).write(0);
                    }
                    if allocate {
                        output.cast::<*mut Wchar>().write(address);
                    }
                } else {
                    let address = storage.cast::<u8>();
                    ptr::copy_nonoverlapping(bytes.as_ptr(), address, bytes.len());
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

unsafe fn scan(
    input: &mut Input<impl FnMut() -> Result<Option<u8>, u32>>,
    format: &[u8],
    args: &mut VaList<'_>,
) -> Result<scanf::ResultCount, u32> {
    let positions = scanf::positions(format)?;
    let mut pointers = [ptr::null_mut(); 64];
    if let Some(last) = positions.iter().rposition(Option::is_some) {
        for (pointer, target) in pointers.iter_mut().zip(&positions[..=last]) {
            *pointer = match target {
                Some(target) => unsafe { destination(args, *target) },
                // POSIX requires pointer arguments in the leading positions.
                None => unsafe { args.next_arg::<*mut c_void>() },
            };
        }
    }
    Ok(scanf::scan(input, format, &mut TokenBuffer::new(), |position, target, value| {
        let pointer = match position {
            Some(index) => pointers[index],
            None => unsafe { destination(args, target) },
        };
        unsafe { store(target, pointer, value) }
    }))
}

unsafe fn string(input: *const c_char, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let mut bytes = unsafe { c_string(input) }?.iter().copied();
        let format = unsafe { c_string(format) }?;
        let mut input = Input::new(|| Ok(bytes.next()));
        let result = unsafe { scan(&mut input, format, args) }?;
        if let Some(error) = result.failure {
            crate::ffi::failure(error as c_int);
        }
        Ok(result.assigned)
    })(), EOF)
}

unsafe fn stream(file: *mut File, format: *const c_char, args: &mut VaList<'_>) -> c_int {
    report((|| {
        let format = unsafe { c_string(format) }?;
        with_oriented_file(file, Orientation::Byte, |file, index| {
            let (result, pending) = {
                let mut input = Input::new(|| get_byte(file, index));
                let result = unsafe { scan(&mut input, format, args) };
                (result, input.pending())
            };
            if let Some(byte) = pending {
                let restored = file.state.push_back(byte);
                debug_assert!(restored, "the cursor consumed its lookahead");
            }
            let result = result?;
            if let Some(error) = result.failure {
                file.state.error = true;
                crate::ffi::failure(error as c_int);
            }
            Ok(result.assigned)
        })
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
