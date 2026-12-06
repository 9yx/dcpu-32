//! POSIX expr evaluation in the C locale. The caller supplies BRE matching.

use core::{cmp::Ordering, ops::Range};
use dcpu32_user::config::EXPR_NEST_MAX;

use crate::test_expression::integer_order;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Syntax,
    NonInteger,
    DivisionByZero,
    Overflow,
    InvalidPattern,
    Resource,
}

pub enum Match {
    Length(usize),
    Capture(Option<Range<usize>>),
}

#[derive(Debug)]
pub enum Value<'a> {
    Argument(&'a [u8]),
    Decimal { bytes: [u8; 20], start: usize, end: usize },
}

impl Value<'_> {
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Argument(bytes) => bytes,
            Self::Decimal { bytes, start, end } => &bytes[*start..*end],
        }
    }

    pub fn is_true(&self) -> bool {
        let bytes = self.bytes();
        !bytes.is_empty()
            && !digits(bytes).is_some_and(|digits| digits.iter().all(|&digit| digit == b'0'))
    }

    fn number(number: i64) -> Self {
        let mut bytes = [0; 20];
        let end = bytes.len();
        let mut start = end;
        let mut magnitude = number.unsigned_abs();
        loop {
            start -= 1;
            bytes[start] = b'0' + (magnitude % 10) as u8;
            magnitude /= 10;
            if magnitude == 0 {
                break;
            }
        }
        if number < 0 {
            start -= 1;
            bytes[start] = b'-';
        }
        Self::Decimal { bytes, start, end }
    }

    fn capture(self, range: Option<Range<usize>>) -> Result<Self, Error> {
        let Some(range) = range else {
            return Ok(Self::Argument(b""));
        };
        if self.bytes().get(range.clone()).is_none() {
            return Err(Error::Resource);
        }
        Ok(match self {
            Self::Argument(bytes) => Self::Argument(&bytes[range]),
            Self::Decimal { bytes, start, .. } => Self::Decimal {
                bytes,
                start: start + range.start,
                end: start + range.end,
            },
        })
    }

    fn arithmetic_operand(&self) -> Result<i64, Error> {
        let bytes = self.bytes();
        digits(bytes).ok_or(Error::NonInteger)?;
        core::str::from_utf8(bytes)
            .map_err(|_| Error::NonInteger)?
            .parse()
            .map_err(|_| Error::Overflow)
    }
}

fn digits(bytes: &[u8]) -> Option<&[u8]> {
    let digits = bytes.strip_prefix(b"-").unwrap_or(bytes);
    (!digits.is_empty() && digits.iter().all(u8::is_ascii_digit)).then_some(digits)
}

#[derive(Clone, Copy)]
enum Operator {
    Or,
    And,
    Compare(Ordering, bool),
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Regex,
}

impl Operator {
    fn parse(token: &[u8]) -> Option<(Self, u8)> {
        use Ordering::{Equal, Greater, Less};
        Some(match token {
            b"|" => (Self::Or, 1),
            b"&" => (Self::And, 2),
            b"=" => (Self::Compare(Equal, true), 3),
            b"!=" => (Self::Compare(Equal, false), 3),
            b"<" => (Self::Compare(Less, true), 3),
            b">=" => (Self::Compare(Less, false), 3),
            b">" => (Self::Compare(Greater, true), 3),
            b"<=" => (Self::Compare(Greater, false), 3),
            b"+" => (Self::Add, 4),
            b"-" => (Self::Subtract, 4),
            b"*" => (Self::Multiply, 5),
            b"/" => (Self::Divide, 5),
            b"%" => (Self::Remainder, 5),
            b":" => (Self::Regex, 6),
            _ => return None,
        })
    }

    fn skips_right(self, left: &Value<'_>) -> bool {
        match self {
            Self::Or => left.is_true(),
            Self::And => !left.is_true(),
            _ => false,
        }
    }

    fn apply<'a>(
        self,
        left: Value<'a>,
        right: Value<'a>,
        compare: &impl Fn(&[u8], &[u8]) -> Ordering,
        regex: &mut impl FnMut(&[u8], &[u8]) -> Result<Match, Error>,
    ) -> Result<Value<'a>, Error> {
        Ok(match self {
            Self::Or if left.is_true() => left,
            Self::Or if right.bytes().is_empty() => Value::number(0),
            Self::Or => right,
            Self::And if left.is_true() && right.is_true() => left,
            Self::And => Value::number(0),
            Self::Compare(expected, positive) => {
                let (left, right) = (left.bytes(), right.bytes());
                let order = if digits(left).is_some() && digits(right).is_some() {
                    integer_order(left, right).unwrap_or_else(|| left.cmp(right))
                } else {
                    compare(left, right)
                };
                Value::number(i64::from((order == expected) == positive))
            }
            Self::Regex => match regex(left.bytes(), right.bytes())? {
                Match::Length(length) => {
                    Value::number(i64::try_from(length).map_err(|_| Error::Overflow)?)
                }
                Match::Capture(range) => left.capture(range)?,
            },
            _ => {
                let (left, right) = (left.arithmetic_operand()?, right.arithmetic_operand()?);
                Value::number(self.arithmetic(left, right)?)
            }
        })
    }

    fn arithmetic(self, left: i64, right: i64) -> Result<i64, Error> {
        match self {
            Self::Add => left.checked_add(right),
            Self::Subtract => left.checked_sub(right),
            Self::Multiply => left.checked_mul(right),
            Self::Divide | Self::Remainder if right == 0 => return Err(Error::DivisionByZero),
            Self::Divide => left.checked_div(right),
            Self::Remainder => Some(left.wrapping_rem(right)),
            _ => return Err(Error::Syntax),
        }
        .ok_or(Error::Overflow)
    }
}

pub fn evaluate<'a>(
    mut arguments: &[&'a [u8]],
    compare: impl Fn(&[u8], &[u8]) -> Ordering,
    mut regex: impl FnMut(&[u8], &[u8]) -> Result<Match, Error>,
) -> Result<Value<'a>, Error> {
    let value = expression(&mut arguments, 1, 0, true, &compare, &mut regex)?;
    if !arguments.is_empty() {
        return Err(Error::Syntax);
    }
    Ok(value)
}

fn expression<'a>(
    arguments: &mut &[&'a [u8]],
    minimum: u8,
    depth: usize,
    active: bool,
    compare: &impl Fn(&[u8], &[u8]) -> Ordering,
    regex: &mut impl FnMut(&[u8], &[u8]) -> Result<Match, Error>,
) -> Result<Value<'a>, Error> {
    let operand = arguments.split_off_first().ok_or(Error::Syntax)?;
    let mut left = match *operand {
        b"(" if depth == EXPR_NEST_MAX => return Err(Error::Syntax),
        b"(" => {
            let value = expression(arguments, 1, depth + 1, active, compare, regex)?;
            if arguments.split_off_first().copied() != Some(b")") {
                return Err(Error::Syntax);
            }
            value
        }
        b")" => return Err(Error::Syntax),
        word => Value::Argument(word),
    };
    while let Some((operator, precedence)) = arguments.first().and_then(|token| Operator::parse(token)) {
        if precedence < minimum {
            break;
        }
        *arguments = &arguments[1..];
        let evaluate_right = active && !operator.skips_right(&left);
        let right = expression(arguments, precedence + 1, depth, evaluate_right, compare, regex)?;
        if active {
            left = operator.apply(left, right, compare, regex)?;
        }
    }
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec;

    fn evaluate_plain<'a>(arguments: &[&'a [u8]]) -> Result<Value<'a>, Error> {
        evaluate(arguments, <[u8]>::cmp, |_, _| panic!("unexpected regex evaluation"))
    }

    #[test]
    fn precedence_parentheses_and_left_associativity() {
        assert_eq!(
            evaluate_plain(&[b"(", b"40", b"-", b"4", b"-", b"5", b")", b"+", b"2", b"*", b"3"])
                .unwrap().bytes(),
            b"37"
        );
        assert_eq!(evaluate_plain(&[b"-10", b"%", b"3"]).unwrap().bytes(), b"-1");
        assert_eq!(
            evaluate_plain(&[b"-9223372036854775808", b"%", b"-1"])
                .unwrap().bytes(),
            b"0"
        );
        assert_eq!(
            evaluate_plain(&[b"1", b"&", b"2", b">", b"1", b"|", b"0"]).unwrap().bytes(),
            b"1"
        );
    }

    #[test]
    fn numeric_comparison_preserves_literal_spelling() {
        assert_eq!(evaluate_plain(&[b"0002"]).unwrap().bytes(), b"0002");
        assert!(!evaluate_plain(&[b"-00"]).unwrap().is_true());
        assert_eq!(evaluate_plain(&[b"0002", b"=", b"2"]).unwrap().bytes(), b"1");
        assert_eq!(
            evaluate_plain(&[b"123456789012345678901", b">", b"123456789012345678900"])
                .unwrap().bytes(),
            b"1"
        );
        assert_eq!(evaluate_plain(&[b"+1", b"=", b"1"]).unwrap().bytes(), b"0");
    }

    #[test]
    fn short_circuit_skips_evaluation_and_checks_syntax() {
        assert_eq!(evaluate_plain(&[b"1", b"|", b"a", b":", b"["]).unwrap().bytes(), b"1");
        assert_eq!(evaluate_plain(&[b"", b"|", b"00"]).unwrap().bytes(), b"00");
        assert_eq!(evaluate_plain(&[b"0", b"&", b"1", b"/", b"0"]).unwrap().bytes(), b"0");
        assert_eq!(evaluate_plain(&[b"1", b"|", b"2", b"/"]).unwrap_err(), Error::Syntax);
        assert_eq!(evaluate_plain(&[b"1", b"/", b"0"]).unwrap_err(), Error::DivisionByZero);
        assert_eq!(evaluate_plain(&[b"+1", b"+", b"1"]).unwrap_err(), Error::NonInteger);
        assert_eq!(
            evaluate_plain(&[b"9223372036854775807", b"+", b"1"]).unwrap_err(),
            Error::Overflow
        );
    }

    #[test]
    fn regex_can_capture_from_intermediate_results() {
        let value = evaluate(&[b"(", b"90", b"+", b"33", b")", b":", b"pattern"], <[u8]>::cmp, |input, pattern| {
            assert_eq!(input, b"123");
            assert_eq!(pattern, b"pattern");
            Ok(Match::Capture(Some(1..3)))
        }).unwrap();
        assert_eq!(value.bytes(), b"23");
    }

    #[test]
    fn supports_the_advertised_parenthesis_depth() {
        let mut arguments = vec![b"(".as_slice(); EXPR_NEST_MAX];
        arguments.push(b"1");
        arguments.extend(core::iter::repeat_n(b")".as_slice(), EXPR_NEST_MAX));
        assert_eq!(evaluate_plain(&arguments).unwrap().bytes(), b"1");
        arguments.insert(0, b"(");
        arguments.push(b")");
        assert_eq!(evaluate_plain(&arguments).unwrap_err(), Error::Syntax);
    }
}
