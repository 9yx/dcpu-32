//! C complex arithmetic. The guest C frontend passes the two input
//! components by value and returns a complex result through an sret pointer.
//! A Rust repr(C) input struct would instead be passed by address.
#[repr(C)]
pub struct Complex32(f32, f32);

#[repr(C)]
pub struct Complex64(f64, f64);

macro_rules! complex_functions {
    ($real:ty, $complex:ident, $abs:ident, $arg:ident, $re:ident, $im:ident,
     $conj:ident, $proj:ident, $sqrt:ident, $hypot:ident, $atan2:ident) => {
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
    };
}

complex_functions!(f32, Complex32, cabsf, cargf, crealf, cimagf, conjf, cprojf, csqrtf, hypotf, atan2f);
complex_functions!(f64, Complex64, cabs, carg, creal, cimag, conj, cproj, csqrt, hypot, atan2);
// Guest long double has the same binary64 representation as double.
complex_functions!(f64, Complex64, cabsl, cargl, creall, cimagl, conjl, cprojl, csqrtl, hypot, atan2);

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
