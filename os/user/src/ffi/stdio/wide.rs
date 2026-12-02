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

fn output_byte(file: &mut File, wc: Wchar) -> Result<u8, u32> {
    encode_wide(wc).ok_or_else(|| {
        file.state.error = true;
        EILSEQ
    })
}

#[no_mangle]
pub unsafe extern "C" fn fputwc(wc: Wchar, stream: *mut File) -> Wint {
    report(with_oriented_file(stream, Orientation::Wide, |file, index| {
        if let Backing::WideMemstream(buffer) = &mut file.backing {
            let code = wc as Wint;
            let result = if code == WEOF { Err(EILSEQ) } else { buffer.write(&[wc]) };
            return result.map(|_| code).inspect_err(|_| file.state.error = true);
        }
        let byte = output_byte(file, wc)?;
        write_bytes(file, index, &[byte]).map_err(|(_, error)| error)?;
        Ok(Wint::from(byte))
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
        if let Backing::WideMemstream(buffer) = &mut file.backing {
            let data = unsafe { slice::from_raw_parts(input, wcslen(input)) };
            let result = if data.contains(&(WEOF as Wchar)) { Err(EILSEQ) } else { buffer.write(data) };
            return result.map(|_| 0).inspect_err(|_| file.state.error = true);
        }
        let mut cursor = input;
        let mut bytes = [0; 128];
        loop {
            let mut used = 0;
            while used < bytes.len() {
                let wc = unsafe { cursor.read() };
                if wc == 0 {
                    break;
                }
                bytes[used] = output_byte(file, wc)?;
                used += 1;
                cursor = unsafe { cursor.add(1) };
            }
            write_bytes(file, index, &bytes[..used]).map_err(|(_, error)| error)?;
            if used < bytes.len() {
                return Ok(0);
            }
        }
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
