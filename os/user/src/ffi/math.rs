//! The DCPU-32 long double ABI is binary64. Reuse the linked binary64 routines.

unsafe extern "C" {
    fn fabs(x: f64) -> f64;
    fn copysign(x: f64, y: f64) -> f64;
    fn fmin(x: f64, y: f64) -> f64;
    fn fmax(x: f64, y: f64) -> f64;
    fn ceil(x: f64) -> f64;
    fn floor(x: f64) -> f64;
    fn trunc(x: f64) -> f64;
    fn round(x: f64) -> f64;
}

#[no_mangle]
pub extern "C" fn fabsl(x: f64) -> f64 {
    unsafe { fabs(x) }
}

#[no_mangle]
pub extern "C" fn copysignl(x: f64, y: f64) -> f64 {
    unsafe { copysign(x, y) }
}

#[no_mangle]
pub extern "C" fn ceill(x: f64) -> f64 {
    unsafe { ceil(x) }
}

#[no_mangle]
pub extern "C" fn floorl(x: f64) -> f64 {
    unsafe { floor(x) }
}

#[no_mangle]
pub extern "C" fn truncl(x: f64) -> f64 {
    unsafe { trunc(x) }
}

#[no_mangle]
pub extern "C" fn roundl(x: f64) -> f64 {
    unsafe { round(x) }
}

#[no_mangle]
pub extern "C" fn fminl(x: f64, y: f64) -> f64 {
    unsafe { fmin(x, y) }
}

#[no_mangle]
pub extern "C" fn fmaxl(x: f64, y: f64) -> f64 {
    unsafe { fmax(x, y) }
}
