//! Evaluate bounded PO plural rules with unsigned long arithmetic.
use super::split_at_byte;

pub(super) fn evaluate(fields: &[u8], n: u32) -> Option<u32> {
    let mut count = None;
    let mut expression = None;
    for field in fields.split(|&byte| byte == b';') {
        let Some((key, value)) = split_at_byte(field, b'=') else { continue; };
        match key.trim_ascii() {
            b"nplurals" => count = decimal(value.trim_ascii()),
            b"plural" => expression = Some(value),
            _ => {}
        }
    }
    let mut parser = Parser { input: expression?, n };
    let value = parser.conditional(true, 0)?;
    (parser.input.trim_ascii().is_empty() && value < count?).then_some(value)
}

fn decimal(bytes: &[u8]) -> Option<u32> {
    core::str::from_utf8(bytes).ok()?.parse().ok()
}

const MAX_DEPTH: u8 = 32;

// Longest spellings must precede their one-character prefixes.
const OPERATORS: &[(&[u8], u8)] = &[
    (b"||", 1), (b"&&", 2), (b"==", 6), (b"!=", 6), (b"<=", 7), (b">=", 7),
    (b"<<", 8), (b">>", 8), (b"|", 3), (b"^", 4), (b"&", 5), (b"<", 7), (b">", 7),
    (b"+", 9), (b"-", 9), (b"*", 10), (b"/", 10), (b"%", 10),
];

struct Parser<'a> {
    input: &'a [u8],
    n: u32,
}

impl Parser<'_> {
    fn take(&mut self, token: &[u8]) -> bool {
        if let Some(rest) = self.input.trim_ascii_start().strip_prefix(token) {
            self.input = rest;
            true
        } else {
            false
        }
    }

    fn conditional(&mut self, active: bool, depth: u8) -> Option<u32> {
        let condition = self.binary(1, active, depth)?;
        if !self.take(b"?") {
            return Some(condition);
        }
        let yes = self.conditional(active && condition != 0, depth + 1)?;
        if !self.take(b":") {
            return None;
        }
        let no = self.conditional(active && condition == 0, depth + 1)?;
        Some(if condition != 0 { yes } else { no })
    }

    fn binary(&mut self, minimum: u8, active: bool, depth: u8) -> Option<u32> {
        let mut left = self.unary(active, depth)?;
        loop {
            let input = self.input.trim_ascii_start();
            let Some(&(operator, priority)) = OPERATORS.iter().find(|(op, _)| input.starts_with(op))
                else { break; };
            if priority < minimum {
                break;
            }
            self.input = &input[operator.len()..];
            let right_active = active && !((operator == b"&&" && left == 0) || (operator == b"||" && left != 0));
            let right = self.binary(priority + 1, right_active, depth + 1)?;
            if active {
                left = calculate(operator, left, right)?;
            }
        }
        Some(left)
    }

    fn unary(&mut self, active: bool, depth: u8) -> Option<u32> {
        if depth >= MAX_DEPTH {
            return None;
        }
        if self.take(b"!") {
            return Some(u32::from(self.unary(active, depth + 1)? == 0));
        }
        if self.take(b"~") {
            return Some(!self.unary(active, depth + 1)?);
        }
        if self.take(b"-") {
            return Some(self.unary(active, depth + 1)?.wrapping_neg());
        }
        if self.take(b"+") {
            return self.unary(active, depth + 1);
        }
        if self.take(b"(") {
            let value = self.conditional(active, depth + 1)?;
            return self.take(b")").then_some(value);
        }
        if self.take(b"n") {
            return Some(self.n);
        }
        let text = self.input.trim_ascii_start();
        let end = text.iter().take_while(|byte| byte.is_ascii_digit()).count();
        let number = decimal(&text[..end])?;
        self.input = &text[end..];
        Some(number)
    }
}

fn calculate(op: &[u8], left: u32, right: u32) -> Option<u32> {
    Some(match op {
        b"||" => u32::from(left != 0 || right != 0),
        b"&&" => u32::from(left != 0 && right != 0),
        b"==" => u32::from(left == right),
        b"!=" => u32::from(left != right),
        b"<=" => u32::from(left <= right),
        b">=" => u32::from(left >= right),
        b"<" => u32::from(left < right),
        b">" => u32::from(left > right),
        b"|" => left | right,
        b"^" => left ^ right,
        b"&" => left & right,
        b"<<" => left.checked_shl(right)?,
        b">>" => left.checked_shr(right)?,
        b"+" => left.wrapping_add(right),
        b"-" => left.wrapping_sub(right),
        b"*" => left.wrapping_mul(right),
        b"/" => left.checked_div(right)?,
        b"%" => left.checked_rem(right)?,
        _ => return None,
    })
}
