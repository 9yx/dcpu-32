//! UTC conversions for the C time ABI.

use core::ffi::{c_char, c_int, c_long};
use core::mem::MaybeUninit;
use core::ptr;

use crate::calendar::CivilTime;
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
        super::failure(super::EFAULT);
        return ptr::null_mut();
    }

    let date = CivilTime::from_epoch(unsafe { timer.read() });
    let Ok(year) = c_int::try_from(date.year - 1900) else {
        super::failure(EOVERFLOW as c_int);
        return ptr::null_mut();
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
            tm_isdst: 0,
            tm_gmtoff: 0,
            tm_zone: c"UTC".as_ptr(),
        });
    }
    result
}
