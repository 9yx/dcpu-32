//! UTC and local calendar conversions for the C time ABI.

use core::ffi::{c_char, c_int, c_long};
use core::mem::MaybeUninit;
use core::ptr;

use crate::calendar::{normalize_wall_time, CivilTime, TimeZone, TZNAME_MAX};
use crate::EOVERFLOW;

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
static mut STANDARD_NAME: [u8; TZNAME_MAX + 1] = {
    let mut name = [0; TZNAME_MAX + 1];
    name[0] = b'U';
    name[1] = b'T';
    name[2] = b'C';
    name
};
static mut DAYLIGHT_NAME: [u8; TZNAME_MAX + 1] = [0; TZNAME_MAX + 1];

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

unsafe fn caller_zone<'a>() -> TimeZone<'a> {
    let input = unsafe { super::getenv(c"TZ".as_ptr()) };
    if input.is_null() {
        return TimeZone::UTC;
    }
    let bytes = unsafe { core::ffi::CStr::from_ptr(input) }.to_bytes();
    TimeZone::parse(bytes).unwrap_or(TimeZone::UTC)
}

unsafe fn publish_zone(zone: &TimeZone<'_>) {
    let (standard, daylight, west) = zone.standard_info();
    // Guest libc has one thread per address space. The abbreviations have
    // separate storage so converting winter and summer dates preserves both.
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
    unsafe { publish_zone(&caller_zone()) };
}

/// # Safety
/// A non-null timer must point to a readable, aligned i64.
#[no_mangle]
pub unsafe extern "C" fn localtime(timer: *const i64) -> *mut Tm {
    let output = ptr::addr_of_mut!(BROKEN_DOWN_TIME).cast::<Tm>();
    unsafe { localtime_r(timer, output) }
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
    let zone = unsafe { caller_zone() };
    unsafe {
        publish_zone(&zone);
        store_local_tm(utc, &zone, result)
    }
}

/// # Safety
/// A non-null input must be aligned and writable for a Tm. Its six calendar
/// fields and tm_isdst must be initialized.
#[no_mangle]
pub unsafe extern "C" fn mktime(input: *mut Tm) -> i64 {
    if input.is_null() {
        return super::failure(super::EFAULT) as i64;
    }
    // C callers need only initialize the input members, so read them individually.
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
    let zone = unsafe { caller_zone() };
    unsafe { publish_zone(&zone) };
    let Some(utc) = zone.resolve_wall_time(local, dst) else {
        return super::failure(EOVERFLOW as c_int) as i64;
    };
    if unsafe { store_local_tm(utc, &zone, input) }.is_null() {
        return -1;
    }
    utc
}

unsafe fn store_local_tm(utc: i64, zone: &TimeZone<'_>, result: *mut Tm) -> *mut Tm {
    let (west, _, dst) = zone.at(utc);
    let Some(local) = utc.checked_sub(west) else {
        return tz_error(EOVERFLOW as c_int);
    };
    unsafe { store_tm(local, west, dst, TZ_NAMES[usize::from(dst)], result) }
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
