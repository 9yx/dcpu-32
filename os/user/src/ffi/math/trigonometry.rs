//! POSIX trigonometry over the guest software libm.
use super::compiler_builtins::math::partial_availability as builtins;

use crate::{ffi::failure, EDOM, ERANGE};

macro_rules! unary {
    ($binary32:ident, $binary64:ident, $long:ident, $x:ident => $domain_error:expr, $check_range:literal) => {
        unary!(@impl f32, $binary32, $x => $domain_error, $check_range);
        unary!(@impl f64, $binary64, $x => $domain_error, $check_range);

        // The DCPU-32 long double ABI is binary64.
        #[no_mangle]
        pub extern "C" fn $long(x: f64) -> f64 {
            $binary64(x)
        }
    };
    (@impl $float:ty, $name:ident, $x:ident => $domain_error:expr, $check_range:literal) => {
        #[no_mangle]
        pub extern "C" fn $name($x: $float) -> $float {
            if $domain_error {
                failure(EDOM as i32);
                return <$float>::NAN;
            }
            let result = builtins::$name($x);
            if $check_range && result.is_infinite() {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

unary!(sinf, sin, sinl, x => x.is_infinite(), false);
unary!(cosf, cos, cosl, x => x.is_infinite(), false);
unary!(tanf, tan, tanl, x => x.is_infinite(), true);
unary!(asinf, asin, asinl, x => x.abs() > 1.0, false);
unary!(acosf, acos, acosl, x => x.abs() > 1.0, false);
unary!(atanf, atan, atanl, x => false, false);

macro_rules! quadrant {
    ($float:ty, $name:ident) => {
        #[no_mangle]
        pub extern "C" fn $name(y: $float, x: $float) -> $float {
            let result = builtins::$name(y, x);
            if result == 0.0 && y != 0.0 && y.is_finite() && x.is_finite() {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

quadrant!(f32, atan2f);
quadrant!(f64, atan2);

#[no_mangle]
pub extern "C" fn atan2l(y: f64, x: f64) -> f64 {
    atan2(y, x)
}
