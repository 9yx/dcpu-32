//! POSIX power, cube root and hypotenuse functions over the guest software libm.
use super::compiler_builtins::math::{full_availability, partial_availability};

use crate::{ffi::failure, EDOM, ERANGE};

macro_rules! power_functions {
    ($float:ty, $pow:ident, $hypot:ident, $cbrt:ident) => {
        #[no_mangle]
        pub extern "C" fn $pow(x: $float, y: $float) -> $float {
            let result = partial_availability::$pow(x, y);
            // The numerical implementation handles odd exponents and the
            // special values. Classify errors only for finite inputs.
            if x.is_finite() && y.is_finite() {
                if result.is_nan() {
                    failure(EDOM as i32);
                } else if result.is_infinite() || (result == 0.0 && x != 0.0) {
                    failure(ERANGE as i32);
                }
            }
            result
        }

        #[no_mangle]
        pub extern "C" fn $hypot(x: $float, y: $float) -> $float {
            let result = partial_availability::$hypot(x, y);
            if result.is_infinite() && x.is_finite() && y.is_finite() {
                failure(ERANGE as i32);
            }
            result
        }

        #[no_mangle]
        pub extern "C" fn $cbrt(x: $float) -> $float {
            full_availability::$cbrt(x)
        }
    };
}

power_functions!(f32, powf, hypotf, cbrtf);
power_functions!(f64, pow, hypot, cbrt);

// The DCPU-32 long double ABI is binary64.
#[no_mangle]
pub extern "C" fn powl(x: f64, y: f64) -> f64 {
    pow(x, y)
}

#[no_mangle]
pub extern "C" fn hypotl(x: f64, y: f64) -> f64 {
    hypot(x, y)
}

#[no_mangle]
pub extern "C" fn cbrtl(x: f64) -> f64 {
    cbrt(x)
}
