//! Wide input and output in the guest's single-byte C locale.

use core::{ffi::c_int, ptr, slice};

use crate::{encoding::encode_wide, ffi::{wcslen, Wchar, Wint, WEOF}, EBADF, EILSEQ, EINVAL};

use super::{
    get_byte, report, stdin, stdout, with_file, with_oriented_file, write_bytes, Backing, File,
    Orientation, EOF, READ,
};

#[no_mangle]
pub unsafe extern "C" fn fwide(stream: *mut File, mode: c_int) -> c_int {
    report(with_file(stream, |file, _| {
        if file.orientation == Orientation::Unoriented {
            file.orientation = match mode.cmp(&0) {
                core::cmp::Ordering::Less => Orientation::Byte,
                core::cmp::Ordering::Equal => Orientation::Unoriented,
                core::cmp::Ordering::Greater => Orientation::Wide,
            };
        }
        Ok(file.orientation as c_int)
    }), 0)
}

#[no_mangle]
pub unsafe extern "C" fn fgetwc(stream: *mut File) -> Wint {
    let result = with_oriented_file(stream, Orientation::Wide, get_byte);
    report(result.map(|byte| byte.map_or(WEOF, Wint::from)), WEOF)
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
    report(with_oriented_file(stream, Orientation::Wide, |file, index| {
        if file.state.eof {
            return Ok(ptr::null_mut());
        }
        let mut written = 0;
        while written < size as usize - 1 {
            let Some(byte) = get_byte(file, index)? else {
                if written == 0 {
                    return Ok(ptr::null_mut());
                }
                break;
            };
            unsafe { output.add(written).write(Wchar::from(byte)) };
            written += 1;
            if byte == b'\n' {
                break;
            }
        }
        unsafe { output.add(written).write(0) };
        Ok(output)
    }), ptr::null_mut())
}

pub(super) fn write_wide(file: &mut File, index: usize, data: &[Wchar]) -> Result<(), u32> {
    if let Backing::WideMemstream(buffer) = &mut file.backing {
        let result = if data.contains(&(WEOF as Wchar)) { Err(EILSEQ) } else { buffer.write(data) };
        return result.map(|_| ()).inspect_err(|_| file.state.error = true);
    }
    if data.is_empty() {
        return write_bytes(file, index, &[]).map(|_| ()).map_err(|(_, error)| error);
    }
    let mut bytes = [0; 128];
    for chunk in data.chunks(bytes.len()) {
        for (dst, &wc) in bytes.iter_mut().zip(chunk) {
            *dst = encode_wide(wc).ok_or_else(|| {
                file.state.error = true;
                EILSEQ
            })?;
        }
        write_bytes(file, index, &bytes[..chunk.len()]).map_err(|(_, error)| error)?;
    }
    Ok(())
}

#[no_mangle]
pub unsafe extern "C" fn fputwc(wc: Wchar, stream: *mut File) -> Wint {
    report(with_oriented_file(stream, Orientation::Wide, |file, index| {
        write_wide(file, index, &[wc])?;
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
    report(with_oriented_file(stream, Orientation::Wide, |file, index| {
        let data = unsafe { slice::from_raw_parts(input, wcslen(input)) };
        write_wide(file, index, data).map(|()| 0)
    }), EOF)
}

#[no_mangle]
pub unsafe extern "C" fn ungetwc(wc: Wint, stream: *mut File) -> Wint {
    if wc == WEOF {
        return WEOF;
    }
    report(with_oriented_file(stream, Orientation::Wide, |file, _| {
        if file.access & READ == 0 {
            return Err(EBADF);
        }
        let byte = u8::try_from(wc).map_err(|_| EILSEQ)?;
        file.used = true;
        Ok(if file.state.push_back(byte) { wc } else { WEOF })
    }), WEOF)
}
