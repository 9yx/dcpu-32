//! POSIX error and gamma functions over the guest software libm.
use super::compiler_builtins::math::partial_availability as builtins;

use crate::{ffi::failure, EDOM, ERANGE};

macro_rules! special {
    ($float:ty, $erf:ident, $erfc:ident, $tgamma:ident) => {
        #[no_mangle]
        pub extern "C" fn $erf(x: $float) -> $float {
            builtins::$erf(x)
        }

        #[no_mangle]
        pub extern "C" fn $erfc(x: $float) -> $float {
            let result = builtins::$erfc(x);
            if result == 0.0 && x.is_finite() {
                failure(ERANGE as i32);
            }
            result
        }

        #[no_mangle]
        pub extern "C" fn $tgamma(x: $float) -> $float {
            let result = builtins::$tgamma(x);
            if result.is_nan() && !x.is_nan() {
                failure(EDOM as i32);
            } else if x.is_finite() && (result.is_infinite() || result == 0.0) {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

special!(f32, erff, erfcf, tgammaf);
special!(f64, erf, erfc, tgamma);

// The DCPU-32 long double ABI is binary64.
#[no_mangle]
pub extern "C" fn erfl(x: f64) -> f64 {
    erf(x)
}

#[no_mangle]
pub extern "C" fn erfcl(x: f64) -> f64 {
    erfc(x)
}

#[no_mangle]
pub extern "C" fn tgammal(x: f64) -> f64 {
    tgamma(x)
}
