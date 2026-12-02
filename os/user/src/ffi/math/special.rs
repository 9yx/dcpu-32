//! POSIX error and gamma functions over the guest software libm.
use core::{
    ffi::c_char,
    sync::atomic::{AtomicI32, Ordering},
};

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

// XSI exposes an int object. Atomic stores keep concurrent library calls
// race-free. C callers must synchronize plain accesses to this object.
#[no_mangle]
pub static signgam: AtomicI32 = AtomicI32::new(0);

macro_rules! logarithmic_gamma {
    ($float:ty, $name:ident, $with_sign:ident) => {
        #[no_mangle]
        pub extern "C" fn $name(x: $float) -> $float {
            let mut sign = 0;
            let result = builtins::$with_sign(x, &mut sign);
            signgam.store(sign, Ordering::Relaxed);
            if x.is_finite() && result.is_infinite() {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

logarithmic_gamma!(f32, lgammaf, lgammaf_r);
logarithmic_gamma!(f64, lgamma, lgamma_r);

#[no_mangle]
pub extern "C" fn lgammal(x: f64) -> f64 {
    lgamma(x)
}

// The floating-point text parser uses the canonical quiet NaN for every tag.
#[no_mangle]
pub extern "C" fn nanf(_tag: *const c_char) -> f32 {
    f32::from_bits(0x7fc0_0000)
}

#[no_mangle]
pub extern "C" fn nan(_tag: *const c_char) -> f64 {
    f64::from_bits(0x7ff8_0000_0000_0000)
}

#[no_mangle]
pub extern "C" fn nanl(tag: *const c_char) -> f64 {
    nan(tag)
}
