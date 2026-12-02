//! POSIX exponential and logarithmic functions over the guest software libm.
use super::compiler_builtins::math::partial_availability as builtins;

use crate::{ffi::failure, EDOM, ERANGE};

macro_rules! exponential {
    ($float:ty, $name:ident, $minus_one:literal) => {
        #[no_mangle]
        pub extern "C" fn $name(x: $float) -> $float {
            if $minus_one && (x.is_subnormal() || x == 0.0) {
                return x;
            }
            let result = builtins::$name(x);
            // Report underflow to zero for exp and exp2. For expm1, the
            // subnormal inputs that could underflow already returned directly.
            if x.is_finite() && (result.is_infinite() || (!$minus_one && result == 0.0)) {
                failure(ERANGE as i32);
            }
            result
        }
    };
}

macro_rules! logarithm {
    ($float:ty, $name:ident, $pole:literal) => {
        #[no_mangle]
        pub extern "C" fn $name(x: $float) -> $float {
            if x < $pole {
                failure(EDOM as i32);
                return <$float>::NAN;
            }
            if x == $pole {
                failure(ERANGE as i32);
                return <$float>::NEG_INFINITY;
            }
            if $pole == -1.0 && (x.is_subnormal() || x == 0.0) {
                return x;
            }
            builtins::$name(x)
        }
    };
}

// The DCPU-32 long double ABI is binary64.
macro_rules! binary64_alias {
    ($name:ident, $binary64:ident) => {
        #[no_mangle]
        pub extern "C" fn $name(x: f64) -> f64 {
            $binary64(x)
        }
    };
}

exponential!(f32, expf, false);
exponential!(f64, exp, false);
binary64_alias!(expl, exp);
exponential!(f32, exp2f, false);
exponential!(f64, exp2, false);
binary64_alias!(exp2l, exp2);
exponential!(f32, expm1f, true);
exponential!(f64, expm1, true);
binary64_alias!(expm1l, expm1);

logarithm!(f32, logf, 0.0);
logarithm!(f64, log, 0.0);
binary64_alias!(logl, log);
logarithm!(f32, log2f, 0.0);
logarithm!(f64, log2, 0.0);
binary64_alias!(log2l, log2);
logarithm!(f32, log10f, 0.0);
logarithm!(f64, log10, 0.0);
binary64_alias!(log10l, log10);
logarithm!(f32, log1pf, -1.0);
logarithm!(f64, log1p, -1.0);
binary64_alias!(log1pl, log1p);
