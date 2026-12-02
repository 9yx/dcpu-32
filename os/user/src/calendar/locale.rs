//! Static LC_TIME data shared by the POSIX calendar APIs.

use core::ffi::CStr;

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
