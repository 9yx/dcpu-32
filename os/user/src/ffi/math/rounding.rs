//! POSIX rounding with the guest's fixed nearest-even floating-point mode.
use super::compiler_builtins::math::full_availability as builtins;

use crate::{ffi::failure, EDOM};

fn checked_integer(rounded: f64, upper: f64) -> i64 {
    // MIN is exact even in binary64, while MAX may round up to the
    // exclusive upper limit. Comparing to MAX as a float would admit it.
    if rounded >= -upper && rounded < upper {
        return rounded as i64;
    }
    failure(EDOM as i32);
    0
}

macro_rules! rounding {
    ($float:ty, $rint:ident, $nearbyint:ident,
     $lrint:ident, $llrint:ident, $lround:ident, $llround:ident, $ties_even:ident) => {
        #[no_mangle]
        pub extern "C" fn $rint(x: $float) -> $float {
            builtins::$ties_even(x)
        }

        #[no_mangle]
        pub extern "C" fn $nearbyint(x: $float) -> $float {
            // Software arithmetic does not expose an inexact status flag.
            builtins::$ties_even(x)
        }

        #[no_mangle]
        pub extern "C" fn $lrint(x: $float) -> i32 {
            checked_integer(f64::from(builtins::$ties_even(x)), -(i32::MIN as f64)) as i32
        }

        #[no_mangle]
        pub extern "C" fn $llrint(x: $float) -> i64 {
            checked_integer(f64::from(builtins::$ties_even(x)), -(i64::MIN as f64))
        }

        #[no_mangle]
        pub extern "C" fn $lround(x: $float) -> i32 {
            checked_integer(builtins::round(f64::from(x)), -(i32::MIN as f64)) as i32
        }

        #[no_mangle]
        pub extern "C" fn $llround(x: $float) -> i64 {
            checked_integer(builtins::round(f64::from(x)), -(i64::MIN as f64))
        }
    };
}

rounding!(f32, rintf, nearbyintf, lrintf, llrintf, lroundf, llroundf, rintf);
rounding!(f64, rint, nearbyint, lrint, llrint, lround, llround, rint);
rounding!(f64, rintl, nearbyintl, lrintl, llrintl, lroundl, llroundl, rint);
