//! Select LC_TIME at a utility's entry point.

use dcpu32_programs::startup::Startup;
use dcpu32_user::{
    calendar::TimeLocale,
    ffi::{LC_TIME, locale_name_from_environment, setlocale, time_locale},
};

pub fn from_environment(start: &Startup<'_>) -> &'static TimeLocale {
    if let Some(locale) = locale_name_from_environment(LC_TIME, |name| start.environment_value(name)) {
        // An unavailable locale leaves the initial C locale in effect.
        unsafe { setlocale(LC_TIME, locale.as_ptr()) };
    }
    time_locale()
}
