//! Locale selection and comparison shared by the sorted-file utilities.

extern crate alloc;

use self::alloc::string::String;
use core::cmp::Ordering;
use dcpu32_collation::UnicodeCollator;
use super::Startup;
use dcpu32_user::{
    ffi::{locale_name_from_environment, named_collation, CollationProfile, LC_COLLATE},
    locale_data::collation::UnicodeOrder,
};

pub fn unicode_collator(order: UnicodeOrder) -> UnicodeCollator {
    match order {
        UnicodeOrder::Root => UnicodeCollator::root(),
        UnicodeOrder::Russian => UnicodeCollator::new(),
    }
}

pub fn from_environment(start: &Startup<'_>) -> impl Fn(&[u8], &[u8]) -> Ordering + use<> {
    comparator(profile_from_environment(start))
}

pub fn profile_from_environment(start: &Startup<'_>) -> &'static CollationProfile {
    locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
        .and_then(|name| named_collation(name).ok()).unwrap_or(&CollationProfile::Byte)
}

pub fn comparator(profile: &'static CollationProfile) -> impl Fn(&[u8], &[u8]) -> Ordering {
    let unicode = match profile {
        CollationProfile::Unicode(order, _) => Some(unicode_collator(*order)),
        _ => None,
    };
    move |left, right| match profile {
        CollationProfile::Byte => left.cmp(right),
        CollationProfile::Unicode(_, codeset) => {
            unicode.as_ref().unwrap().compare(codeset.collation_utf8(left, &mut String::new()),
                                              codeset.collation_utf8(right, &mut String::new()))
        }
        CollationProfile::Installed(record) => record.compare_bytes(left, right),
    }
}
