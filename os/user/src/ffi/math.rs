//! The DCPU-32 long double ABI is binary64. Reuse the linked binary64 routines.

mod bessel;
mod complex;
mod exponent;
mod exponential;
mod hyperbolic;
mod power;
mod rounding;
mod special;
mod trigonometry;
unsafe extern "C" {
    fn fabs(x: f64) -> f64;
    fn copysign(x: f64, y: f64) -> f64;
    fn fmin(x: f64, y: f64) -> f64;
    fn fmax(x: f64, y: f64) -> f64;
    fn ceil(x: f64) -> f64;
    fn floor(x: f64) -> f64;
    fn truncf(x: f32) -> f32;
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

macro_rules! split_fraction {
    ($name:ident, $float:ty, $truncate:ident) => {
        /// # Safety
        /// integral must point to an aligned, writable value of the result type.
        #[no_mangle]
        pub unsafe extern "C" fn $name(x: $float, integral: *mut $float) -> $float {
            let whole = unsafe { $truncate(x) };
            unsafe { integral.write(whole) };
            if x == whole {
                // Includes infinities: subtracting equal infinities would produce NaN.
                (0.0 as $float).copysign(x)
            } else {
                x - whole
            }
        }
    };
}

split_fraction!(modf, f64, trunc);
split_fraction!(modff, f32, truncf);

/// # Safety
/// integral must point to an aligned, writable guest long double (binary64).
#[no_mangle]
pub unsafe extern "C" fn modfl(x: f64, integral: *mut f64) -> f64 {
    unsafe { modf(x, integral) }
}

/// # Safety
/// exponent must point to a writable C int.
#[no_mangle]
pub unsafe extern "C" fn frexp(x: f64, exponent: *mut i32) -> f64 {
    let bits = x.to_bits();
    let fraction_mask = (1u64 << 52) - 1;
    let fraction = bits & fraction_mask;
    let biased = ((bits >> 52) & 0x7ff) as i32;
    let (result, power) = if biased == 0x7ff || (biased == 0 && fraction == 0) {
        (x, 0)
    } else {
        let (mantissa, power) = if biased == 0 {
            // Move the highest set fraction bit into the implicit leading-one position.
            let shift = fraction.leading_zeros() - 11;
            ((fraction << shift) & fraction_mask, -1021 - shift as i32)
        } else {
            (fraction, biased - 1022)
        };
        let sign = bits & (1u64 << 63);
        (f64::from_bits(sign | (1022u64 << 52) | mantissa), power)
    };
    unsafe { exponent.write(power) };
    result
}

/// # Safety
/// exponent must point to a writable C int.
#[no_mangle]
pub unsafe extern "C" fn frexpf(x: f32, exponent: *mut i32) -> f32 {
    // Every binary32 value and its normalized significand fit exactly in binary64.
    unsafe { frexp(f64::from(x), exponent) as f32 }
}

/// # Safety
/// exponent must point to a writable C int.
#[no_mangle]
pub unsafe extern "C" fn frexpl(x: f64, exponent: *mut i32) -> f64 {
    unsafe { frexp(x, exponent) }
}

// Shift the exponent in integer space so a subnormal result is rounded once
// in its destination format. The boolean reports a range error.
fn scale_binary(bits: u64, power: i32, fraction_bits: u32, exponent_mask: u64) -> (u64, bool) {
    let fraction_limit = 1u64 << fraction_bits;
    let sign = bits & !((exponent_mask << fraction_bits) | (fraction_limit - 1));
    let exponent = (bits >> fraction_bits) & exponent_mask;
    let fraction = bits & (fraction_limit - 1);
    if exponent == exponent_mask || bits == sign || power == 0 {
        return (bits, false);
    }

    let (significand, exponent) = if exponent == 0 {
        let highest_bit = u64::BITS - 1 - fraction.leading_zeros();
        let shift = fraction_bits - highest_bit;
        (fraction << shift, 1 - shift as i32)
    } else {
        (fraction_limit | fraction, exponent as i32)
    };
    let exponent = exponent.saturating_add(power);
    if exponent >= exponent_mask as i32 {
        return (sign | (exponent_mask << fraction_bits), true);
    }
    if exponent > 0 {
        return (sign | (exponent as u64) << fraction_bits | (significand - fraction_limit), false);
    }
    if exponent < -(fraction_bits as i32) {
        return (sign, true);
    }

    let shift = (1 - exponent) as u32;
    let mantissa = significand >> shift;
    let halfway = 1u64 << (shift - 1);
    let discarded = significand & ((1u64 << shift) - 1);
    let round_up = discarded > halfway || (discarded == halfway && mantissa & 1 != 0);
    let rounded = mantissa + u64::from(round_up);
    (sign | rounded, discarded != 0 && rounded < fraction_limit)
}

macro_rules! scale_functions {
    ($float:ty, $fraction:expr, $exp_mask:expr, $ldexp:ident, $scalbn:ident, $scalbln:ident) => {
        #[no_mangle]
        pub extern "C" fn $scalbn(value: $float, power: i32) -> $float {
            let (bits, range_error) = scale_binary(u64::from(value.to_bits()), power, $fraction, $exp_mask);
            if range_error {
                super::failure(crate::ERANGE as i32);
            }
            <$float>::from_bits(bits as _)
        }

        #[no_mangle]
        pub extern "C" fn $ldexp(value: $float, power: i32) -> $float {
            $scalbn(value, power)
        }

        #[no_mangle]
        pub extern "C" fn $scalbln(value: $float, power: i32) -> $float {
            // C long, like int, has 32 bits on DCPU-32.
            $scalbn(value, power)
        }
    };
}

scale_functions!(f32, 23, 0xff, ldexpf, scalbnf, scalblnf);
scale_functions!(f64, 52, 0x7ff, ldexp, scalbn, scalbln);
scale_functions!(f64, 52, 0x7ff, ldexpl, scalbnl, scalblnl);

macro_rules! next_functions {
    ($float:ty, $after:ident, $toward:ident) => {
        #[no_mangle]
        pub extern "C" fn $after(x: $float, y: $float) -> $float {
            $toward(x, f64::from(y))
        }

        #[no_mangle]
        pub extern "C" fn $toward(x: $float, y: f64) -> $float {
            use core::cmp::Ordering::*;
            // long double has binary64 precision, even when x is binary32.
            let next = match f64::from(x).partial_cmp(&y) {
                Some(Less) => x.next_up(),
                Some(Greater) => x.next_down(),
                Some(Equal) => return y as $float,
                None => return <$float>::NAN,
            };
            if next.is_subnormal() || next == 0.0 || (next.is_infinite() && x.is_finite()) {
                super::failure(crate::ERANGE as i32);
            }
            next
        }
    };
}

next_functions!(f32, nextafterf, nexttowardf);
next_functions!(f64, nextafter, nexttoward);
next_functions!(f64, nextafterl, nexttowardl);

// Normalize a positive finite binary64 magnitude into an integer significand
// and its corresponding power of two.
fn integer_significand(value: f64) -> (u64, i32) {
    let fraction_limit = 1u64 << 52;
    let bits = value.to_bits();
    let fraction = bits & (fraction_limit - 1);
    let exponent = (bits >> 52) as i32;
    if exponent == 0 {
        let shift = fraction.leading_zeros() - 11;
        (fraction << shift, -1074 - shift as i32)
    } else {
        (fraction_limit | fraction, exponent - 1075)
    }
}

fn divide_remainder(x: f64, y: f64, nearest: bool) -> (f64, i32) {
    if x.is_nan() || y.is_nan() {
        return (f64::NAN, 0);
    }
    if x.is_infinite() || y == 0.0 {
        super::failure(crate::EDOM as i32);
        return (f64::NAN, 0);
    }
    if x == 0.0 || y.is_infinite() {
        return (x, 0);
    }

    let (mut remainder, x_power) = integer_significand(x.abs());
    let (mut divisor, y_power) = integer_significand(y.abs());
    let mut quotient = 0u32;
    let power = if x_power >= y_power {
        // After subtracting a quotient bit, remainder < divisor. The next
        // shift can therefore be handled with another single subtraction.
        for shift in (0..=x_power - y_power).rev() {
            quotient = (quotient << 1) & 7;
            if remainder >= divisor {
                remainder -= divisor;
                quotient |= 1;
            }
            if shift != 0 {
                remainder <<= 1;
            }
        }
        y_power
    } else {
        if !nearest || x_power < y_power - 1 {
            return (x, 0);
        }
        // Only a one-bit exponent difference can round a quotient below 1 up.
        divisor <<= 1;
        x_power
    };

    let twice_remainder = remainder << 1;
    let round_up = nearest
        && (twice_remainder > divisor || (twice_remainder == divisor && quotient & 1 != 0));
    if round_up {
        remainder = divisor - remainder;
        quotient = (quotient + 1) & 7;
    }

    // The integer residue and the scaled result are both exactly representable.
    let bits = scale_binary((remainder as f64).to_bits(), power, 52, 0x7ff).0;
    let negative = x.is_sign_negative() ^ round_up;
    let sign = u64::from(negative) << 63;
    let signed_quotient = if x.is_sign_negative() == y.is_sign_negative() {
        quotient as i32
    } else {
        -(quotient as i32)
    };
    (f64::from_bits(bits | sign), signed_quotient)
}

macro_rules! remainder_functions {
    ($float:ty, $fmod:ident, $remainder:ident, $remquo:ident) => {
        #[no_mangle]
        pub extern "C" fn $fmod(x: $float, y: $float) -> $float {
            divide_remainder(f64::from(x), f64::from(y), false).0 as $float
        }

        #[no_mangle]
        pub extern "C" fn $remainder(x: $float, y: $float) -> $float {
            divide_remainder(f64::from(x), f64::from(y), true).0 as $float
        }

        /// # Safety
        /// quotient must point to a writable, aligned C int.
        #[no_mangle]
        pub unsafe extern "C" fn $remquo(x: $float, y: $float, quotient: *mut i32) -> $float {
            let (remainder, low_bits) = divide_remainder(f64::from(x), f64::from(y), true);
            unsafe { quotient.write(low_bits) };
            remainder as $float
        }
    };
}

remainder_functions!(f32, fmodf, remainderf, remquof);
remainder_functions!(f64, fmod, remainder, remquo);
remainder_functions!(f64, fmodl, remainderl, remquol);

// Call the Rust implementations in the pinned guest sysroot directly. Calling
// their weak C entry points here would recurse into our public libc symbols.
extern crate compiler_builtins;
use compiler_builtins::math::full_availability as builtins;

macro_rules! sqrt_fma_functions {
    ($float:ty, $sqrt:ident, $fma:ident) => {
        #[no_mangle]
        pub extern "C" fn $sqrt(x: $float) -> $float {
            if x < 0.0 {
                super::failure(crate::EDOM as i32);
                return <$float>::NAN;
            }
            builtins::$sqrt(x)
        }

        #[no_mangle]
        pub extern "C" fn $fma(x: $float, y: $float, z: $float) -> $float {
            if x.is_nan() || y.is_nan() || z.is_nan() {
                return <$float>::NAN;
            }

            let infinite_product = x.is_infinite() || y.is_infinite();
            let negative_product = x.is_sign_negative() ^ y.is_sign_negative();
            if infinite_product
                && (x == 0.0 || y == 0.0 || (z.is_infinite() && z.is_sign_negative() != negative_product))
            {
                super::failure(crate::EDOM as i32);
                return <$float>::NAN;
            }

            let value = builtins::$fma(x, y, z);
            if value.is_infinite() && !infinite_product && z.is_finite() {
                super::failure(crate::ERANGE as i32);
            }
            value
        }
    };
}

sqrt_fma_functions!(f32, sqrtf, fmaf);
sqrt_fma_functions!(f64, sqrt, fma);

#[no_mangle]
pub extern "C" fn sqrtl(x: f64) -> f64 {
    sqrt(x)
}

#[no_mangle]
pub extern "C" fn fmal(x: f64, y: f64, z: f64) -> f64 {
    fma(x, y, z)
}

macro_rules! positive_difference {
    ($float:ty, $fdim:ident) => {
        #[no_mangle]
        pub extern "C" fn $fdim(x: $float, y: $float) -> $float {
            let result = builtins::$fdim(x, y);
            if result.is_infinite() && x.is_finite() && y.is_finite() {
                super::failure(crate::ERANGE as i32);
            }
            result
        }
    };
}

positive_difference!(f32, fdimf);
positive_difference!(f64, fdim);

#[no_mangle]
pub extern "C" fn fdiml(x: f64, y: f64) -> f64 {
    fdim(x, y)
}
