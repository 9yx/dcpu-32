//! XSI DATEMSK adapter using the guest file and clock ports.

use core::ffi::{c_char, c_int, CStr};
use core::{mem::MaybeUninit, ptr, slice};

use crate::calendar::parse::{parse_template_with_ctype, ParsedTime, TemplateMatch};
use crate::encoding::conversion::LocaleCodeset;
use crate::{O_CLOEXEC, O_NONBLOCK, O_RDONLY};
use crate::stat::{S_IFMT, S_IFREG};

use super::{with_caller_zone, publish_zone, store_local_tm, Tm};
use super::super::{__dcpu_errno_location, fclose, fdopen, ferror, free, getenv, getline, File};

const MISSING_MASK: c_int = 1;
const OPEN_ERROR: c_int = 2;
const STAT_ERROR: c_int = 3;
const NOT_REGULAR: c_int = 4;
const READ_ERROR: c_int = 5;
const NO_MEMORY: c_int = 6;
const NO_MATCH: c_int = 7;
const INVALID: c_int = 8;

static mut RESULT: MaybeUninit<Tm> = MaybeUninit::uninit();

#[export_name = "getdate_err"]
pub static mut GETDATE_ERR: c_int = 0;

/// # Safety
/// A non-null input and the process environment must contain readable C strings.
#[no_mangle]
pub unsafe extern "C" fn getdate(input: *const c_char) -> *mut Tm {
    match unsafe { read_date(input) } {
        Ok(value) => value,
        Err(error) => {
            unsafe { GETDATE_ERR = error };
            ptr::null_mut()
        }
    }
}

unsafe fn read_date(input: *const c_char) -> Result<*mut Tm, c_int> {
    let path = unsafe { getenv(c"DATEMSK".as_ptr()) };
    if path.is_null() || unsafe { *path } == 0 {
        return Err(MISSING_MASK);
    }
    if input.is_null() {
        return Err(INVALID);
    }

    let path = unsafe { CStr::from_ptr(path) }.to_bytes();
    let fd = crate::client::open_internal(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC).map_err(|_| OPEN_ERROR)?;
    let stream = match crate::fstat(fd) {
        Ok(stat) if stat.st_mode & S_IFMT == S_IFREG => {
            let stream = unsafe { fdopen(fd, c"r".as_ptr()) };
            if stream.is_null() {
                let _ = crate::close(fd);
                return Err(OPEN_ERROR);
            }
            stream
        }
        status => {
            let _ = crate::close(fd);
            return Err(if status.is_ok() { NOT_REGULAR } else { STAT_ERROR });
        }
    };

    with_caller_zone(|zone| {
        let (standard, daylight, _) = zone.standard_info();
        let zones = [standard.as_bytes(), daylight.unwrap_or("").as_bytes()];
        let input = unsafe { CStr::from_ptr(input) }.to_bytes();
        let parsed = unsafe { find_template(stream, input, zones) };
        unsafe { fclose(stream) };
        let parsed = parsed?;

        let now = crate::time::time().map_err(|_| INVALID)?;
        let utc = crate::calendar::template::resolve(&parsed, now, zone).ok_or(INVALID)?;
        let output = ptr::addr_of_mut!(RESULT).cast::<Tm>();
        unsafe { publish_zone(zone) };
        let result = unsafe { store_local_tm(utc, zone, output) };
        if result.is_null() { Err(INVALID) } else { Ok(result) }
    })
}

unsafe fn find_template(
    stream: *mut File, input: &[u8], zones: [&[u8]; 2],
) -> Result<ParsedTime, c_int> {
    let locale = super::super::locale::time_locale();
    let literal_case = super::super::wctype::locale_regex_case();
    let space_width = |input: &[u8]| {
        let codeset = LocaleCodeset::for_charmap(super::super::locale::charmap());
        codeset.decode_first(input).map_or(0, |(character, width)| {
            if super::super::wctype::wide_whitespace(character as i32) { width } else { 0 }
        })
    };
    let mut line = ptr::null_mut();
    let mut capacity = 0;
    let result = loop {
        let length = unsafe { getline(&mut line, &mut capacity, stream) };
        if length < 0 {
            break Err(if unsafe { ferror(stream) } == 0 {
                NO_MATCH
            } else if unsafe { __dcpu_errno_location().read() } == crate::ENOMEM as c_int {
                NO_MEMORY
            } else {
                READ_ERROR
            });
        }
        let bytes = unsafe { slice::from_raw_parts(line.cast::<u8>(), length as usize) };
        match parse_template_with_ctype(input, bytes, zones, locale, space_width, literal_case) {
            TemplateMatch::Date(date) => break Ok(date),
            TemplateMatch::Invalid => break Err(INVALID),
            TemplateMatch::NoMatch => {}
        }
    };
    unsafe { free(line.cast()) };
    result
}
