//! Fixed-point decimal series for the POSIX bc math library.
use super::{BigInt, Error, Number, Sign, ten};

const GUARD_DIGITS: u32 = 16;
const MAX_WORK_SCALE: u32 = 12288;
const MAX_ORDER: u32 = 4096;

impl Number {
    pub(in crate::bc) fn math(&self, name: u8, scale: u32) -> Result<Self, Error> {
        let negative = self.coefficient.sign() == Sign::Minus;
        let mut work_scale = scale + GUARD_DIGITS;
        match name {
            b's' | b'c' => {
                // A large quotient amplifies error in the value of pi used for reduction.
                work_scale += self.length().saturating_sub(self.scale);
                if name == b'c' {
                    work_scale = work_scale.max(self.scale * 2 + GUARD_DIGITS);
                }
            }
            b'e' if !negative => {
                // log10(exp(x)) is less than x/2 for positive x.
                work_scale += self.unsigned_integer().map_err(|_| Error::Limit)? / 2;
            }
            b'e' => {
                if self.compare(&Self::integer(3 * (scale + 1)).negate()).is_lt() {
                    return Self::checked(0.into(), scale);
                }
                work_scale = work_scale.max(self.scale + GUARD_DIGITS);
            }
            b'l' if self.coefficient.sign() != Sign::Plus => return Err(Error::Range),
            _ => (),
        }
        let work = Fixed::new(work_scale)?;
        let result = if name == b'l' {
            let digits = self.coefficient.to_str_radix(10).len() as u32 - 1;
            let exponent = i64::from(digits) - i64::from(self.scale);
            let normalized = if digits <= work_scale {
                &self.coefficient * ten(work_scale - digits)
            } else {
                &self.coefficient / ten(digits - work_scale)
            };
            let mut result = work.log_near_one(normalized);
            if exponent != 0 {
                result += work.log_near_one(&work.one * 10u32) * exponent;
            }
            result
        } else {
            let x = self.coefficient_at(work_scale);
            match name {
                b's' | b'c' => work.trig(x, name == b'c'),
                b'a' => work.atan(x),
                b'e' => work.exp(x),
                _ => return Err(Error::Function),
            }
        };
        Self::checked(result / ten(work_scale - scale), scale)
    }

    pub(in crate::bc) fn bessel(&self, order: &Self, scale: u32) -> Result<Self, Error> {
        let order = order.coefficient_at(0);
        let n = u32::try_from(order.magnitude()).map_err(|_| Error::Limit)?;
        if n > MAX_ORDER {
            return Err(Error::Limit);
        }
        let magnitude = self.clone();
        let magnitude = if self.coefficient.sign() == Sign::Minus { magnitude.negate() } else { magnitude };
        let integer = magnitude.unsigned_integer().map_err(|_| Error::Limit)?;
        // The sum of the magnitudes of the terms is bounded by exp(|x|).
        let work_scale = (scale + integer / 2).max(self.scale * 2) + GUARD_DIGITS;
        let work = Fixed::new(work_scale)?;
        let half_x = magnitude.coefficient_at(work_scale) / 2u32;
        let square = work.multiply(&half_x, &half_x);
        let mut term = work.one.clone();
        for k in 1..=n {
            term = work.multiply(&term, &half_x) / k;
        }
        // DLMF 10.2.2, using the ratio between successive terms.
        let mut result = work.series(term, |k, term| {
            -work.multiply(term, &square) / (u64::from(k) * u64::from(n + k))
        });
        if n % 2 == 1 && ((order.sign() == Sign::Minus) != (self.coefficient.sign() == Sign::Minus)) {
            result = -result;
        }
        Self::checked(result / ten(work_scale - scale), scale)
    }
}

struct Fixed {
    one: BigInt,
}

impl Fixed {
    fn new(scale: u32) -> Result<Self, Error> {
        if scale > MAX_WORK_SCALE {
            return Err(Error::Limit);
        }
        Ok(Self { one: ten(scale) })
    }

    fn multiply(&self, a: &BigInt, b: &BigInt) -> BigInt {
        a * b / &self.one
    }

    fn divide(&self, a: &BigInt, b: &BigInt) -> BigInt {
        a * &self.one / b
    }

    fn series(&self, mut term: BigInt, mut next: impl FnMut(u32, &BigInt) -> BigInt) -> BigInt {
        let mut sum = term.clone();
        for k in 1.. {
            term = next(k, &term);
            if term.sign() == Sign::NoSign {
                break;
            }
            sum += &term;
        }
        sum
    }

    fn atan_series(&self, x: BigInt) -> BigInt {
        let square = self.multiply(&x, &x);
        let mut power = x.clone();
        self.series(x, |k, _| {
            power = -self.multiply(&power, &square);
            &power / (2 * k + 1)
        })
    }

    fn pi(&self) -> BigInt {
        16u32 * self.atan_series(&self.one / 5u32) - 4u32 * self.atan_series(&self.one / 239u32)
    }

    fn atan(&self, x: BigInt) -> BigInt {
        let negative = x.sign() == Sign::Minus;
        let x = if negative { -x } else { x };
        let invert = x > self.one;
        let x = if invert { self.divide(&self.one, &x) } else { x };
        let root = ((&self.one + self.multiply(&x, &x)) * &self.one).sqrt();
        let mut result = 2u32 * self.atan_series(self.divide(&x, &(&self.one + root)));
        if invert {
            result = self.pi() / 2u32 - result;
        }
        if negative { -result } else { result }
    }

    fn trig(&self, mut x: BigInt, cosine: bool) -> BigInt {
        if x.magnitude() > self.one.magnitude() {
            let pi = self.pi();
            let period = &pi * 2u32;
            x %= &period;
            if x > pi {
                x -= &period;
            } else if x < -pi {
                x += &period;
            }
        }
        let square = self.multiply(&x, &x);
        let first = if cosine { self.one.clone() } else { x };
        self.series(first, |k, term| {
            let degree = 2 * u64::from(k) + u64::from(!cosine);
            -self.multiply(term, &square) / (degree * (degree - 1))
        })
    }

    fn exp(&self, x: BigInt) -> BigInt {
        let inverse = x.sign() == Sign::Minus;
        let mut x = if inverse { -x } else { x };
        let mut squares = 0;
        while x > &self.one / 2u32 {
            x /= 2u32;
            squares += 1;
        }
        let mut result = self.series(self.one.clone(), |k, term| self.multiply(term, &x) / k);
        for _ in 0..squares {
            result = self.multiply(&result, &result);
        }
        if inverse { self.divide(&self.one, &result) } else { result }
    }

    fn log_near_one(&self, mut x: BigInt) -> BigInt {
        // Four roots put the normalized decimal significand in [1, 10^(1/16)].
        for _ in 0..4 {
            x = (x * &self.one).sqrt();
        }
        let z = self.divide(&(&x - &self.one), &(x + &self.one));
        let square = self.multiply(&z, &z);
        let mut power = z.clone();
        32u32 * self.series(z, |k, _| {
            power = self.multiply(&power, &square);
            &power / (2 * k + 1)
        })
    }
}
