//! POSIX hyperbolic functions over the guest software libm.
use super::compiler_builtins::math::partial_availability as builtins;

use crate::{ffi::failure, EDOM, ERANGE};

macro_rules! hyperbolic {
    ($binary32:ident, $binary64:ident, $long:ident, $x:ident => $domain_error:expr, $check_range:literal) => {
        hyperbolic!(@impl f32, $binary32, $x => $domain_error, $check_range);
        hyperbolic!(@impl f64, $binary64, $x => $domain_error, $check_range);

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
            if $check_range && $x.is_finite() && result.is_infinite() {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

hyperbolic!(sinhf, sinh, sinhl, x => false, true);
hyperbolic!(coshf, cosh, coshl, x => false, true);
hyperbolic!(tanhf, tanh, tanhl, x => false, false);
hyperbolic!(asinhf, asinh, asinhl, x => false, false);
hyperbolic!(acoshf, acosh, acoshl, x => x < 1.0, false);

#[no_mangle]
pub extern "C" fn atanh(x: f64) -> f64 {
    let magnitude = x.abs();
    if magnitude > 1.0 {
        failure(EDOM as i32);
        return f64::NAN;
    }
    if magnitude == 1.0 {
        failure(ERANGE as i32);
        return f64::INFINITY.copysign(x);
    }
    if magnitude <= 1.0 / (1u32 << 28) as f64 {
        // The cubic correction rounds away at this magnitude.
        return x;
    }

    // log1p(2t/(1-t)) / 2 with t = |x|. Below 1/2, compute
    // the correction separately so division does not perturb the leading term.
    let twice = 2.0 * magnitude;
    let denominator = 1.0 - magnitude;
    let ratio = if magnitude < 0.5 {
        twice + twice * magnitude / denominator
    } else {
        twice / denominator
    };
    (0.5 * builtins::log1p(ratio)).copysign(x)
}

#[no_mangle]
pub extern "C" fn atanhf(x: f32) -> f32 {
    atanh(f64::from(x)) as f32
}

#[no_mangle]
pub extern "C" fn atanhl(x: f64) -> f64 {
    atanh(x)
}
