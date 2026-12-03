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
            $complex(
                log_magnitude(f64::from(re), f64::from(im)) as $real,
                libm::$atan2(im, re),
            )
        }
    };
}

complex_functions!(
    f32, Complex32, cabsf, cargf, crealf, cimagf, conjf, cprojf, csqrtf, cexpf, clogf, hypotf,
    atan2f
);
complex_functions!(
    f64, Complex64, cabs, carg, creal, cimag, conj, cproj, csqrt, cexp, clog, hypot, atan2
);
// Guest long double has the same binary64 representation as double.
complex_functions!(
    f64, Complex64, cabsl, cargl, creall, cimagl, conjl, cprojl, csqrtl, cexpl, clogl, hypot, atan2
);

macro_rules! complex_trig {
    ($real:ty, $complex:ident; $($name:ident => $implementation:ident),+ $(,)?) => {
        $(
            #[no_mangle]
            pub extern "C" fn $name(re: $real, im: $real) -> $complex {
                let Complex64(re, im) = $implementation(f64::from(re), f64::from(im));
                $complex(re as $real, im as $real)
            }
        )+
    };
}

complex_trig!(f32, Complex32;
    ccosf => cosine,
    csinf => sine,
    ctanf => tangent,
    ccoshf => hyperbolic_cosine,
    csinhf => hyperbolic_sine,
    ctanhf => hyperbolic_tangent,
    cacosf => inverse_cosine,
    casinf => inverse_sine,
    catanf => inverse_tangent,
    cacoshf => inverse_hyperbolic_cosine,
    casinhf => inverse_hyperbolic_sine,
    catanhf => inverse_hyperbolic_tangent,
);
complex_trig!(f64, Complex64;
    ccos => cosine,
    csin => sine,
    ctan => tangent,
    ccosh => hyperbolic_cosine,
    csinh => hyperbolic_sine,
    ctanh => hyperbolic_tangent,
    cacos => inverse_cosine,
    casin => inverse_sine,
    catan => inverse_tangent,
    cacosh => inverse_hyperbolic_cosine,
    casinh => inverse_hyperbolic_sine,
    catanh => inverse_hyperbolic_tangent,
);
complex_trig!(f64, Complex64;
    ccosl => cosine,
    csinl => sine,
    ctanl => tangent,
    ccoshl => hyperbolic_cosine,
    csinhl => hyperbolic_sine,
    ctanhl => hyperbolic_tangent,
    cacosl => inverse_cosine,
    casinl => inverse_sine,
    catanl => inverse_tangent,
    cacoshl => inverse_hyperbolic_cosine,
    casinhl => inverse_hyperbolic_sine,
    catanhl => inverse_hyperbolic_tangent,
);

macro_rules! complex_power {
    ($real:ty, $complex:ident, $name:ident) => {
        #[no_mangle]
        pub extern "C" fn $name(
            re: $real,
            im: $real,
            exponent_re: $real,
            exponent_im: $real,
        ) -> $complex {
            let Complex64(re, im) = power(
                f64::from(re),
                f64::from(im),
                f64::from(exponent_re),
                f64::from(exponent_im),
            );
            $complex(re as $real, im as $real)
        }
    };
}

complex_power!(f32, Complex32, cpowf);
complex_power!(f64, Complex64, cpow);
complex_power!(f64, Complex64, cpowl);

fn principal_root(re: f64, im: f64) -> Complex64 {
    if im.is_infinite() {
        return Complex64(f64::INFINITY, im);
    }
    if re.is_infinite() {
        return if re.is_sign_positive() {
            Complex64(
                re,
                if im.is_nan() {
                    im
                } else {
                    0.0_f64.copysign(im)
                },
            )
        } else {
            Complex64(
                if im.is_nan() { im } else { 0.0 },
                f64::INFINITY.copysign(im),
            )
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
    exponential_components(re, cos, sin)
}

fn exponential_components(re: f64, cos: f64, sin: f64) -> Complex64 {
    if re < -750.0 {
        return Complex64(0.0_f64.copysign(cos), 0.0_f64.copysign(sin));
    }
    if re.is_nan() || re.abs() <= 700.0 {
        let magnitude = libm::exp(re);
        return Complex64(magnitude * cos, magnitude * sin);
    }
    scaled_exponential(re, cos, sin, 0)
}

// Scale both components by exp(real) * 2^shift. The large-argument
// hyperbolic functions use shift = -1 for the factor of one half.
fn scaled_exponential(real: f64, first: f64, second: f64, shift: i32) -> Complex64 {
    if real > 1500.0 {
        let overflow = |part: f64| {
            if part == 0.0 {
                part
            } else {
                f64::INFINITY.copysign(part)
            }
        };
        return Complex64(overflow(first), overflow(second));
    }

    // Split the exponent before multiplication so each component rounds
    // at its own scale. Split ln(2) keeps the reduced exponent accurate.
    const LN2_HIGH: f64 = 6.931_471_803_691_238e-1;
    const LN2_LOW: f64 = 1.908_214_929_270_587_7e-10;
    let exponent = (real * core::f64::consts::LOG2_E) as i32;
    let n = f64::from(exponent);
    let magnitude = libm::exp((real - n * LN2_HIGH) - n * LN2_LOW);
    let scale = |part: f64| {
        let (fraction, power) = libm::frexp(part);
        libm::scalbn(magnitude * fraction, exponent + power + shift)
    };
    Complex64(scale(first), scale(second))
}

fn cosine(re: f64, im: f64) -> Complex64 {
    hyperbolic_cosine(-im, re)
}

fn sine(re: f64, im: f64) -> Complex64 {
    let Complex64(x, y) = hyperbolic_sine(-im, re);
    Complex64(y, -x)
}

fn tangent(re: f64, im: f64) -> Complex64 {
    let Complex64(x, y) = hyperbolic_tangent(-im, re);
    Complex64(y, -x)
}

fn hyperbolic_cosine(re: f64, im: f64) -> Complex64 {
    if im == 0.0 {
        let zero = if re.is_sign_negative() { -im } else { im };
        return Complex64(libm::cosh(re), zero);
    }
    if !im.is_finite() {
        return match re.abs() {
            0.0 => Complex64(f64::NAN, re),
            f64::INFINITY => Complex64(f64::INFINITY, f64::NAN),
            _ => Complex64(f64::NAN, f64::NAN),
        };
    }

    let (sin, cos) = libm::sincos(im);
    if re.abs() > 700.0 {
        let sin = if re.is_sign_negative() { -sin } else { sin };
        return scaled_exponential(re.abs(), cos, sin, -1);
    }
    Complex64(libm::cosh(re) * cos, libm::sinh(re) * sin)
}

fn hyperbolic_sine(re: f64, im: f64) -> Complex64 {
    if im == 0.0 {
        return Complex64(libm::sinh(re), im);
    }
    if !im.is_finite() {
        let real = if re == 0.0 || re.is_infinite() {
            re
        } else {
            f64::NAN
        };
        return Complex64(real, f64::NAN);
    }

    let (sin, cos) = libm::sincos(im);
    if re.abs() > 700.0 {
        let cos = if re.is_sign_negative() { -cos } else { cos };
        return scaled_exponential(re.abs(), cos, sin, -1);
    }
    Complex64(libm::sinh(re) * cos, libm::cosh(re) * sin)
}

fn hyperbolic_tangent(re: f64, im: f64) -> Complex64 {
    if im == 0.0 {
        return Complex64(libm::tanh(re), im);
    }
    if !im.is_finite() {
        return if re.is_infinite() {
            Complex64(1.0_f64.copysign(re), 0.0)
        } else {
            Complex64(f64::NAN, f64::NAN)
        };
    }
    if re == 0.0 {
        return Complex64(re, libm::tan(im));
    }

    let (sin, cos) = libm::sincos(im);
    let x = re.abs();
    if x >= 350.0 {
        // Form exp(-2x) in two steps to preserve a subnormal imaginary part.
        let decay = libm::exp(-x);
        return Complex64(1.0_f64.copysign(re), ((4.0 * sin * cos) * decay) * decay);
    }

    // Multiply the usual denominator by 2 exp(-2x). Express the result
    // as a sum of squares so a small distance to a pole is not lost.
    let decay = libm::exp(-2.0 * x);
    let delta = libm::expm1(-2.0 * x);
    let denom = delta * delta + (4.0 * decay * cos) * cos;
    let real = -libm::expm1(-4.0 * x) / denom;
    let imag = (4.0 * decay * sin * cos) / denom;
    Complex64(real.copysign(re), imag)
}

fn inverse_cosine(re: f64, im: f64) -> Complex64 {
    let (height, perpendicular) = inverse_ellipse(re, im);
    let angle = if re == 0.0 && im.is_nan() {
        core::f64::consts::FRAC_PI_2
    } else {
        libm::atan2(perpendicular, re)
    };
    Complex64(angle, -height.copysign(im))
}

fn inverse_sine(re: f64, im: f64) -> Complex64 {
    let (height, perpendicular) = inverse_ellipse(re, im);
    let angle = if re == 0.0 && im.is_nan() {
        re
    } else {
        libm::atan2(re, perpendicular)
    };
    Complex64(angle, height.copysign(im))
}

fn inverse_hyperbolic_cosine(re: f64, im: f64) -> Complex64 {
    let (height, perpendicular) = inverse_ellipse(re, im);
    Complex64(height, libm::atan2(perpendicular, re).copysign(im))
}

fn inverse_hyperbolic_sine(re: f64, im: f64) -> Complex64 {
    let Complex64(angle, height) = inverse_sine(-im, re);
    Complex64(height, -angle)
}

// For A = (|z+1| + |z-1|)/2, return acosh(A) and sqrt(A² - re²).
// The second component combines with re in atan2 to recover asin(re/A)
// or acos(re/A) without rounding the ratio to ±1 near the cuts.
fn inverse_ellipse(re: f64, im: f64) -> (f64, f64) {
    const LARGE: f64 = 18_014_398_509_481_984.0; // 2^54
    const TINY: f64 = f64::from_bits(523 << 52); // 2^-500
    let x = re.abs();
    let y = im.abs();
    if !x.is_finite() || !y.is_finite() || x.max(y) >= LARGE {
        return (log_magnitude(x, y) + core::f64::consts::LN_2, y);
    }
    if y < TINY {
        // At this scale the first-order terms suffice. Keep y out of
        // intermediate products to preserve subnormals on either side.
        let distance = libm::sqrt((x - 1.0).abs() * (x + 1.0));
        return if x < 1.0 {
            (y / distance, distance)
        } else if x > 1.0 {
            (libm::acosh(x), (y / distance) * x)
        } else {
            let root = libm::sqrt(y);
            (root, root)
        };
    }

    let plus = x + 1.0;
    let minus = (x - 1.0).abs();
    // Rationalize hypot(u,y)-u to avoid subtracting two nearly equal values.
    let r = libm::hypot(plus, y);
    let s = libm::hypot(minus, y);
    let root_delta = y
        * (core::f64::consts::FRAC_1_SQRT_2
            * libm::hypot(1.0 / libm::sqrt(r + plus), 1.0 / libm::sqrt(s + minus)));
    let delta = root_delta * root_delta;
    let a = x.max(1.0) + delta;
    let a_minus_one = (x - 1.0).max(0.0) + delta;
    let h = libm::log1p(
        a_minus_one + libm::hypot(libm::sqrt((x - 1.0).max(0.0)), root_delta) * libm::sqrt(a + 1.0),
    );
    let perpendicular = libm::hypot(libm::sqrt((1.0 - x).max(0.0)), root_delta) * libm::sqrt(a + x);
    (h, perpendicular)
}

fn inverse_tangent(re: f64, im: f64) -> Complex64 {
    let Complex64(x, y) = inverse_hyperbolic_tangent(-im, re);
    Complex64(y, -x)
}

fn inverse_hyperbolic_tangent(re: f64, im: f64) -> Complex64 {
    let x = re.abs();
    let y = im.abs();
    let half_pi = core::f64::consts::FRAC_PI_2;
    if x.is_infinite() || y.is_infinite() {
        let angle = if y.is_nan() { y } else { half_pi };
        return Complex64(0.0_f64.copysign(re), angle.copysign(im));
    }
    if x.is_nan() || y.is_nan() {
        let real = if x == 0.0 { re } else { f64::NAN };
        return Complex64(real, f64::NAN);
    }
    let largest = x.max(y);
    if largest >= 18_014_398_509_481_984.0 {
        // The real part approaches re / |z|². Scale the squared norm.
        let sx = x / largest;
        let sy = y / largest;
        let real = (sx / (sx * sx + sy * sy)) / largest;
        return Complex64(real.copysign(re), half_pi.copysign(im));
    }

    let signed_distance = 1.0 - x;
    let distance = libm::hypot(signed_distance, y);
    let real = if distance < 0.5 {
        // Squaring a subnormal distance next to the pole may give zero.
        0.5 * (libm::log(libm::hypot(1.0 + x, y)) - libm::log(distance))
    } else {
        0.25 * libm::log1p((4.0 * x) / (distance * distance))
    };
    let angle = 0.5 * libm::atan2(2.0 * y, signed_distance * (1.0 + x) - y * y);
    Complex64(real.copysign(re), angle.copysign(im))
}

fn power(re: f64, im: f64, exponent_re: f64, exponent_im: f64) -> Complex64 {
    if exponent_im == 0.0 {
        if exponent_re == 0.0 {
            return Complex64(1.0, 0.0);
        }
        if exponent_re == 1.0 {
            return Complex64(re, im);
        }
        if exponent_re == 0.5 {
            return principal_root(re, im);
        }
        if im == 0.0 && !re.is_nan() {
            if !re.is_sign_negative() {
                let zero = if exponent_re.is_sign_negative() {
                    -im
                } else {
                    im
                };
                return Complex64(libm::pow(re, exponent_re), zero);
            }
            if exponent_re.is_finite() {
                // On either side of the negative real ray, the phase is ±π
                // times the exponent. Reduce before multiplying by π.
                let turns = if im.is_sign_negative() {
                    -exponent_re
                } else {
                    exponent_re
                };
                let (sin, cos) = sincos_pi(turns);
                let magnitude = libm::pow(-re, exponent_re);
                if magnitude.is_infinite() && re.is_finite() && re != 0.0 {
                    return exponential_components(libm::log(-re) * exponent_re, cos, sin);
                }
                let component = |value| {
                    if value == 0.0 {
                        value
                    } else {
                        magnitude * value
                    }
                };
                return Complex64(component(cos), component(sin));
            }
        }
    }
    if re == 1.0 && im == 0.0 {
        return Complex64(1.0, 0.0);
    }
    if re == 0.0 && im == 0.0 && exponent_re > 0.0 && exponent_im.is_finite() {
        return Complex64(0.0, 0.0);
    }

    let radius_log = log_magnitude(re, im);
    let angle = libm::atan2(im, re);
    if !radius_log.is_finite()
        || !angle.is_finite()
        || !exponent_re.is_finite()
        || !exponent_im.is_finite()
    {
        if exponent_im == 0.0 {
            return exponential(exponent_re * radius_log, exponent_re * angle);
        }
        return exponential(
            exponent_re * radius_log - exponent_im * angle,
            exponent_re * angle + exponent_im * radius_log,
        );
    }

    // log(|z|) is bounded by the binary64 exponent range. Scaling an
    // extreme exponent by 2^-10 keeps both products and their sums finite.
    let large = exponent_re.abs().max(exponent_im.abs()) >= f64::from_bits(2036_u64 << 52);
    let shift = if large { 10 } else { 0 };
    let a = libm::scalbn(exponent_re, -shift);
    let b = libm::scalbn(exponent_im, -shift);
    let (hi, lo) = sum_products(a, radius_log, -b, angle);
    let real = libm::scalbn(hi + lo, shift);
    // Phases on the two nonzero-angle axes are exact multiples of π/2.
    // Reduce a real exponent there before doing any floating-point products.
    let axis_turns = if im == 0.0 && re < 0.0 {
        Some(exponent_re)
    } else if re == 0.0 && im != 0.0 {
        Some(0.5 * libm::fmod(exponent_re, 4.0))
    } else {
        None
    };
    let phase_a = if axis_turns.is_some() { 0.0 } else { a };
    let (hi, lo) = sum_products(phase_a, angle, b, radius_log);

    // Reduce both parts of the phase separately to retain the low word
    // even when one ulp of the high word is larger than a turn.
    let upper = libm::scalbn(hi, shift);
    let (phase, correction, doublings) = if upper.is_finite() {
        (upper, libm::scalbn(lo, shift), 0)
    } else {
        (hi, lo, shift)
    };
    let (mut sin, mut cos) = libm::sincos(phase);
    if correction != 0.0 {
        (sin, cos) = rotate_phase((sin, cos), libm::sincos(correction));
    }
    for _ in 0..doublings {
        (sin, cos) = (2.0 * sin * cos, (cos - sin) * (cos + sin));
    }
    if let Some(turns) = axis_turns {
        let turns = if im.is_sign_negative() { -turns } else { turns };
        (sin, cos) = rotate_phase((sin, cos), sincos_pi(turns));
    }
    exponential_components(real, cos, sin)
}

fn rotate_phase((sin, cos): (f64, f64), (s, c): (f64, f64)) -> (f64, f64) {
    (sin * c + cos * s, cos * c - sin * s)
}

fn sum_products(a: f64, b: f64, c: f64, d: f64) -> (f64, f64) {
    let first = a * b;
    let second = c * d;
    let sum = first + second;
    let tail = sum - first;
    let roundoff = (first - (sum - tail)) + (second - tail);
    (
        sum,
        (libm::fma(a, b, -first) + libm::fma(c, d, -second)) + roundoff,
    )
}

fn sincos_pi(value: f64) -> (f64, f64) {
    let reduced = libm::fmod(value, 2.0);
    let quadrant = libm::round(2.0 * reduced) as i32;
    let residual = reduced - 0.5 * f64::from(quadrant);
    let (sin, cos) = libm::sincos(residual * core::f64::consts::PI);
    let (sin, cos) = match quadrant.rem_euclid(4) {
        0 => (sin, cos),
        1 => (cos, -sin),
        2 => (-sin, -cos),
        _ => (-cos, sin),
    };
    // A point approaching the negative ray has |arg(z)| approaching π
    // from below. Preserve that side when a component vanishes exactly.
    if sin == 0.0 {
        (0.0_f64.copysign(-value * cos), cos)
    } else if cos == 0.0 {
        (sin, 0.0_f64.copysign(value * sin))
    } else {
        (sin, cos)
    }
}
