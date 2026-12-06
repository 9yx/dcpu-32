use core::ffi::{c_char, c_int, CStr};
use crate::{encoding::case::CaseMapping, locale_data::collation::CollationRecord, pattern};

pub(super) fn installed_collation() -> Option<CollationRecord<'static>> {
    unsafe { super::collation_profile(core::ptr::null_mut()) }.pattern_record()
}

pub(super) fn pattern_collation() -> Option<CollationRecord<'static>> {
    installed_collation().or_else(|| {
        (super::locale::charmap() == crate::encoding::Charmap::Utf8).then_some(CollationRecord::UTF8_IDENTITY)
    })
}

/// Match POSIX patterns with a snapshot of the calling thread's locale.
pub struct FnmatchLocale {
    collation: Option<CollationRecord<'static>>,
    case: CaseMapping,
    ctype: pattern::PatternCtype,
}

impl FnmatchLocale {
    pub fn current() -> Self {
        let case = super::locale_regex_case();
        let codeset = super::ctype_codeset();
        let collation = installed_collation().map(|record| record.for_pattern_codeset(codeset))
            .or_else(|| case.has_local_case().then(|| CollationRecord::identity(codeset)));
        Self { collation, case, ctype: super::wctype::pattern_ctype(super::locale::ctype_profile()) }
    }

    pub fn matches(&self, pattern: &[u8], string: &[u8], flags: u32) -> Result<bool, u32> {
        let matcher = pattern::Pattern::posix(pattern, flags).with_ctype(self.ctype);
        match self.collation {
            Some(record) => matcher.matches_with_locale(string, record, Some(self.case)),
            None => Ok(matcher.matches(string)),
        }
    }
}

/// # Safety
/// Both pointers must identify readable NUL-terminated byte strings.
#[no_mangle]
pub unsafe extern "C" fn fnmatch(pattern: *const c_char, string: *const c_char, flags: c_int) -> c_int {
    let pattern = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let string = unsafe { CStr::from_ptr(string) }.to_bytes();
    let matched = match FnmatchLocale::current().matches(pattern, string, flags as u32) {
        Ok(matched) => matched,
        Err(error) => {
            super::failure(error as c_int);
            false
        }
    };
    if matched { 0 } else { pattern::FNM_NOMATCH }
}
