//! Static LC_TIME data shared by the POSIX calendar APIs.

use core::ffi::CStr;
use crate::encoding::{conversion::LocaleCodeset, Charmap};
use super::era::Era;

pub const DATE_TIME: &CStr = c"%a %b %e %T %Y";
pub const DATE: &CStr = c"%m/%d/%y";
pub const TIME: &CStr = c"%H:%M:%S";
pub const TIME_AMPM: &CStr = c"%I:%M:%S %p";
pub const AM: &CStr = c"AM";
pub const PM: &CStr = c"PM";

pub const WEEKDAYS: [&CStr; 7] = [
    c"Sunday", c"Monday", c"Tuesday", c"Wednesday", c"Thursday", c"Friday", c"Saturday",
];
pub const SHORT_WEEKDAYS: [&CStr; 7] = [c"Sun", c"Mon", c"Tue", c"Wed", c"Thu", c"Fri", c"Sat"];
pub const MONTHS: [&CStr; 12] = [
    c"January", c"February", c"March", c"April", c"May", c"June", c"July", c"August",
    c"September", c"October", c"November", c"December",
];
pub const SHORT_MONTHS: [&CStr; 12] = [
    c"Jan", c"Feb", c"Mar", c"Apr", c"May", c"Jun", c"Jul", c"Aug", c"Sep", c"Oct", c"Nov", c"Dec",
];

/// Calendar strings in the locale's byte encoding, with a Unicode view for wide output.
pub struct TimeLocale {
    pub(super) charmap: Charmap,
    unicode: Option<&'static Self>,
    pub date_time: &'static CStr,
    pub date: &'static CStr,
    pub time: &'static CStr,
    pub time_ampm: &'static CStr,
    pub am: &'static CStr,
    pub pm: &'static CStr,
    pub weekdays: [&'static CStr; 7],
    pub short_weekdays: [&'static CStr; 7],
    pub months: [&'static CStr; 12],
    pub short_months: [&'static CStr; 12],
    pub standalone_months: [&'static CStr; 12],
    pub short_standalone_months: [&'static CStr; 12],
    pub alternate_digits: &'static CStr,
    pub eras: &'static CStr,
    pub era_date_time: &'static CStr,
    pub era_date: &'static CStr,
    pub era_time: &'static CStr,
}

impl TimeLocale {
    /// Decode the first character of a calendar string using its stored encoding.
    pub fn decode(&self, bytes: &[u8]) -> Option<(char, usize)> {
        LocaleCodeset::for_charmap(self.charmap).decode_first(bytes)
    }

    pub(crate) fn from_fields(fields: crate::locale_data::TimeFields<'static>) -> Self {
        Self {
            charmap: Charmap::Utf8, unicode: None,
            date_time: fields[0], date: fields[1], time: fields[2], time_ampm: fields[3],
            am: fields[4], pm: fields[5],
            weekdays: fields[6..13].try_into().unwrap(),
            short_weekdays: fields[13..20].try_into().unwrap(),
            months: fields[20..32].try_into().unwrap(),
            short_months: fields[32..44].try_into().unwrap(),
            standalone_months: fields[44..56].try_into().unwrap(),
            short_standalone_months: fields[56..68].try_into().unwrap(),
            alternate_digits: fields[68],
            eras: fields[69],
            era_date_time: fields[70],
            era_date: fields[71],
            era_time: fields[72],
        }
    }

    pub(crate) fn from_encoded_fields(
        fields: crate::locale_data::TimeFields<'static>, codeset: LocaleCodeset, unicode: &'static Self,
    ) -> Self {
        Self { charmap: codeset.charmap(), unicode: Some(unicode), ..Self::from_fields(fields) }
    }

    pub(super) fn unicode_view(&self) -> &Self {
        self.unicode.unwrap_or(self)
    }

    pub(super) fn eras(&self) -> impl Iterator<Item = Era<'static>> {
        self.eras.to_bytes().split(|&byte| byte == b';').filter_map(Era::parse)
    }

    pub(super) fn era_template(&self, conversion: u8) -> Option<&'static [u8]> {
        let value = match conversion {
            b'c' => self.era_date_time,
            b'x' => self.era_date,
            b'X' => self.era_time,
            _ => return None,
        };
        (!value.is_empty()).then_some(value.to_bytes())
    }
}

pub(super) fn uses_alternate_number(conversion: u8) -> bool {
    matches!(conversion, b'd' | b'e' | b'H' | b'I' | b'm' | b'M' | b'S' | b'u' | b'U' | b'V' | b'w' | b'W' | b'y')
}

pub static POSIX_TIME: TimeLocale = TimeLocale {
    charmap: Charmap::Utf8, unicode: None,
    date_time: DATE_TIME, date: DATE, time: TIME, time_ampm: TIME_AMPM, am: AM, pm: PM,
    weekdays: WEEKDAYS, short_weekdays: SHORT_WEEKDAYS,
    months: MONTHS, short_months: SHORT_MONTHS,
    standalone_months: MONTHS, short_standalone_months: SHORT_MONTHS,
    alternate_digits: c"",
    eras: c"", era_date_time: c"", era_date: c"", era_time: c"",
};

// Gregorian names and short date order from Unicode CLDR 48 ru.xml.
// Unicode data terms are in ../encoding/case/UNICODE-LICENSE.txt.
pub static RUSSIAN_TIME: TimeLocale = TimeLocale {
    charmap: Charmap::Utf8, unicode: None,
    date_time: c"%d.%m.%Y, %T", date: c"%d.%m.%Y", time: TIME, time_ampm: c"",
    am: c"", pm: c"",
    weekdays: [c"воскресенье", c"понедельник", c"вторник", c"среда", c"четверг", c"пятница", c"суббота"],
    short_weekdays: [c"вс", c"пн", c"вт", c"ср", c"чт", c"пт", c"сб"],
    months: [
        c"января", c"февраля", c"марта", c"апреля", c"мая", c"июня",
        c"июля", c"августа", c"сентября", c"октября", c"ноября", c"декабря",
    ],
    short_months: [
        c"янв.", c"февр.", c"мар.", c"апр.", c"мая", c"июн.",
        c"июл.", c"авг.", c"сент.", c"окт.", c"нояб.", c"дек.",
    ],
    standalone_months: [
        c"январь", c"февраль", c"март", c"апрель", c"май", c"июнь",
        c"июль", c"август", c"сентябрь", c"октябрь", c"ноябрь", c"декабрь",
    ],
    short_standalone_months: [
        c"янв.", c"февр.", c"март", c"апр.", c"май", c"июнь",
        c"июль", c"авг.", c"сент.", c"окт.", c"нояб.", c"дек.",
    ],
    alternate_digits: c"",
    eras: c"", era_date_time: c"", era_date: c"", era_time: c"",
};
