//! Decimal values with an arbitrary-length signed coefficient.
use super::alloc::{vec::Vec, string::String};
use core::cmp::Ordering;
use dcpu32_user::config::BC_SCALE_MAX;
use num_bigint::{BigInt, Sign};

use super::Error;

mod math;

const DIGITS: &[u8] = b"0123456789ABCDEF";
const MAX_BITS: u64 = 256 * 1024;

#[derive(Clone, Debug)]
pub(super) struct Number {
    coefficient: BigInt,
    pub scale: u32,
}

impl Number {
    pub fn integer(value: u32) -> Self {
        Self { coefficient: value.into(), scale: 0 }
    }

    fn checked(coefficient: BigInt, scale: u32) -> Result<Self, Error> {
        if coefficient.bits() > MAX_BITS || u64::from(scale) * 4 > MAX_BITS {
            return Err(Error::Limit);
        }
        Ok(Self { coefficient, scale })
    }

    pub fn parse(token: &[u8], radix: u32) -> Result<Self, Error> {
        let point = token.iter().position(|&b| b == b'.').unwrap_or(token.len());
        let scale = token.len().saturating_sub(point + 1);
        if scale > BC_SCALE_MAX as usize || token.len() > MAX_BITS as usize / 4 {
            return Err(Error::Limit);
        }
        if token[point.saturating_add(1).min(token.len())..].contains(&b'.') {
            return Err(Error::Digit);
        }
        let digits: Vec<_> = token.iter().copied().filter(|&b| b != b'.').collect();
        let coefficient = BigInt::parse_bytes(&digits, radix).ok_or(Error::Digit)?;
        let scale = scale as u32;
        if radix == 10 || scale == 0 {
            return Self::checked(coefficient, scale);
        }
        Self::checked(coefficient * ten(scale) / BigInt::from(radix).pow(scale), scale)
    }

    fn coefficient_at(&self, scale: u32) -> BigInt {
        match scale.cmp(&self.scale) {
            Ordering::Less => &self.coefficient / ten(self.scale - scale),
            Ordering::Equal => self.coefficient.clone(),
            Ordering::Greater => &self.coefficient * ten(scale - self.scale),
        }
    }

    pub fn compare(&self, rhs: &Self) -> Ordering {
        let scale = self.scale.max(rhs.scale);
        self.coefficient_at(scale).cmp(&rhs.coefficient_at(scale))
    }

    pub fn unsigned_integer(&self) -> Result<u32, Error> {
        u32::try_from(self.coefficient_at(0)).map_err(|_| Error::Range)
    }

    pub fn is_nonzero(&self) -> bool {
        self.coefficient.sign() != Sign::NoSign
    }

    pub fn negate(mut self) -> Self {
        self.coefficient = -self.coefficient;
        self
    }

    pub fn calculate(self, op: u8, rhs: Self, scale: u32) -> Result<Self, Error> {
        match op {
            b'+' | b'-' => {
                let result_scale = self.scale.max(rhs.scale);
                let a = self.coefficient_at(result_scale);
                let b = rhs.coefficient_at(result_scale);
                Self::checked(if op == b'+' { a + b } else { a - b }, result_scale)
            }
            b'*' => {
                let exact_scale = self.scale + rhs.scale;
                let result_scale = exact_scale.min(scale.max(self.scale).max(rhs.scale));
                let coefficient = self.coefficient * rhs.coefficient;
                Self::checked(coefficient / ten(exact_scale - result_scale), result_scale)
            }
            b'/' => self.divide(&rhs, scale),
            b'%' => {
                let quotient = self.divide(&rhs, scale)?;
                let product_scale = scale + rhs.scale;
                let result_scale = self.scale.max(product_scale);
                let product = quotient.coefficient * rhs.coefficient * ten(result_scale - product_scale);
                Self::checked(self.coefficient_at(result_scale) - product, result_scale)
            }
            b'^' => self.power(rhs, scale),
            _ => Err(Error::Syntax),
        }
    }

    fn divide(&self, rhs: &Self, scale: u32) -> Result<Self, Error> {
        if rhs.coefficient.sign() == Sign::NoSign {
            return Err(Error::DivideByZero);
        }
        let result_scale = scale + rhs.scale;
        let coefficient = if result_scale >= self.scale {
            self.coefficient_at(result_scale) / &rhs.coefficient
        } else {
            &self.coefficient / (&rhs.coefficient * ten(self.scale - result_scale))
        };
        Self::checked(coefficient, scale)
    }

    fn power(self, rhs: Self, scale: u32) -> Result<Self, Error> {
        let exponent = rhs.coefficient_at(0);
        if rhs.coefficient != &exponent * ten(rhs.scale) {
            return Err(Error::Range);
        }
        let count = u32::try_from(exponent.magnitude()).map_err(|_| Error::Limit)?;
        let result_scale = self.scale.checked_mul(count).ok_or(Error::Limit)?;
        if self.coefficient.bits().saturating_mul(u64::from(count)) > MAX_BITS
            || u64::from(result_scale) * 4 > MAX_BITS
        {
            return Err(Error::Limit);
        }
        let exact = Self { coefficient: self.coefficient.pow(count), scale: result_scale };
        if exponent.sign() == Sign::Minus {
            return Self::integer(1).divide(&exact, scale);
        }
        let scale = result_scale.min(scale.max(self.scale));
        Self::checked(exact.coefficient_at(scale), scale)
    }

    pub fn sqrt(&self, scale: u32) -> Result<Self, Error> {
        if self.coefficient.sign() == Sign::Minus {
            return Err(Error::Range);
        }
        let scale = scale.max(self.scale);
        Self::checked(self.coefficient_at(scale * 2).sqrt(), scale)
    }

    pub fn length(&self) -> u32 {
        (self.coefficient.magnitude().to_str_radix(10).len() as u32).max(self.scale)
    }

    pub fn format(&self, base: u32) -> String {
        let mut output = String::new();
        match self.coefficient.sign() {
            Sign::NoSign => return String::from("0"),
            Sign::Minus => output.push('-'),
            Sign::Plus => (),
        }
        let magnitude = self.coefficient.magnitude();
        if base == 10 {
            let digits = magnitude.to_str_radix(10);
            let scale = self.scale as usize;
            if scale == 0 {
                output.push_str(&digits);
            } else if let Some(point) = digits.len().checked_sub(scale) {
                output.push_str(&digits[..point]);
                output.push('.');
                output.push_str(&digits[point..]);
            } else {
                output.push('.');
                output.extend(core::iter::repeat_n('0', scale - digits.len()));
                output.push_str(&digits);
            }
            return output;
        }

        let denominator = ten(self.scale).into_parts().1;
        let mut whole = magnitude / &denominator;
        let mut digits = Vec::new();
        while whole.bits() != 0 {
            digits.push(u32::try_from(&whole % base).expect("digit less than radix"));
            whole /= base;
        }
        for digit in digits.into_iter().rev() {
            append_digit(&mut output, digit, base, false);
        }
        if self.scale != 0 {
            output.push('.');
            let mut fraction = magnitude % &denominator;
            let mut precision = num_bigint::BigUint::from(1u8);
            let mut first = true;
            while precision < denominator {
                fraction *= base;
                let digit = u32::try_from(&fraction / &denominator).expect("digit less than radix");
                append_digit(&mut output, digit, base, first);
                first = false;
                fraction %= &denominator;
                precision *= base;
            }
        }
        output
    }
}

fn ten(scale: u32) -> BigInt {
    BigInt::from(10u8).pow(scale)
}

fn append_digit(output: &mut String, digit: u32, base: u32, first_fraction: bool) {
    if base <= 16 {
        output.push(char::from(DIGITS[digit as usize]));
    } else {
        use core::fmt::Write;
        if !first_fraction {
            output.push(' ');
        }
        let width = (base - 1).ilog10() as usize + 1;
        write!(output, "{digit:0width$}").expect("String formatting is infallible");
    }
}
