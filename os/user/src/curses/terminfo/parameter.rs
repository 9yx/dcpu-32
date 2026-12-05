//! Stack expressions in compiled terminfo capabilities.

use crate::format::Field;

#[derive(Clone, Copy)]
enum Token {
    Text(u8),
    Parameter(usize),
    Push(i32),
    Variable(usize, bool),
    Increment,
    Length,
    Unary(u8),
    Binary(u8),
    Print(u8, Field),
    If,
    Then,
    Else,
    End,
}

fn take(input: &mut &[u8]) -> Option<u8> {
    let (&byte, rest) = input.split_first()?;
    *input = rest;
    Some(byte)
}

fn field(mut kind: u8, input: &mut &[u8]) -> Option<Token> {
    let mut field = Field::default();
    if kind == b':' {
        kind = take(input)?;
    }
    loop {
        match kind {
            b'-' => field.left = true,
            b'+' => field.plus = true,
            b' ' => field.space = true,
            b'#' => field.alternate = true,
            b'0' => field.zero = true,
            _ => break,
        }
        kind = take(input)?;
    }
    field.width = decimal(&mut kind, input)?;
    if kind == b'.' {
        kind = take(input)?;
        field.precision = Some(decimal(&mut kind, input)?);
    }
    matches!(kind, b'd' | b'o' | b'x' | b'X' | b'c' | b's').then_some(Token::Print(kind, field))
}

fn decimal(kind: &mut u8, input: &mut &[u8]) -> Option<usize> {
    let mut value = 0;
    while kind.is_ascii_digit() {
        value = value * 10 + usize::from(*kind - b'0');
        if value > 4096 {
            return None;
        }
        *kind = take(input)?;
    }
    Some(value)
}

fn token(input: &mut &[u8]) -> Option<Token> {
    let byte = take(input)?;
    if byte != b'%' {
        return Some(Token::Text(byte));
    }
    let byte = take(input)?;
    Some(match byte {
        b'%' => Token::Text(b'%'),
        b'p' => match take(input)? {
            n @ b'1'..=b'9' => Token::Parameter(usize::from(n - b'1')),
            _ => return None,
        },
        b'P' | b'g' => {
            let slot = match take(input)? {
                a @ b'a'..=b'z' => usize::from(a - b'a'),
                a @ b'A'..=b'Z' => usize::from(a - b'A') + 26,
                _ => return None,
            };
            Token::Variable(slot, byte == b'P')
        }
        b'\'' => {
            let value = take(input)?;
            if take(input)? != b'\'' {
                return None;
            }
            Token::Push(i32::from(value))
        }
        b'{' => {
            let end = input.iter().position(|&byte| byte == b'}')?;
            let value = core::str::from_utf8(&input[..end]).ok()?.parse().ok()?;
            *input = &input[end + 1..];
            Token::Push(value)
        }
        b'i' => Token::Increment,
        b'l' => Token::Length,
        b'!' | b'~' => Token::Unary(byte),
        b'+' | b'-' | b'*' | b'/' | b'm' | b'&' | b'|' | b'^'
        | b'=' | b'>' | b'<' | b'A' | b'O' => Token::Binary(byte),
        b'?' => Token::If,
        b't' => Token::Then,
        b'e' => Token::Else,
        b';' => Token::End,
        b':' | b'0'..=b'9' | b'.' | b'#' | b' ' | b'd' | b'o' | b'x' | b'X' | b'c' | b's' => {
            return field(byte, input);
        }
        _ => return None,
    })
}

#[derive(Clone, Copy)]
enum Phase {
    Condition,
    Then,
    Else,
}

#[derive(Clone, Copy)]
struct Branch {
    outer: bool,
    taken: bool,
    phase: Phase,
}

#[derive(Clone, Copy)]
pub enum Value<'a> {
    Number(i32),
    Text(&'a [u8]),
}

impl Value<'_> {
    fn number(self) -> Option<i32> {
        match self {
            Self::Number(value) => Some(value),
            Self::Text(_) => None,
        }
    }
}

struct Stack<'a> {
    slots: [Value<'a>; 32],
    count: usize,
}

impl<'a> Stack<'a> {
    fn push(&mut self, value: Value<'a>) -> Option<()> {
        *self.slots.get_mut(self.count)? = value;
        self.count += 1;
        Some(())
    }

    fn pop(&mut self) -> Option<Value<'a>> {
        self.count = self.count.checked_sub(1)?;
        Some(self.slots[self.count])
    }
}

fn binary(op: u8, lhs: i32, rhs: i32) -> i32 {
    match op {
        b'+' => lhs.wrapping_add(rhs),
        b'-' => lhs.wrapping_sub(rhs),
        b'*' => lhs.wrapping_mul(rhs),
        b'/' => if rhs == 0 { 0 } else { lhs.wrapping_div(rhs) },
        b'm' => if rhs == 0 { 0 } else { lhs.wrapping_rem(rhs) },
        b'&' => lhs & rhs,
        b'|' => lhs | rhs,
        b'^' => lhs ^ rhs,
        b'=' => i32::from(lhs == rhs),
        b'>' => i32::from(lhs > rhs),
        b'<' => i32::from(lhs < rhs),
        b'A' => i32::from(lhs != 0 && rhs != 0),
        b'O' => i32::from(lhs != 0 || rhs != 0),
        _ => unreachable!(),
    }
}

/// Number of arguments and the mask of directly referenced string arguments.
#[cfg(any(test, target_arch = "dcpu32"))]
pub fn arguments(mut input: &[u8]) -> Option<(usize, u16)> {
    let mut count = 0;
    let mut strings = 0;
    let mut previous_parameter = None;
    while !input.is_empty() {
        match token(&mut input)? {
            Token::Parameter(index) => {
                count = count.max(index + 1);
                previous_parameter = Some(index);
                continue;
            }
            Token::Length | Token::Print(b's', _) => {
                if let Some(index) = previous_parameter {
                    strings |= 1 << index;
                }
            }
            _ => {}
        }
        previous_parameter = None;
    }
    Some((count, strings))
}

pub fn expand(
    input: &[u8], parameters: [i32; 9], persistent: &mut [i32; 26], output: &mut [u8],
) -> Option<usize> {
    expand_values(input, parameters.map(Value::Number), persistent, output)
}

pub fn expand_values(
    mut input: &[u8], mut parameters: [Value<'_>; 9], persistent: &mut [i32; 26], output: &mut [u8],
) -> Option<usize> {
    let mut stack = Stack { slots: [Value::Number(0); 32], count: 0 };
    let mut variables = [Value::Number(0); 26];
    let mut static_variables = *persistent;
    let mut branches = [Branch { outer: false, taken: false, phase: Phase::Condition }; 32];
    let mut depth = 0usize;
    let mut active = true;
    let mut length = 0usize;
    let mut write = |bytes: &[u8]| -> Result<(), ()> {
        let end = length.checked_add(bytes.len()).ok_or(())?;
        output.get_mut(length..end).ok_or(())?.copy_from_slice(bytes);
        length = end;
        Ok(())
    };

    while !input.is_empty() {
        let instruction = token(&mut input)?;
        match instruction {
            Token::If => {
                *branches.get_mut(depth)? = Branch { outer: active, taken: false, phase: Phase::Condition };
                depth += 1;
            }
            Token::Then => {
                let branch = &mut branches[depth.checked_sub(1)?];
                if matches!(branch.phase, Phase::Then) {
                    return None;
                }
                active = active && stack.pop()?.number()? != 0;
                branch.taken |= active;
                branch.phase = Phase::Then;
            }
            Token::Else => {
                let branch = &mut branches[depth.checked_sub(1)?];
                if !matches!(branch.phase, Phase::Then) {
                    return None;
                }
                active = branch.outer && !branch.taken;
                branch.phase = Phase::Else;
            }
            Token::End => {
                depth = depth.checked_sub(1)?;
                let branch = branches[depth];
                if matches!(branch.phase, Phase::Condition) {
                    return None;
                }
                active = branch.outer;
            }
            _ if !active => {}
            Token::Text(byte) => write(&[byte]).ok()?,
            Token::Parameter(index) => stack.push(parameters[index])?,
            Token::Push(value) => stack.push(Value::Number(value))?,
            Token::Variable(index, true) if index < 26 => variables[index] = stack.pop()?,
            Token::Variable(index, true) => static_variables[index - 26] = stack.pop()?.number()?,
            Token::Variable(index, false) if index < 26 => stack.push(variables[index])?,
            Token::Variable(index, false) => stack.push(Value::Number(static_variables[index - 26]))?,
            Token::Increment => {
                for value in &mut parameters[..2] {
                    if let Value::Number(number) = value {
                        *number = number.wrapping_add(1);
                    }
                }
            }
            Token::Length => {
                let Value::Text(bytes) = stack.pop()? else { return None };
                stack.push(Value::Number(i32::try_from(bytes.len()).ok()?))?;
            }
            Token::Unary(op) => {
                let value = stack.pop()?.number()?;
                stack.push(Value::Number(if op == b'!' { i32::from(value == 0) } else { !value }))?;
            }
            Token::Binary(op) => {
                let rhs = stack.pop()?.number()?;
                let lhs = stack.pop()?.number()?;
                stack.push(Value::Number(binary(op, lhs, rhs)))?;
            }
            Token::Print(b's', field) => {
                let Value::Text(bytes) = stack.pop()? else { return None };
                let length = field.precision.unwrap_or(bytes.len()).min(bytes.len());
                field.text(&bytes[..length], &mut write).ok()?;
            }
            Token::Print(kind, field) => {
                let value = stack.pop()?.number()?;
                if kind == b'c' {
                    let byte = value as u8;
                    field.text(&[if byte == 0 { 0x80 } else { byte }], &mut write).ok()?;
                } else {
                    let negative = kind == b'd' && value < 0;
                    let magnitude = if negative { value.unsigned_abs() } else { value as u32 };
                    field.integer(kind, u64::from(magnitude), negative, &mut write).ok()?;
                }
            }
        }
    }
    if depth != 0 {
        return None;
    }
    *persistent = static_variables;
    Some(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_coordinates_and_nested_conditions() {
        let mut output = [0; 64];
        let mut vars = [0; 26];
        let mut args = [0; 9];
        args[..2].copy_from_slice(&[4, 17]);
        let length = expand(b"\x1b[%i%p1%d;%p2%dH", args, &mut vars, &mut output).unwrap();
        assert_eq!(&output[..length], b"\x1b[5;18H");
        let length = expand(b"%?%p1%{8}%<%t%?%p2%{20}%<%tlo%ehi%;%e%p1%{16}%<%tmid%ehigh%;",
                            args, &mut vars, &mut output).unwrap();
        assert_eq!(&output[..length], b"lo");
        args[0] = 9;
        let length = expand(b"%?%p1%{8}%<%tlow%e%p1%{16}%<%tmid%ehigh%;", args, &mut vars, &mut output).unwrap();
        assert_eq!(&output[..length], b"mid");
    }

    #[test]
    fn formats_fields_and_saves_static_variables_only_after_success() {
        let mut output = [0; 64];
        let mut vars = [0; 26];
        let format = b"%{-3}%PA%gA%:04d %p1%:#06x %'Z'%c %%";
        let length = expand(format, [42; 9], &mut vars, &mut output).unwrap();
        assert_eq!(&output[..length], b"-003 0x002a Z %");
        assert_eq!(vars[0], -3);
        assert!(expand(b"%{5}%PA%p1%s", [0; 9], &mut vars, &mut output).is_none());
        assert_eq!(vars[0], -3);
        assert!(expand(b"%?%{1}%tmissing", [0; 9], &mut vars, &mut output).is_none());
        assert!(expand(b"%d", [0; 9], &mut vars, &mut output).is_none());
        assert!(expand(b"%p1%4096d", [0; 9], &mut vars, &mut output).is_none());
    }

    #[test]
    fn string_fields_and_length_preserve_bytes_and_check_types() {
        let mut output = [0; 64];
        let mut vars = [0; 26];
        let mut args = [Value::Number(0); 9];
        args[1] = Value::Text(b"abc\xff");
        let format = b"%p2%l%d %p2%:-5.2s %p2%Pa%ga%s";
        assert_eq!(arguments(format), Some((2, 0b10)));
        let length = expand_values(format, args, &mut vars, &mut output).unwrap();
        assert_eq!(&output[..length], b"4 ab    abc\xff");
        assert!(expand_values(b"%p2%d", args, &mut vars, &mut output).is_none());
        assert!(expand_values(b"%p2%PA", args, &mut vars, &mut output).is_none());
        assert!(expand_values(b"%p1%l", args, &mut vars, &mut output).is_none());
    }
}
