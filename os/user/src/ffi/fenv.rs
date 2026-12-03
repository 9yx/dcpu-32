//! The native software arithmetic has one rounding mode and no status flags.

use core::ffi::{c_int, c_uint};

const NEAREST: c_int = 0;

#[repr(C)]
pub struct Environment {
    state: c_uint,
}

#[no_mangle]
pub static __dcpu32_default_fenv: Environment = Environment { state: 0 };

#[no_mangle]
pub extern "C" fn fegetround() -> c_int {
    NEAREST
}

#[no_mangle]
pub extern "C" fn fesetround(rounding: c_int) -> c_int {
    c_int::from(rounding != NEAREST)
}

/// # Safety
/// A non-null pointer must be aligned and writable for an Environment.
#[no_mangle]
pub unsafe extern "C" fn fegetenv(output: *mut Environment) -> c_int {
    if output.is_null() {
        return 1;
    }
    unsafe { output.write(Environment { state: __dcpu32_default_fenv.state }) };
    0
}

/// # Safety
/// A non-null input must point to a readable, aligned Environment.
#[no_mangle]
pub unsafe extern "C" fn fesetenv(input: *const Environment) -> c_int {
    c_int::from(input.is_null() || unsafe { (*input).state } != __dcpu32_default_fenv.state)
}

/// # Safety
/// A non-null pointer must be aligned and writable for an Environment.
#[no_mangle]
pub unsafe extern "C" fn feholdexcept(output: *mut Environment) -> c_int {
    unsafe { fegetenv(output) }
}

/// # Safety
/// A non-null input must point to a readable, aligned Environment.
#[no_mangle]
pub unsafe extern "C" fn feupdateenv(input: *const Environment) -> c_int {
    unsafe { fesetenv(input) }
}

#[no_mangle]
pub extern "C" fn fetestexcept(_excepts: c_int) -> c_int {
    0
}

#[no_mangle]
pub extern "C" fn feclearexcept(excepts: c_int) -> c_int {
    c_int::from(excepts != 0)
}

#[no_mangle]
pub extern "C" fn feraiseexcept(excepts: c_int) -> c_int {
    c_int::from(excepts != 0)
}

/// # Safety
/// When the exception mask is zero, a non-null pointer must be writable and aligned.
#[no_mangle]
pub unsafe extern "C" fn fegetexceptflag(output: *mut c_uint, excepts: c_int) -> c_int {
    if excepts != 0 || output.is_null() {
        return 1;
    }
    unsafe { output.write(0) };
    0
}

#[no_mangle]
pub extern "C" fn fesetexceptflag(_flags: *const c_uint, excepts: c_int) -> c_int {
    c_int::from(excepts != 0)
}
