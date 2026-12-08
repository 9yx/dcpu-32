//! Wide input and output using the encoding selected when FILE is oriented.

use core::{ffi::c_int, ptr, slice};

use crate::{encoding::multibyte::{decode, encode}, ffi::{wcslen, Wchar, Wint, WEOF}, EBADF, EILSEQ, EINVAL};

use super::{
    get_byte, orient, report, stdin, stdout, with_file, with_oriented_file, with_cancellable_file, write_bytes,
    Backing, File, Orientation, IO_CANCELED, EOF, READ,
};

#[no_mangle]
pub unsafe extern "C" fn fwide(stream: *mut File, mode: c_int) -> c_int {
    report(with_file(stream, |file, _| {
        if file.orientation == Orientation::Unoriented && mode != 0 {
            orient(file, if mode < 0 { Orientation::Byte } else { Orientation::Wide })?;
        }
        Ok(file.orientation as c_int)
    }), 0)
}

pub(super) fn get_character(file: &mut File, index: usize) -> Result<Option<Wchar>, u32> {
    if file.wide_charmap == crate::encoding::Charmap::Latin1 {
        return get_byte(file, index).map(|byte| byte.map(Wchar::from));
    }
    let mut state = 0;
    let mut prefix = [0; 4];
    let mut length = 0;
    let mut read_error = false;
    let result = decode(file.wide_charmap, &mut state, || {
        let next = get_byte(file, index).inspect_err(|_| read_error = true)?;
        if let Some(byte) = next {
            prefix[length] = byte;
            length += 1;
        }
        Ok(next)
    });
    match result {
        Ok(None) if state != 0 => {
            file.state.error = true;
            Err(EILSEQ)
        }
        Ok(character) => Ok(character.map(|character| character as Wchar)),
        Err(error) => {
            if read_error && length != 0 {
                // A failed read has no complete character to return. Retain
                // its prefix so retry and fgetpos see the previous boundary.
                let restored = file.state.push_back_bytes(&prefix[..length]);
                debug_assert!(restored, "a partial character cannot leave unread pushback");
            }
            file.state.error |= error != IO_CANCELED;
            Err(error)
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fgetwc(stream: *mut File) -> Wint {
    let result = with_cancellable_file(stream, Orientation::Wide, get_character);
    report(result.map(|value| value.map_or(WEOF, |character| character as Wint)), WEOF)
}

#[no_mangle]
pub unsafe extern "C" fn getwc(stream: *mut File) -> Wint {
    unsafe { fgetwc(stream) }
}

#[no_mangle]
pub unsafe extern "C" fn getwchar() -> Wint {
    unsafe { fgetwc(stdin) }
}

#[no_mangle]
pub unsafe extern "C" fn fgetws(output: *mut Wchar, size: c_int, stream: *mut File) -> *mut Wchar {
    if size <= 0 || output.is_null() {
        return report(Err(EINVAL), ptr::null_mut());
    }
    report(with_cancellable_file(stream, Orientation::Wide, |file, index| {
        if file.state.eof {
            return Ok(ptr::null_mut());
        }
        let mut written = 0;
        while written < size as usize - 1 {
            let Some(character) = get_character(file, index)? else {
                if written == 0 {
                    return Ok(ptr::null_mut());
                }
                break;
            };
            unsafe { output.add(written).write(character) };
            written += 1;
            if character == Wchar::from(b'\n') {
                break;
            }
        }
        unsafe { output.add(written).write(0) };
        Ok(output)
    }), ptr::null_mut())
}

pub(super) fn write_wide(file: &mut File, index: usize, data: &[Wchar], cancellable: bool) -> Result<(), u32> {
    if let Backing::WideMemstream(buffer) = &mut file.backing {
        let result = if data.contains(&(WEOF as Wchar)) { Err(EILSEQ) } else { buffer.write(data) };
        return result.map(|_| ()).inspect_err(|_| file.state.error = true);
    }
    if data.is_empty() {
        return write_bytes(file, index, &[], cancellable).map(|_| ()).map_err(|(_, error)| error);
    }
    let mut bytes = [0; 128];
    let mut length = 0;
    let mut scalar = [0; 4];
    for &character in data {
        let encoded = encode(file.wide_charmap, character, &mut scalar).ok_or_else(|| {
            file.state.error = true;
            EILSEQ
        })?;
        if encoded.len() > bytes.len() - length {
            write_bytes(file, index, &bytes[..length], cancellable).map_err(|(_, error)| error)?;
            length = 0;
        }
        bytes[length..length + encoded.len()].copy_from_slice(encoded);
        length += encoded.len();
    }
    write_bytes(file, index, &bytes[..length], cancellable).map(|_| ()).map_err(|(_, error)| error)
}

#[no_mangle]
pub unsafe extern "C" fn fputwc(wc: Wchar, stream: *mut File) -> Wint {
    report(with_cancellable_file(stream, Orientation::Wide, |file, index| {
        write_wide(file, index, &[wc], true)?;
        Ok(wc as Wint)
    }), WEOF)
}

#[no_mangle]
pub unsafe extern "C" fn putwc(wc: Wchar, stream: *mut File) -> Wint {
    unsafe { fputwc(wc, stream) }
}

#[no_mangle]
pub unsafe extern "C" fn putwchar(wc: Wchar) -> Wint {
    unsafe { fputwc(wc, stdout) }
}

#[no_mangle]
pub unsafe extern "C" fn fputws(input: *const Wchar, stream: *mut File) -> c_int {
    if input.is_null() {
        return report(Err(EINVAL), EOF);
    }
    report(with_cancellable_file(stream, Orientation::Wide, |file, index| {
        let data = unsafe { slice::from_raw_parts(input, wcslen(input)) };
        write_wide(file, index, data, true).map(|()| 0)
    }), EOF)
}

pub(super) fn push_character(file: &mut File, character: Wchar) -> Result<bool, u32> {
    if file.access & READ == 0 {
        return Err(EBADF);
    }
    let mut bytes = [0; 4];
    let encoded = encode(file.wide_charmap, character, &mut bytes).ok_or(EILSEQ)?;
    file.used = true;
    Ok(file.state.push_back_bytes(encoded))
}

#[no_mangle]
pub unsafe extern "C" fn ungetwc(wc: Wint, stream: *mut File) -> Wint {
    if wc == WEOF { return WEOF; }
    report(with_oriented_file(stream, Orientation::Wide, |file, _| {
        Ok(if push_character(file, wc as Wchar)? { wc } else { WEOF })
    }), WEOF)
}
