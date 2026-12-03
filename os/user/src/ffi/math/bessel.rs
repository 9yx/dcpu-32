//! XSI Bessel functions over the guest software floating-point implementation.
use crate::{ffi::failure, EDOM, ERANGE};

fn first_kind(x: f64, calculate: impl FnOnce() -> f64) -> f64 {
    if x.is_infinite() {
        return 0.0;
    }
    let result = calculate();
    if x != 0.0 && result == 0.0 {
        failure(ERANGE as i32);
    }
    result
}

fn second_kind(x: f64, negative_odd_order: bool, calculate: impl FnOnce() -> f64) -> f64 {
    if x < 0.0 {
        failure(EDOM as i32);
        return f64::NAN;
    }
    if x == 0.0 {
        failure(ERANGE as i32);
        return if negative_odd_order { f64::INFINITY } else { f64::NEG_INFINITY };
    }
    if x == f64::INFINITY {
        return 0.0;
    }
    let result = calculate();
    if result.is_infinite() || result == 0.0 {
        failure(ERANGE as i32);
    }
    result
}

#[no_mangle]
pub extern "C" fn j0(x: f64) -> f64 {
    first_kind(x, || libm::j0(x))
}

#[no_mangle]
pub extern "C" fn j1(x: f64) -> f64 {
    first_kind(x, || libm::j1(x))
}

#[no_mangle]
pub extern "C" fn jn(n: i32, x: f64) -> f64 {
    first_kind(x, || libm::jn(n, x))
}

#[no_mangle]
pub extern "C" fn y0(x: f64) -> f64 {
    second_kind(x, false, || libm::y0(x))
}

#[no_mangle]
pub extern "C" fn y1(x: f64) -> f64 {
    second_kind(x, false, || libm::y1(x))
}

#[no_mangle]
pub extern "C" fn yn(n: i32, x: f64) -> f64 {
    second_kind(x, n < 0 && n & 1 != 0, || libm::yn(n, x))
}
