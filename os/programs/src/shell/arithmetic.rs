//! POSIX shell integer expressions after shell word expansion.
use super::{parameters::{decimal, UnsetPolicy}, syntax::Error, variables::{name_byte, Bindings}};

const ASSIGNMENT: u8 = 1;
const CONDITIONAL: u8 = 2;
const MAX_DEPTH: u8 = 48;

#[derive(Clone, Copy)]
enum Value<'a> {
    Integer(i32),
    Variable(&'a [u8]),
}

#[derive(Clone, Copy)]
enum Binary {
    Or, And, InclusiveOr, ExclusiveOr, BitAnd, Equal, NotEqual,
    Less, LessEqual, Greater, GreaterEqual, Left, Right,
    Add, Subtract, Multiply, Divide, Remainder,
}

impl Binary {
    fn apply(self, lhs: i32, rhs: i32) -> Result<i32, Error> {
        Ok(match self {
            Self::Or | Self::And => i32::from(rhs != 0),
            Self::InclusiveOr => lhs | rhs,
            Self::ExclusiveOr => lhs ^ rhs,
            Self::BitAnd => lhs & rhs,
            Self::Equal => i32::from(lhs == rhs),
            Self::NotEqual => i32::from(lhs != rhs),
            Self::Less => i32::from(lhs < rhs),
            Self::LessEqual => i32::from(lhs <= rhs),
            Self::Greater => i32::from(lhs > rhs),
            Self::GreaterEqual => i32::from(lhs >= rhs),
            Self::Left => lhs.checked_shl(rhs as u32).ok_or(Error::Arithmetic)?,
            Self::Right => lhs.checked_shr(rhs as u32).ok_or(Error::Arithmetic)?,
            Self::Add => lhs.wrapping_add(rhs),
            Self::Subtract => lhs.wrapping_sub(rhs),
            Self::Multiply => lhs.wrapping_mul(rhs),
            Self::Divide => lhs.checked_div(rhs).ok_or(Error::Arithmetic)?,
            Self::Remainder => lhs.checked_rem(rhs).ok_or(Error::Arithmetic)?,
        })
    }
}

#[derive(Clone, Copy)]
enum Operator {
    Binary(Binary),
    Assign(Option<Binary>),
    Conditional,
}

impl Operator {
    // Recognize longer operator spellings before their prefixes.
    fn parse(s: &[u8]) -> Option<(Self, u8, usize)> {
        use self::Binary::*;
        use Operator::{Assign, Binary as Op, Conditional};
        let (operator, priority, len) = match s {
            [b'<', b'<', b'=', ..] => (Assign(Some(Left)), ASSIGNMENT, 3),
            [b'>', b'>', b'=', ..] => (Assign(Some(Right)), ASSIGNMENT, 3),
            [b'+', b'+', ..] | [b'-', b'-', ..] => return None,
            [b'+', b'=', ..] => (Assign(Some(Add)), ASSIGNMENT, 2),
            [b'-', b'=', ..] => (Assign(Some(Subtract)), ASSIGNMENT, 2),
            [b'*', b'=', ..] => (Assign(Some(Multiply)), ASSIGNMENT, 2),
            [b'/', b'=', ..] => (Assign(Some(Divide)), ASSIGNMENT, 2),
            [b'%', b'=', ..] => (Assign(Some(Remainder)), ASSIGNMENT, 2),
            [b'&', b'=', ..] => (Assign(Some(BitAnd)), ASSIGNMENT, 2),
            [b'^', b'=', ..] => (Assign(Some(ExclusiveOr)), ASSIGNMENT, 2),
            [b'|', b'=', ..] => (Assign(Some(InclusiveOr)), ASSIGNMENT, 2),
            [b'|', b'|', ..] => (Op(Or), 3, 2),
            [b'&', b'&', ..] => (Op(And), 4, 2),
            [b'=', b'=', ..] => (Op(Equal), 8, 2),
            [b'!', b'=', ..] => (Op(NotEqual), 8, 2),
            [b'<', b'=', ..] => (Op(LessEqual), 9, 2),
            [b'>', b'=', ..] => (Op(GreaterEqual), 9, 2),
            [b'<', b'<', ..] => (Op(Left), 10, 2),
            [b'>', b'>', ..] => (Op(Right), 10, 2),
            [b'=', ..] => (Assign(None), ASSIGNMENT, 1),
            [b'?', ..] => (Conditional, CONDITIONAL, 1),
            [b'|', ..] => (Op(InclusiveOr), 5, 1),
            [b'^', ..] => (Op(ExclusiveOr), 6, 1),
            [b'&', ..] => (Op(BitAnd), 7, 1),
            [b'<', ..] => (Op(Less), 9, 1),
            [b'>', ..] => (Op(Greater), 9, 1),
            [b'+', ..] => (Op(Add), 11, 1),
            [b'-', ..] => (Op(Subtract), 11, 1),
            [b'*', ..] => (Op(Multiply), 12, 1),
            [b'/', ..] => (Op(Divide), 12, 1),
            [b'%', ..] => (Op(Remainder), 12, 1),
            _ => return None,
        };
        Some((operator, priority, len))
    }
}

pub(super) fn evaluate(text: &[u8], variables: &mut Bindings<'_>, unset: UnsetPolicy, line_number: Option<u32>) -> Result<i32, Error> {
    let mut parser = Parser { tail: text, variables, unset, line_number };
    let value = parser.expression(ASSIGNMENT, true, 0)?;
    if !parser.tail.trim_ascii().is_empty() {
        return Err(Error::Arithmetic);
    }
    parser.number(value)
}

struct Parser<'text, 'borrow, 'env> {
    tail: &'text [u8],
    unset: UnsetPolicy,
    line_number: Option<u32>,
    variables: &'borrow mut Bindings<'env>,
}

impl<'text> Parser<'text, '_, '_> {
    fn expression(&mut self, minimum: u8, active: bool, depth: u8) -> Result<Value<'text>, Error> {
        if depth == MAX_DEPTH {
            return Err(Error::Limit);
        }
        let mut lhs = self.primary(active, depth)?;
        loop {
            self.tail = self.tail.trim_ascii_start();
            let Some((op, priority, len)) = Operator::parse(self.tail) else { break; };
            if priority < minimum {
                break;
            }
            self.tail = &self.tail[len..];
            let value = match op {
                Operator::Binary(binary) => self.binary(binary, lhs, priority, active, depth)?,
                Operator::Assign(binary) => self.assign(binary, lhs, active, depth)?,
                Operator::Conditional => self.conditional(lhs, active, depth)?,
            };
            lhs = Value::Integer(value);
        }
        Ok(lhs)
    }

    fn binary(&mut self, op: Binary, lhs: Value<'text>, priority: u8, active: bool, depth: u8) -> Result<i32, Error> {
        let lhs = self.number_if(lhs, active)?;
        let decisive = matches!(op, Binary::Or) && lhs != 0 || matches!(op, Binary::And) && lhs == 0;
        let rhs = self.expression(priority + 1, active && !decisive, depth + 1)?;
        if !active {
            Ok(0)
        } else if decisive {
            Ok(i32::from(lhs != 0))
        } else {
            op.apply(lhs, self.number(rhs)?)
        }
    }

    fn assign(&mut self, op: Option<Binary>, lhs: Value<'text>, active: bool, depth: u8) -> Result<i32, Error> {
        let Value::Variable(name) = lhs else { return Err(Error::Arithmetic); };
        let previous = self.number_if(lhs, active && op.is_some())?;
        let rhs = self.expression(ASSIGNMENT, active, depth + 1)?;
        if !active {
            return Ok(0);
        }
        let rhs = self.number(rhs)?;
        let value = match op {
            Some(op) => op.apply(previous, rhs)?,
            None => rhs,
        };
        self.variables.assign(name, signed_decimal(value, &mut [0; 11]), false)?;
        Ok(value)
    }

    fn conditional(&mut self, lhs: Value<'text>, active: bool, depth: u8) -> Result<i32, Error> {
        let condition = self.number_if(lhs, active)? != 0;
        let yes = self.expression(ASSIGNMENT, active && condition, depth + 1)?;
        let yes = self.number_if(yes, active && condition)?;
        self.expect(b':')?;
        let no = self.expression(CONDITIONAL, active && !condition, depth + 1)?;
        if condition { Ok(yes) } else { self.number_if(no, active) }
    }

    fn primary(&mut self, active: bool, depth: u8) -> Result<Value<'text>, Error> {
        if depth == MAX_DEPTH {
            return Err(Error::Limit);
        }
        self.tail = self.tail.trim_ascii_start();
        match self.tail {
            [b'(', rest @ ..] => {
                self.tail = rest;
                let value = self.expression(ASSIGNMENT, active, depth + 1)?;
                self.expect(b')')?;
                Ok(value)
            }
            [b'+', b'+', ..] | [b'-', b'-', ..] => Err(Error::Arithmetic),
            [op @ (b'+' | b'-' | b'~' | b'!'), rest @ ..] => {
                self.tail = rest;
                let value = self.primary(active, depth + 1)?;
                let n = self.number_if(value, active)?;
                Ok(Value::Integer(match op {
                    b'-' => n.wrapping_neg(),
                    b'~' => !n,
                    b'!' => i32::from(n == 0),
                    _ => n,
                }))
            }
            [b'0'..=b'9', ..] => {
                let len = self.tail.iter().take_while(|b| b.is_ascii_alphanumeric()).count();
                let (digits, rest) = self.tail.split_at(len);
                self.tail = rest;
                Ok(Value::Integer(integer(digits)?))
            }
            [first, ..] if name_byte(*first, true) => {
                let len = 1 + self.tail[1..].iter().take_while(|&&b| name_byte(b, false)).count();
                let (name, rest) = self.tail.split_at(len);
                self.tail = rest;
                Ok(Value::Variable(name))
            }
            _ => Err(Error::Arithmetic),
        }
    }

    fn expect(&mut self, byte: u8) -> Result<(), Error> {
        self.tail = self.tail.trim_ascii_start().strip_prefix(&[byte]).ok_or(Error::Arithmetic)?;
        Ok(())
    }

    fn number_if(&self, value: Value<'text>, active: bool) -> Result<i32, Error> {
        if active { self.number(value) } else { Ok(0) }
    }

    fn number(&self, value: Value<'text>) -> Result<i32, Error> {
        match value {
            Value::Integer(n) => Ok(n),
            Value::Variable(b"LINENO") if self.line_number.is_some() && self.variables.view().tracks_line_number() => {
                Ok(self.line_number.unwrap() as i32)
            }
            Value::Variable(name) => {
                let view = self.variables.view();
                let value = view.value(name);
                if value.is_none() {
                    self.unset.check(name)?;
                }
                let digits = value.unwrap_or_default().trim_ascii();
                if digits.is_empty() { Ok(0) } else { integer(digits) }
            }
        }
    }
}

fn integer(bytes: &[u8]) -> Result<i32, Error> {
    let (negative, digits) = match bytes {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        _ => (false, bytes),
    };
    if !digits.first().is_some_and(u8::is_ascii_digit) {
        return Err(Error::Arithmetic);
    }
    let (radix, digits) = match digits {
        [b'0', b'x' | b'X', rest @ ..] => (16, rest),
        [b'0', ..] => (8, digits),
        _ => (10, digits),
    };
    if digits.first().is_none_or(|digit| !digit.is_ascii_hexdigit()) {
        return Err(Error::Arithmetic);
    }
    let digits = core::str::from_utf8(digits).map_err(|_| Error::Arithmetic)?;
    let value = u32::from_str_radix(digits, radix).map_err(|_| Error::Arithmetic)? as i32;
    Ok(if negative { value.wrapping_neg() } else { value })
}

pub(super) fn signed_decimal(value: i32, output: &mut [u8; 11]) -> &[u8] {
    let (_, digits) = output.split_first_mut().unwrap();
    let len = decimal(value.unsigned_abs(), digits.try_into().unwrap()).len();
    let mut start = output.len() - len;
    if value < 0 {
        start -= 1;
        output[start] = b'-';
    }
    &output[start..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::variables::{Edits, Variables};

    #[test]
    fn arithmetic_precedence_and_integer_forms() {
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        let mut bindings = vars.writable(None);
        for (text, expected) in [
            (b"2 + 3 * 4 << 1".as_slice(), 28),
            (b"0x1f + 011 + -2", 38),
            (b"8 & 3 == 3", 0),
            (b"3 ^ 8 & 10 | 4", 15),
            (b"!0 + (~2 < -2)", 2),
            (b"-7 / 3 + -7 % 3", -3),
            (b"-2147483648 >> 31", -1),
            (b"1 ? 8 : 0 ? 2 : 9", 8),
            (b"0 ? 8 : 0 ? 2 : 9", 9),
        ] {
            assert_eq!(evaluate(text, &mut bindings, UnsetPolicy::Ignore, None), Ok(expected), "{text:?}");
        }
        assert_eq!(signed_decimal(i32::MIN, &mut [0; 11]), b"-2147483648");
    }

    #[test]
    fn arithmetic_assignments_and_short_circuit_preserve_bindings() {
        let mut edited = Edits::new();
        let mut vars = Variables::new(&[], &mut edited);
        assert!(vars.assign(b"bad", b"invalid+constant", false).is_ok());
        let mut bindings = vars.writable(None);
        for (text, expected) in [
            (b"x = y = 7".as_slice(), 7),
            (b"x *= 3", 21),
            (b"x %= 8", 5),
            (b"x <<= 2", 20),
            (b"x &= 30", 20),
            (b"x |= 1", 21),
            (b"x ^= 5", 16),
            (b"1 || (x = 8) / 0", 1),
            (b"0 && bad", 0),
            (b"0 ? bad : (x >>= 1)", 8),
            (b"x + y + unset", 15),
        ] {
            assert_eq!(evaluate(text, &mut bindings, UnsetPolicy::Ignore, None), Ok(expected), "{text:?}");
        }
        for text in [
            b"bad".as_slice(), b"1 || 08", b"1 || (1 = 2)", b"x / 0", b"x << -1",
            b"1 ? 2", b"++x", b"1 2", b"0x", b"\"1\"", b"",
        ] {
            assert_eq!(evaluate(text, &mut bindings, UnsetPolicy::Ignore, None), Err(Error::Arithmetic), "{text:?}");
        }
        assert_eq!(bindings.view().value(b"x"), Some(b"8".as_slice()));
    }
}
