//! UTC and local calendar conversions for the C time ABI.

use core::ffi::{c_char, c_int, c_long};
use core::mem::MaybeUninit;
use core::{ptr, slice};

use crate::calendar::{normalize_wall_time, CivilTime, TimeZone, TZNAME_MAX};
use crate::calendar::format::{self, CalendarField, CalendarFields};
use crate::calendar::parse::{self, ParsedZone};

mod getdate;
mod named_zone;
use named_zone::with_caller_zone;
pub use getdate::{getdate, GETDATE_ERR};
use crate::{EOVERFLOW, ERANGE};
use super::{multibyte::Wchar, wide_strings::wcslen};

#[repr(C)]
pub struct Tm {
    pub tm_sec: c_int,
    pub tm_min: c_int,
    pub tm_hour: c_int,
    pub tm_mday: c_int,
    pub tm_mon: c_int,
    pub tm_year: c_int,
    pub tm_wday: c_int,
    pub tm_yday: c_int,
    pub tm_isdst: c_int,
    pub tm_gmtoff: c_long,
    pub tm_zone: *const c_char,
}

static mut BROKEN_DOWN_TIME: MaybeUninit<Tm> = MaybeUninit::uninit();
static mut CALENDAR_TEXT: [u8; 26] = [0; 26];
static mut STANDARD_NAME: [u8; TZNAME_MAX + 1] = {
    let mut name = [0; TZNAME_MAX + 1];
    name[0] = b'U';
    name[1] = b'T';
    name[2] = b'C';
    name
};
static mut DAYLIGHT_NAME: [u8; TZNAME_MAX + 1] = [0; TZNAME_MAX + 1];
// tm_zone storage is independent of the public variables set by tzset.
static mut TM_ZONE_NAMES: [[u8; TZNAME_MAX + 1]; 2] = [[0; TZNAME_MAX + 1]; 2];
static ZONE_LOCK: crate::pthread::Mutex = crate::pthread::Mutex::new();

pub(crate) fn reset_zone_lock_in_child() {
    ZONE_LOCK.reset_in_child();
    named_zone::reset_lock_in_child();
}


#[export_name = "tzname"]
pub static mut TZ_NAMES: [*mut c_char; 2] = [
    ptr::addr_of_mut!(STANDARD_NAME).cast(),
    ptr::addr_of_mut!(DAYLIGHT_NAME).cast(),
];
#[export_name = "daylight"]
pub static mut TZ_HAS_DAYLIGHT: c_int = 0;
#[export_name = "timezone"]
pub static mut TZ_STANDARD_WEST: c_long = 0;

fn tz_error(error: c_int) -> *mut Tm {
    super::failure(error);
    ptr::null_mut()
}

unsafe fn publish_zone(zone: &TimeZone<'_>) {
    let (standard, daylight, west) = zone.standard_info();
    ZONE_LOCK.lock().expect("private timezone mutex");
    unsafe {
        copy_name(ptr::addr_of_mut!(STANDARD_NAME).cast(), standard);
        copy_name(ptr::addr_of_mut!(DAYLIGHT_NAME).cast(), daylight.unwrap_or(""));
        TZ_NAMES = [
            ptr::addr_of_mut!(STANDARD_NAME).cast(),
            ptr::addr_of_mut!(DAYLIGHT_NAME).cast(),
        ];
        TZ_HAS_DAYLIGHT = c_int::from(daylight.is_some());
        TZ_STANDARD_WEST = west as c_long;
    }
    ZONE_LOCK.unlock().expect("private timezone mutex");
}

fn tm_zone_name(zone: &TimeZone<'_>, name: &str, dst: bool) -> *const c_char {
    if let Some(stored) = zone.table_designation(name) {
        return stored.as_ptr();
    }
    ZONE_LOCK.lock().expect("private timezone mutex");
    let output = unsafe { ptr::addr_of_mut!(TM_ZONE_NAMES[usize::from(dst)]).cast::<u8>() };
    // A caller may still read tm_zone after another conversion with the same TZ.
    // The buffer stays NUL-terminated, including in an image copied during fork.
    if unsafe { core::ffi::CStr::from_ptr(output.cast()) }.to_bytes() != name.as_bytes() {
        unsafe { copy_name(output, name) };
    }
    ZONE_LOCK.unlock().expect("private timezone mutex");
    output.cast()
}

unsafe fn copy_name(output: *mut u8, name: &str) {
    unsafe {
        output.copy_from_nonoverlapping(name.as_ptr(), name.len());
        output.add(name.len()).write(0);
    }
}

/// # Safety
/// The process environment must contain readable C strings.
#[no_mangle]
pub unsafe extern "C" fn tzset() {
    unsafe { with_caller_zone(|zone| publish_zone(zone)) };
}

/// # Safety
/// A non-null timer must point to a readable, aligned i64.
#[no_mangle]
pub unsafe extern "C" fn localtime(timer: *const i64) -> *mut Tm {
    let output = ptr::addr_of_mut!(BROKEN_DOWN_TIME).cast::<Tm>();
    if timer.is_null() {
        return tz_error(super::EFAULT);
    }
    with_caller_zone(|zone| {
        unsafe {
            publish_zone(zone);
            store_local_tm(timer.read(), zone, output)
        }
    })
}

/// # Safety
/// Non-null pointers must be aligned. The timer must be readable and the
/// result must point to writable storage for a Tm.
#[no_mangle]
pub unsafe extern "C" fn localtime_r(timer: *const i64, result: *mut Tm) -> *mut Tm {
    if timer.is_null() || result.is_null() {
        return tz_error(super::EFAULT);
    }
    let utc = unsafe { timer.read() };
    with_caller_zone(|zone| {
        unsafe { store_local_tm(utc, zone, result) }
    })
}

/// # Safety
/// A non-null input must be aligned and writable for a Tm. Its six calendar
/// fields and tm_isdst must be initialized.
#[no_mangle]
pub unsafe extern "C" fn mktime(input: *mut Tm) -> i64 {
    if input.is_null() {
        return super::failure(super::EFAULT) as i64;
    }
    with_caller_zone(|zone| {
        unsafe { publish_zone(zone) };
        let Some(utc) = (unsafe { resolve_tm(input, zone) }) else {
            return super::failure(EOVERFLOW as c_int) as i64;
        };
        if unsafe { store_local_tm(utc, zone, input) }.is_null() {
            return -1;
        }
        utc
    })
}

unsafe fn resolve_tm(input: *const Tm, zone: &TimeZone<'_>) -> Option<i64> {
    // C callers need only initialize the members used by the conversion.
    let (local, dst) = unsafe {
        let local = normalize_wall_time(
            ptr::addr_of!((*input).tm_year).read(),
            ptr::addr_of!((*input).tm_mon).read(),
            ptr::addr_of!((*input).tm_mday).read(),
            ptr::addr_of!((*input).tm_hour).read(),
            ptr::addr_of!((*input).tm_min).read(),
            ptr::addr_of!((*input).tm_sec).read(),
        );
        let isdst = ptr::addr_of!((*input).tm_isdst).read();
        (local, (isdst >= 0).then_some(isdst > 0))
    };
    zone.resolve_wall_time(local, dst)
}

struct CalendarInput<'a> {
    tm: *const Tm,
    zone: &'a TimeZone<'a>,
}

impl CalendarFields for CalendarInput<'_> {
    fn get(&self, field: CalendarField) -> i64 {
        let tm = self.tm;
        unsafe {
            match field {
                CalendarField::Year => i64::from(ptr::addr_of!((*tm).tm_year).read()) + 1900,
                CalendarField::Month => i64::from(ptr::addr_of!((*tm).tm_mon).read()) + 1,
                CalendarField::Day => i64::from(ptr::addr_of!((*tm).tm_mday).read()),
                CalendarField::Hour => i64::from(ptr::addr_of!((*tm).tm_hour).read()),
                CalendarField::Minute => i64::from(ptr::addr_of!((*tm).tm_min).read()),
                CalendarField::Second => i64::from(ptr::addr_of!((*tm).tm_sec).read()),
                CalendarField::Weekday => i64::from(ptr::addr_of!((*tm).tm_wday).read()),
                CalendarField::YearDay => i64::from(ptr::addr_of!((*tm).tm_yday).read()),
            }
        }
    }

    fn epoch(&self) -> Result<i64, u32> {
        unsafe { resolve_tm(self.tm, self.zone) }.ok_or(EOVERFLOW)
    }

    fn offset(&self) -> Option<i64> {
        unsafe {
            (ptr::addr_of!((*self.tm).tm_isdst).read() >= 0)
                .then(|| i64::from(ptr::addr_of!((*self.tm).tm_gmtoff).read()))
        }
    }

    fn zone(&self) -> &[u8] {
        unsafe {
            if ptr::addr_of!((*self.tm).tm_isdst).read() < 0 {
                return b"";
            }
            let name = ptr::addr_of!((*self.tm).tm_zone).read();
            if name.is_null() { b"" } else { core::ffi::CStr::from_ptr(name).to_bytes() }
        }
    }
}

/// # Safety
/// Pattern must point to a readable C string and time to an aligned Tm
/// initialized for its conversions. Output must be writable for capacity
/// bytes and must not overlap the input objects.
#[no_mangle]
pub unsafe extern "C" fn strftime(
    output: *mut c_char,
    capacity: usize,
    pattern: *const c_char,
    time: *const Tm,
) -> usize {
    unsafe { strftime_with(output, capacity, pattern, time, super::locale::time_locale()) }
}

unsafe fn strftime_with(
    output: *mut c_char, capacity: usize, pattern: *const c_char, time: *const Tm,
    locale: &crate::calendar::TimeLocale,
) -> usize {
    if pattern.is_null() || time.is_null() || (capacity != 0 && output.is_null()) {
        super::failure(super::EFAULT);
        return 0;
    }
    with_caller_zone(|zone| {
        unsafe { publish_zone(zone) };
        if capacity == 0 {
            super::failure(ERANGE as c_int);
            return 0;
        }

        let pattern = unsafe { core::ffi::CStr::from_ptr(pattern) }.to_bytes();
        let mut used = 0;
        let mut write = |bytes: &[u8]| {
            if bytes.len() > capacity - 1 - used {
                return Err(ERANGE);
            }
            unsafe { output.cast::<u8>().add(used).copy_from_nonoverlapping(bytes.as_ptr(), bytes.len()) };
            used += bytes.len();
            Ok(())
        };
        match format::format_localized(&mut write, pattern, &CalendarInput { tm: time, zone: zone }, locale) {
            Ok(()) => {
                unsafe { output.add(used).write(0) };
                used
            }
            Err(error) => {
                super::failure(error as c_int);
                0
            }
        }
    })
}

/// # Safety
/// Pattern must point to a readable NUL-terminated wide string and time to
/// an aligned Tm initialized for its conversions. Output must be writable
/// for capacity wide elements and must not overlap the input objects.
#[no_mangle]
pub unsafe extern "C" fn wcsftime(
    output: *mut Wchar,
    capacity: usize,
    pattern: *const Wchar,
    time: *const Tm,
) -> usize {
    if pattern.is_null() || time.is_null() || (capacity != 0 && output.is_null()) {
        super::failure(super::EFAULT);
        return 0;
    }
    with_caller_zone(|zone| {
        unsafe { publish_zone(zone) };
        if capacity == 0 {
            super::failure(ERANGE as c_int);
            return 0;
        }

        let pattern = unsafe { slice::from_raw_parts(pattern, wcslen(pattern)) };
        let mut used = 0;
        let write = |characters: &[Wchar]| {
            if characters.len() > capacity - 1 - used {
                return Err(ERANGE);
            }
            unsafe { output.add(used).copy_from_nonoverlapping(characters.as_ptr(), characters.len()) };
            used += characters.len();
            Ok(())
        };
        match format::format_wide_localized(write, pattern, &CalendarInput { tm: time, zone: zone }, super::locale::time_locale()) {
            Ok(()) => {
                unsafe { output.add(used).write(0) };
                used
            }
            Err(error) => {
                super::failure(error as c_int);
                0
            }
        }
    })
}

/// # Safety
/// Pointers have the same requirements as strftime. Locale must be a live
/// explicit locale object returned by newlocale or duplocale.
#[no_mangle]
pub unsafe extern "C" fn strftime_l(
    output: *mut c_char,
    capacity: usize,
    pattern: *const c_char,
    time: *const Tm,
    locale: *mut super::locale::Locale,
) -> usize {
    if locale.is_null() || locale == super::locale::LC_GLOBAL_LOCALE {
        super::failure(crate::EINVAL as c_int);
        return 0;
    }
    unsafe { strftime_with(output, capacity, pattern, time, super::locale::time_locale_for(locale)) }
}

/// # Safety
/// Input and pattern must point to readable C strings. Output must be
/// writable and aligned for a Tm, and must not overlap either string.
#[no_mangle]
pub unsafe extern "C" fn strptime(
    input: *const c_char,
    pattern: *const c_char,
    output: *mut Tm,
) -> *mut c_char {
    if input.is_null() || pattern.is_null() || output.is_null() {
        return ptr::null_mut();
    }

    with_caller_zone(|zone| {
        let (standard, daylight, _) = zone.standard_info();
        let zones = [standard.as_bytes(), daylight.unwrap_or("").as_bytes()];
        let bytes = unsafe { core::ffi::CStr::from_ptr(input) }.to_bytes();
        let pattern = unsafe { core::ffi::CStr::from_ptr(pattern) }.to_bytes();
        let space_width = |input: &[u8]| usize::from(input.first().is_some_and(|&byte| {
            super::ctype::byte_whitespace(i32::from(byte))
        }));
        let Some((parsed, remaining)) = parse::parse_with_whitespace(
            bytes, pattern, zones, super::locale::time_locale(), space_width,
        ) else {
            return ptr::null_mut();
        };
        let consumed = bytes.len() - remaining.len();

        // Write only fields set by a conversion. In particular, tm_isdst is
        // left alone unless the input supplies a timezone or an epoch value.
        unsafe {
            macro_rules! field {
                ($source:ident, $target:ident) => {
                    if let Some(value) = parsed.$source {
                        ptr::addr_of_mut!((*output).$target).write(value);
                    }
                };
            }
            field!(year, tm_year);
            field!(month, tm_mon);
            field!(day, tm_mday);
            field!(hour, tm_hour);
            field!(minute, tm_min);
            field!(second, tm_sec);
            field!(weekday, tm_wday);
            field!(year_day, tm_yday);
            field!(offset, tm_gmtoff);
            if let Some(parsed_zone) = parsed.zone {
                let (dst, name) = match parsed_zone {
                    ParsedZone::Utc => (0, c"UTC".as_ptr()),
                    ParsedZone::Standard | ParsedZone::Daylight => {
                        let dst = matches!(parsed_zone, ParsedZone::Daylight);
                        publish_zone(zone);
                        let name = if dst { daylight.unwrap_or("") } else { standard };
                        (c_int::from(dst), tm_zone_name(zone, name, dst))
                    }
                };
                if parsed.offset.is_none() {
                    let west = if matches!(parsed_zone, ParsedZone::Utc) { 0 } else { zone.abbreviation_offset(dst != 0) };
                    ptr::addr_of_mut!((*output).tm_gmtoff).write(-west as c_long);
                }
                ptr::addr_of_mut!((*output).tm_isdst).write(dst);
                ptr::addr_of_mut!((*output).tm_zone).write(name);
            }
            input.add(consumed).cast_mut()
        }
    })
}

// The caller supplies an aligned Tm with the calendar fields initialized.
unsafe fn calendar_text(time: *const Tm) -> Option<[u8; 26]> {
    use CalendarField::*;
    let input = CalendarInput { tm: time, zone: &TimeZone::UTC };
    for (field, min, max) in [
        (Year, 1000, 9999), (Month, 1, 12), (Day, 1, 31), (Weekday, 0, 6),
        (Hour, 0, 23), (Minute, 0, 59), (Second, 0, 60),
    ] {
        if !(min..=max).contains(&input.get(field)) {
            return None;
        }
    }

    let mut buffer = [0; 26];
    let mut used = 0;
    let mut output = |bytes: &[u8]| {
        let chunk = buffer.get_mut(used..used + bytes.len()).ok_or(ERANGE)?;
        chunk.copy_from_slice(bytes);
        used += bytes.len();
        Ok(())
    };
    if format::format(&mut output, b"%a %b %e %T %Y\n", &input).is_err() || used != 25 {
        return None;
    }

    Some(buffer)
}

/// # Safety
/// A non-null time must be aligned with the calendar fields initialized.
#[no_mangle]
pub unsafe extern "C" fn asctime(time: *const Tm) -> *mut c_char {
    if time.is_null() {
        return ptr::null_mut();
    }
    let Some(buffer) = (unsafe { calendar_text(time) }) else {
        return ptr::null_mut();
    };
    let output = ptr::addr_of_mut!(CALENDAR_TEXT).cast::<c_char>();
    unsafe { output.cast::<u8>().copy_from_nonoverlapping(buffer.as_ptr(), buffer.len()) };
    output
}

/// # Safety
/// Non-null time must be aligned with the calendar fields initialized.
/// Non-null output must be writable for at least 26 bytes.
#[no_mangle]
pub unsafe extern "C" fn asctime_r(time: *const Tm, output: *mut c_char) -> *mut c_char {
    if time.is_null() || output.is_null() {
        super::failure(super::EFAULT);
        return ptr::null_mut();
    }
    let Some(buffer) = (unsafe { calendar_text(time) }) else {
        super::failure(EOVERFLOW as c_int);
        return ptr::null_mut();
    };
    unsafe { output.cast::<u8>().copy_from_nonoverlapping(buffer.as_ptr(), buffer.len()) };
    output
}

/// # Safety
/// A non-null timer must point to a readable, aligned i64.
#[no_mangle]
pub unsafe extern "C" fn ctime(timer: *const i64) -> *mut c_char {
    unsafe { asctime(localtime(timer)) }
}

/// # Safety
/// Non-null timer must point to a readable, aligned i64.
/// Non-null output must be writable for at least 26 bytes.
#[no_mangle]
pub unsafe extern "C" fn ctime_r(timer: *const i64, output: *mut c_char) -> *mut c_char {
    if timer.is_null() || output.is_null() {
        super::failure(super::EFAULT);
        return ptr::null_mut();
    }
    let mut time = MaybeUninit::uninit();
    let local = with_caller_zone(|zone| unsafe { store_local_tm(timer.read(), zone, time.as_mut_ptr()) });
    if local.is_null() {
        return ptr::null_mut();
    }
    unsafe { asctime_r(local, output) }
}

unsafe fn store_local_tm(utc: i64, zone: &TimeZone<'_>, result: *mut Tm) -> *mut Tm {
    let (west, name, dst) = zone.at(utc);
    let Some(local) = utc.checked_sub(west) else {
        return tz_error(EOVERFLOW as c_int);
    };
    unsafe { store_tm(local, west, dst, tm_zone_name(zone, name, dst), result) }
}

/// # Safety
/// A non-null timer must point to a readable, aligned i64.
#[no_mangle]
pub unsafe extern "C" fn gmtime(timer: *const i64) -> *mut Tm {
    let output = ptr::addr_of_mut!(BROKEN_DOWN_TIME).cast::<Tm>();
    unsafe { gmtime_r(timer, output) }
}

/// # Safety
/// Non-null pointers must be aligned. The timer must be readable and the
/// result must point to writable storage for a Tm.
#[no_mangle]
pub unsafe extern "C" fn gmtime_r(timer: *const i64, result: *mut Tm) -> *mut Tm {
    if timer.is_null() || result.is_null() {
        return tz_error(super::EFAULT);
    }
    unsafe { store_tm(timer.read(), 0, false, c"UTC".as_ptr(), result) }
}

unsafe fn store_tm(
    local: i64,
    west: i64,
    dst: bool,
    name: *const c_char,
    result: *mut Tm,
) -> *mut Tm {
    let date = CivilTime::from_epoch(local);
    let Ok(year) = c_int::try_from(date.year - 1900) else {
        return tz_error(EOVERFLOW as c_int);
    };
    unsafe {
        result.write(Tm {
            tm_sec: date.second as c_int,
            tm_min: date.minute as c_int,
            tm_hour: date.hour as c_int,
            tm_mday: date.day as c_int,
            tm_mon: date.month as c_int - 1,
            tm_year: year,
            tm_wday: date.weekday as c_int,
            tm_yday: date.year_day as c_int,
            tm_isdst: c_int::from(dst),
            tm_gmtoff: -west as c_long,
            tm_zone: name,
        });
    }
    result
}
