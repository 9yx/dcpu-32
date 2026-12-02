//! Unbiased exponents of binary floating-point values.
use super::integer_significand;

use crate::{ffi::failure, EDOM, ERANGE};

#[no_mangle]
pub extern "C" fn ilogb(x: f64) -> i32 {
    if x == 0.0 || !x.is_finite() {
        failure(EDOM as i32);
        // FP_ILOGB0 and FP_ILOGBNAN are both INT_MIN in the guest ABI.
        return if x.is_infinite() { i32::MAX } else { i32::MIN };
    }
    integer_significand(x.abs()).1 + 52
}

#[no_mangle]
pub extern "C" fn logb(x: f64) -> f64 {
    if x == 0.0 {
        failure(ERANGE as i32);
        return f64::NEG_INFINITY;
    }
    if !x.is_finite() {
        return x.abs();
    }
    f64::from(integer_significand(x.abs()).1 + 52)
}

#[no_mangle]
pub extern "C" fn ilogbf(x: f32) -> i32 {
    ilogb(f64::from(x))
}

#[no_mangle]
pub extern "C" fn ilogbl(x: f64) -> i32 {
    ilogb(x)
}

#[no_mangle]
pub extern "C" fn logbf(x: f32) -> f32 {
    logb(f64::from(x)) as f32
}

#[no_mangle]
pub extern "C" fn logbl(x: f64) -> f64 {
    logb(x)
}
