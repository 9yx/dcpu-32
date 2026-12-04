//! Numeric expressions and registers of the guest bc language.
extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::cmp::Ordering;

mod number;
use number::{Number, MAX_SCALE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Digit,
    Range,
    DivideByZero,
    Limit,
}

impl Error {
    pub fn message(self) -> &'static [u8] {
        match self {
            Self::Syntax => b"invalid statement",
            Self::Digit => b"invalid digit for input base",
            Self::Range => b"number out of range",
            Self::DivideByZero => b"division by zero",
            Self::Limit => b"calculation exceeds resource limit",
        }
    }
}

pub enum Output<'a> {
    None,
    Number(String),
    Text(&'a [u8]),
    Quit,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variable {
    Scalar(usize),
    Scale,
    InputBase,
    OutputBase,
}

impl Variable {
    fn parse(name: &[u8]) -> Option<Self> {
        match name {
            [letter] if letter.is_ascii_lowercase() => Some(Self::Scalar(usize::from(letter - b'a'))),
            b"scale" => Some(Self::Scale),
            b"ibase" => Some(Self::InputBase),
            b"obase" => Some(Self::OutputBase),
            _ => None,
        }
    }
}

pub struct Calculator {
    scalars: [Number; 26],
    scale: u32,
    ibase: u32,
    obase: u32,
}

impl Default for Calculator {
    fn default() -> Self {
        Self { scalars: core::array::from_fn(|_| Number::integer(0)), scale: 0, ibase: 10, obase: 10 }
    }
}

impl Calculator {
    pub fn execute<'a>(&mut self, statement: &'a [u8]) -> Result<Output<'a>, Error> {
        let mut tokens = Lexer(statement, 0);
        match tokens.peek() {
            Token::End => return Ok(Output::None),
            Token::Name(b"quit") if matches!(tokens.next_then_peek(), Token::End) => return Ok(Output::Quit),
            Token::Text(text) if matches!(tokens.next_then_peek(), Token::End) => return Ok(Output::Text(text)),
            _ => (),
        }
        let mut tokens = Lexer(statement, 0);
        let expression = expression(&mut tokens, 0, 0)?;
        if tokens.next() != Token::End {
            return Err(Error::Syntax);
        }
        let result = self.evaluate(&expression)?;
        if matches!(expression, Expression::Assign(..)) {
            Ok(Output::None)
        } else {
            Ok(Output::Number(result.format(self.obase)))
        }
    }

    fn value(&self, variable: Variable) -> Number {
        match variable {
            Variable::Scalar(index) => self.scalars[index].clone(),
            Variable::Scale => Number::integer(self.scale),
            Variable::InputBase => Number::integer(self.ibase),
            Variable::OutputBase => Number::integer(self.obase),
        }
    }

    fn assign(&mut self, variable: Variable, value: Number) -> Result<Number, Error> {
        if let Variable::Scalar(index) = variable {
            self.scalars[index] = value.clone();
            return Ok(value);
        }
        let value = value.unsigned_integer()?;
        match variable {
            Variable::Scale if value <= MAX_SCALE => self.scale = value,
            Variable::InputBase if (2..=16).contains(&value) => self.ibase = value,
            Variable::OutputBase if (2..=999).contains(&value) => self.obase = value,
            _ => return Err(Error::Range),
        }
        Ok(Number::integer(value))
    }

    fn evaluate(&mut self, expression: &Expression<'_>) -> Result<Number, Error> {
        use Expression::*;
        match expression {
            Literal(digits) => Number::parse(digits, self.ibase),
            Read(variable) => Ok(self.value(*variable)),
            Group(value) => self.evaluate(value),
            Negate(value) => Ok(self.evaluate(value)?.negate()),
            Call(name, argument) => {
                let value = self.evaluate(argument)?;
                match *name {
                    b"sqrt" => value.sqrt(self.scale),
                    b"scale" => Ok(Number::integer(value.scale)),
                    b"length" => Ok(Number::integer(value.length())),
                    _ => Err(Error::Syntax),
                }
            }
            Binary(operator, lhs, rhs) => {
                let lhs = self.evaluate(lhs)?;
                let rhs = self.evaluate(rhs)?;
                let relation = match *operator {
                    b"==" => Some(lhs.compare(&rhs) == Ordering::Equal),
                    b"!=" => Some(lhs.compare(&rhs) != Ordering::Equal),
                    b"<" => Some(lhs.compare(&rhs) == Ordering::Less),
                    b">" => Some(lhs.compare(&rhs) == Ordering::Greater),
                    b"<=" => Some(lhs.compare(&rhs) != Ordering::Greater),
                    b">=" => Some(lhs.compare(&rhs) != Ordering::Less),
                    _ => None,
                };
                match relation {
                    Some(result) => Ok(Number::integer(u32::from(result))),
                    None => lhs.calculate(operator[0], rhs, self.scale),
                }
            }
            Assign(variable, operator, rhs) => {
                let rhs = match (variable, *operator, rhs.as_ref()) {
                    (Variable::InputBase | Variable::OutputBase, b"=", Literal(digits)) if digits.len() == 1 => {
                        Number::parse(digits, 16)?
                    }
                    _ => self.evaluate(rhs)?,
                };
                let value = if *operator == b"=" {
                    rhs
                } else {
                    self.value(*variable).calculate(operator[0], rhs, self.scale)?
                };
                self.assign(*variable, value)
            }
        }
    }
}

enum Expression<'a> {
    Literal(&'a [u8]),
    Read(Variable),
    Group(Box<Self>),
    Negate(Box<Self>),
    Call(&'a [u8], Box<Self>),
    Binary(&'a [u8], Box<Self>, Box<Self>),
    Assign(Variable, &'a [u8], Box<Self>),
}

fn expression<'a>(tokens: &mut Lexer<'a>, minimum: u8, depth: u8) -> Result<Expression<'a>, Error> {
    if depth == 64 {
        return Err(Error::Limit);
    }
    use Expression::*;
    let mut left = match tokens.next() {
        Token::Digits(digits) => Literal(digits),
        Token::Name(name) if tokens.peek() == Token::Symbol(b"(")
            && matches!(name, b"sqrt" | b"scale" | b"length") =>
        {
            tokens.next();
            Call(name, parenthesized(tokens, depth)?)
        }
        Token::Name(name) => Read(Variable::parse(name).ok_or(Error::Syntax)?),
        Token::Symbol(b"-") => Negate(Box::new(expression(tokens, 6, depth + 1)?)),
        Token::Symbol(b"(") => Group(parenthesized(tokens, depth)?),
        _ => return Err(Error::Syntax),
    };
    let mut operators = 0;
    while let Token::Symbol(operator) = tokens.peek() {
        let (precedence, associative) = match operator {
            b"==" | b"!=" | b"<" | b">" | b"<=" | b">=" => (1, false),
            b"=" | b"+=" | b"-=" | b"*=" | b"/=" | b"%=" | b"^=" => (2, true),
            b"+" | b"-" => (3, false),
            b"*" | b"/" | b"%" => (4, false),
            b"^" => (5, true),
            _ => break,
        };
        if precedence < minimum {
            break;
        }
        operators += 1;
        if operators > 64 {
            return Err(Error::Limit);
        }
        tokens.next();
        let right = Box::new(expression(tokens, precedence + u8::from(!associative), depth + 1)?);
        left = if precedence == 2 {
            let Read(variable) = left else { return Err(Error::Syntax) };
            Assign(variable, operator, right)
        } else {
            Binary(operator, Box::new(left), right)
        };
    }
    Ok(left)
}

fn parenthesized<'a>(tokens: &mut Lexer<'a>, depth: u8) -> Result<Box<Expression<'a>>, Error> {
    let value = expression(tokens, 0, depth + 1)?;
    if tokens.next() != Token::Symbol(b")") {
        return Err(Error::Syntax);
    }
    Ok(Box::new(value))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    End,
    Digits(&'a [u8]),
    Name(&'a [u8]),
    Symbol(&'a [u8]),
    Text(&'a [u8]),
    Invalid,
}

#[derive(Clone, Copy)]
struct Lexer<'a>(&'a [u8], u16);

impl<'a> Lexer<'a> {
    fn peek(&self) -> Token<'a> {
        let mut copy = *self;
        copy.next()
    }

    fn next_then_peek(&mut self) -> Token<'a> {
        self.next();
        self.peek()
    }

    fn next(&mut self) -> Token<'a> {
        if self.1 == 256 {
            return Token::Invalid;
        }
        self.1 += 1;
        self.0 = self.0.trim_ascii_start();
        let Some(&first) = self.0.first() else { return Token::End };
        let digit = |byte: u8| byte.is_ascii_digit() || matches!(byte, b'A'..=b'F' | b'.');
        let (length, token) = if digit(first) {
            let length = self.0.iter().take_while(|&&byte| digit(byte)).count();
            (length, Token::Digits(&self.0[..length]))
        } else if first.is_ascii_lowercase() {
            let length = self.0.iter().take_while(|byte| byte.is_ascii_lowercase()).count();
            (length, Token::Name(&self.0[..length]))
        } else if first == b'"' {
            let Some(end) = self.0[1..].iter().position(|&byte| byte == b'"') else { return Token::Invalid };
            (end + 2, Token::Text(&self.0[1..end + 1]))
        } else {
            let length = if self.0.get(1) == Some(&b'=') && b"+-*/%^=<>!".contains(&first) { 2 } else { 1 };
            (length, Token::Symbol(&self.0[..length]))
        };
        self.0 = &self.0[length..];
        token
    }
}

/// Lexical framing for a stream of simple statements. Comments are replaced
/// by whitespace so they cannot join adjacent tokens.
#[derive(Default)]
pub struct Input {
    statement: Vec<u8>,
    quoted: bool,
    comment: bool,
    comment_star: bool,
}

impl Input {
    const LIMIT: usize = 65536;

    pub fn push(&mut self, byte: u8) -> Result<bool, Error> {
        if self.comment {
            if self.comment_star && byte == b'/' {
                self.comment = false;
                self.comment_star = false;
            } else {
                self.comment_star = byte == b'*';
            }
            return Ok(false);
        }
        if !self.quoted {
            if byte == b'\n' && self.statement.last() == Some(&b'\\') {
                self.statement.pop();
                return Ok(false);
            }
            if byte == b'*' && self.statement.last() == Some(&b'/') {
                *self.statement.last_mut().unwrap() = b' ';
                self.comment = true;
                return Ok(false);
            }
            if matches!(byte, b'\n' | b';') {
                return Ok(true);
            }
        }
        if self.statement.len() == Self::LIMIT {
            return Err(Error::Limit);
        }
        if byte == b'"' {
            self.quoted = !self.quoted;
        }
        self.statement.push(byte);
        Ok(false)
    }

    pub fn take(&mut self) -> &[u8] {
        &self.statement
    }

    pub fn clear(&mut self) {
        self.statement.clear();
    }

    pub fn finish(&mut self) -> Result<&[u8], Error> {
        if self.comment || self.quoted {
            Err(Error::Syntax)
        } else {
            Ok(self.take())
        }
    }
}
