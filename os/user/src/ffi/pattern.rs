use core::ffi::{c_char, c_int, CStr};
use crate::{locale_data::collation::CollationRecord, pattern};

pub(super) fn installed_collation() -> Option<CollationRecord<'static>> {
    match unsafe { super::collation_profile(core::ptr::null_mut()) } {
        super::CollationProfile::Installed(record) => Some(*record),
        _ => None,
    }
}

pub(super) fn pattern_collation() -> Option<CollationRecord<'static>> {
    installed_collation().or_else(|| {
        (super::locale::charmap() == crate::encoding::Charmap::Utf8).then_some(CollationRecord::UTF8_IDENTITY)
    })
}

/// # Safety
/// Both pointers must identify readable NUL-terminated byte strings.
#[no_mangle]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, string: *const c_char, flags: c_int) -> c_int {
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let string = unsafe { CStr::from_ptr(string) }.to_bytes();
    let matcher = pattern::Pattern::posix(pattern, flags as u32).with_classes(super::locale_pattern_class);
    let matched = match pattern_collation() {
        Some(record) => match matcher.matches_with_collation(string, record) {
            Ok(matched) => matched,
            Err(error) => {
                super::failure(error as c_int);
                false
            }
        },
        None => matcher.matches(string),
    };
    if matched { 0 } else { pattern::FNM_NOMATCH }
}
