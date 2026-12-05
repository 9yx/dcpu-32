//! POSIX locale data exposed by <langinfo.h>.

use core::ffi::{c_char, c_int, CStr};

use crate::{calendar::TimeLocale, format::NumericLocale};

use super::locale::{self, Locale, LC_GLOBAL_LOCALE};

pub const CODESET: c_int = 1;
pub const D_T_FMT: c_int = 2;
pub const D_FMT: c_int = 3;
pub const T_FMT: c_int = 4;
pub const T_FMT_AMPM: c_int = 5;
pub const AM_STR: c_int = 6;
pub const PM_STR: c_int = 7;
pub const DAY_1: c_int = 8;
pub const DAY_7: c_int = 14;
pub const ABDAY_1: c_int = 15;
pub const ABDAY_7: c_int = 21;
pub const MON_1: c_int = 22;
pub const MON_12: c_int = 33;
pub const ALTMON_1: c_int = 34;
pub const ALTMON_12: c_int = 45;
pub const ABMON_1: c_int = 46;
pub const ABMON_12: c_int = 57;
pub const ABALTMON_1: c_int = 58;
pub const ABALTMON_12: c_int = 69;
pub const RADIXCHAR: c_int = 75;
pub const THOUSEP: c_int = 76;
pub const YESEXPR: c_int = 77;
pub const NOEXPR: c_int = 78;

pub(super) fn codeset(utf8: bool) -> &'static CStr {
    if utf8 { c"UTF-8" } else { c"ISO-8859-1" }
}

fn value(item: c_int, utf8: bool, time: &TimeLocale, numeric: &NumericLocale) -> &'static CStr {
    match item {
        CODESET => codeset(utf8),
        D_T_FMT => time.date_time,
        D_FMT => time.date,
        T_FMT => time.time,
        T_FMT_AMPM => time.time_ampm,
        AM_STR => time.am,
        PM_STR => time.pm,
        DAY_1..=DAY_7 => time.weekdays[(item - DAY_1) as usize],
        ABDAY_1..=ABDAY_7 => time.short_weekdays[(item - ABDAY_1) as usize],
        MON_1..=MON_12 => time.months[(item - MON_1) as usize],
        ABMON_1..=ABMON_12 => time.short_months[(item - ABMON_1) as usize],
        ALTMON_1..=ALTMON_12 => time.standalone_months[(item - ALTMON_1) as usize],
        ABALTMON_1..=ABALTMON_12 => time.short_standalone_months[(item - ABALTMON_1) as usize],
        RADIXCHAR => numeric.radix,
        THOUSEP => numeric.thousands,
        YESEXPR => c"^[yY]",
        NOEXPR => c"^[nN]",
        // The POSIX locale has no alternative months, digits, era,
        // grouping separator, or currency symbol.
        _ => c"",
    }
}

#[no_mangle]
pub extern "C" fn nl_langinfo(item: c_int) -> *mut c_char {
    value(item, item == CODESET && locale::uses_utf8(), locale::time_locale(), locale::numeric_locale()).as_ptr().cast_mut()
}

/// # Safety
/// Locale must be a live explicit locale object returned by libc.
#[no_mangle]
pub unsafe extern "C" fn nl_langinfo_l(item: c_int, locale: *mut Locale) -> *mut c_char {
    if locale.is_null() || locale == LC_GLOBAL_LOCALE {
        return c"".as_ptr().cast_mut();
    }
    value(item, item == CODESET && unsafe { locale::locale_uses_utf8(locale) }, unsafe { locale::time_locale_for(locale) }, unsafe { locale::numeric_locale_for(locale) }).as_ptr().cast_mut()
}
