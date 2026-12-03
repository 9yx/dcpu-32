//! C complex arithmetic. The guest C frontend passes the two input
//! components by value and returns a complex result through an sret pointer.
//! A Rust repr(C) input struct would instead be passed by address.
#[repr(C)]
pub struct Complex32(f32, f32);

#[repr(C)]
pub struct Complex64(f64, f64);

macro_rules! complex_functions {
    ($real:ty, $complex:ident, $abs:ident, $arg:ident, $re:ident, $im:ident,
     $conj:ident, $proj:ident, $sqrt:ident, $exp:ident, $log:ident,
     $hypot:ident, $atan2:ident) => {
        #[no_mangle]
        pub extern "C" fn $abs(re: $real, im: $real) -> $real {
            libm::$hypot(re, im)
        }

        #[no_mangle]
        pub extern "C" fn $arg(re: $real, im: $real) -> $real {
            libm::$atan2(im, re)
        }

        #[no_mangle]
        pub extern "C" fn $re(re: $real, _im: $real) -> $real {
            re
        }

        #[no_mangle]
        pub extern "C" fn $im(_re: $real, im: $real) -> $real {
            im
        }

        #[no_mangle]
        pub extern "C" fn $conj(re: $real, im: $real) -> $complex {
            $complex(re, -im)
        }

        #[no_mangle]
        pub extern "C" fn $proj(re: $real, im: $real) -> $complex {
            if re.is_infinite() || im.is_infinite() {
                $complex(<$real>::INFINITY, (0.0 as $real).copysign(im))
            } else {
                $complex(re, im)
            }
        }

        #[no_mangle]
        pub extern "C" fn $sqrt(re: $real, im: $real) -> $complex {
            let Complex64(re, im) = principal_root(f64::from(re), f64::from(im));
            $complex(re as $real, im as $real)
        }
        #[no_mangle]
        pub extern "C" fn $exp(re: $real, im: $real) -> $complex {
            let Complex64(re, im) = exponential(f64::from(re), f64::from(im));
            $complex(re as $real, im as $real)
        }

        #[no_mangle]
        pub extern "C" fn $log(re: $real, im: $real) -> $complex {
            $complex(log_magnitude(f64::from(re), f64::from(im)) as $real, libm::$atan2(im, re))
        }
    };
}

complex_functions!(f32, Complex32, cabsf, cargf, crealf, cimagf, conjf, cprojf, csqrtf, cexpf, clogf, hypotf, atan2f);
complex_functions!(f64, Complex64, cabs, carg, creal, cimag, conj, cproj, csqrt, cexp, clog, hypot, atan2);
// Guest long double has the same binary64 representation as double.
complex_functions!(f64, Complex64, cabsl, cargl, creall, cimagl, conjl, cprojl, csqrtl, cexpl, clogl, hypot, atan2);

fn principal_root(re: f64, im: f64) -> Complex64 {
    if im.is_infinite() {
        return Complex64(f64::INFINITY, im);
    }
    if re.is_infinite() {
        return if re.is_sign_positive() {
            Complex64(re, if im.is_nan() { im } else { 0.0_f64.copysign(im) })
        } else {
            Complex64(if im.is_nan() { im } else { 0.0 }, f64::INFINITY.copysign(im))
        };
    }
    if re.is_nan() || im.is_nan() {
        return Complex64(f64::NAN, f64::NAN);
    }
    if re == 0.0 && im == 0.0 {
        return Complex64(0.0, im);
    }

    // Compute the larger component without overflowing the hypot or the sum,
    // or rounding subnormal inputs before taking the square root.
    let magnitude = re.abs().max(im.abs());
    let (scale, undo_root) = if magnitude > f64::MAX * 0.25 {
        (0.25, 2.0)
    } else if magnitude < 4.0 * f64::MIN_POSITIVE {
        (18_014_398_509_481_984.0, 1.0 / 134_217_728.0) // 2^54 and 2^-27
    } else {
        (1.0, 1.0)
    };
    let scaled_re = re * scale;
    let scaled_im = im * scale;
    let major = libm::sqrt(0.5 * (scaled_re.abs() + libm::hypot(scaled_re, scaled_im))) * undo_root;
    let minor = im / (2.0 * major);
    if re >= 0.0 {
        Complex64(major, minor)
    } else {
        Complex64(minor.abs(), major.copysign(im))
    }
}

fn log_magnitude(re: f64, im: f64) -> f64 {
    if re.is_infinite() || im.is_infinite() {
        return f64::INFINITY;
    }
    if re.is_nan() || im.is_nan() {
        return f64::NAN;
    }
    let large = re.abs().max(im.abs());
    let small = re.abs().min(im.abs());
    if large == 0.0 {
        return f64::NEG_INFINITY;
    }

    if (0.5..=1.5).contains(&large) {
        // Retain the rounding errors in the squared norm before subtracting 1.
        let large_sq = large * large;
        let small_sq = small * small;
        let sum = large_sq + small_sq;
        let error = ((large_sq - sum) + small_sq)
            + libm::fma(large, large, -large_sq)
            + libm::fma(small, small, -small_sq);
        return 0.5 * libm::log1p((sum - 1.0) + error);
    }

    // Factoring out the larger component avoids overflow and underflow.
    let ratio = small / large;
    libm::log(large) + 0.5 * libm::log1p(ratio * ratio)
}

fn exponential(re: f64, im: f64) -> Complex64 {
    if im == 0.0 {
        return Complex64(libm::exp(re), im);
    }
    if !im.is_finite() {
        return if re == f64::NEG_INFINITY {
            Complex64(0.0, 0.0)
        } else if re == f64::INFINITY {
            Complex64(re, f64::NAN)
        } else {
            Complex64(f64::NAN, f64::NAN)
        };
    }

    let (sin, cos) = libm::sincos(im);
    // Beyond these bounds every nonzero binary64 component overflows
    // or rounds to zero, even with the smallest possible trig factor.
    if re > 1500.0 {
        let overflow = |part: f64| {
            if part == 0.0 { part } else { f64::INFINITY.copysign(part) }
        };
        return Complex64(overflow(cos), overflow(sin));
    }
    if re < -750.0 {
        return Complex64(0.0_f64.copysign(cos), 0.0_f64.copysign(sin));
    }
    if !re.is_finite() || re.abs() <= 700.0 {
        let magnitude = libm::exp(re);
        return Complex64(magnitude * cos, magnitude * sin);
    }

    // Split the exponent before multiplication so each component rounds
    // at its own scale. Split ln(2) keeps the reduced exponent accurate.
    const LN2_HIGH: f64 = 6.931_471_803_691_238e-1;
    const LN2_LOW: f64 = 1.908_214_929_270_587_7e-10;
    let exponent = (re * core::f64::consts::LOG2_E) as i32;
    let n = f64::from(exponent);
    let magnitude = libm::exp((re - n * LN2_HIGH) - n * LN2_LOW);
    let scale = |part: f64| {
        let (fraction, power) = libm::frexp(part);
        libm::scalbn(magnitude * fraction, exponent + power)
    };
    Complex64(scale(cos), scale(sin))
}
