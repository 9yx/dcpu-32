//! Numeric expressions and registers of the guest bc language.
extern crate alloc;

use alloc::{boxed::Box, string::String, vec::Vec};
use core::cmp::Ordering;

mod number;
mod statement;
use statement::statement_list;
use number::{Number, MAX_SCALE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Syntax,
    Digit,
    Range,
    DivideByZero,
    Limit,
    Output,
}

impl Error {
    pub fn message(self) -> &'static [u8] {
        match self {
            Self::Syntax => b"invalid statement",
            Self::Digit => b"invalid digit for input base",
            Self::Range => b"number out of range",
            Self::DivideByZero => b"division by zero",
            Self::Limit => b"calculation exceeds resource limit",
            Self::Output => b"cannot write result",
        }
    }
}

pub enum Output<'a> {
    Number(String),
    Text(&'a [u8]),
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
    pub fn execute<'a>(
        &mut self, source: &'a [u8], mut emit: impl FnMut(Output<'a>) -> Result<(), Error>,
    ) -> Result<bool, Error> {
        let mut tokens = Lexer(source, 0);
        // quit is recognized even in a branch that would not execute.
        let mut scan = tokens;
        loop {
            match scan.next() {
                Token::Name(b"quit") => return Ok(true),
                Token::End | Token::Invalid => break,
                _ => (),
            }
        }
        let statements = statement_list(&mut tokens, Token::End, 0, false)?;
        self.run_list(&statements, &mut emit)?;
        Ok(false)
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
            Increment(variable, operator, prefix) => {
                let previous = self.value(*variable);
                let changed = previous.clone().calculate(*operator, Number::integer(1), self.scale)?;
                let assigned = self.assign(*variable, changed)?;
                Ok(if *prefix { assigned } else { previous })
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
    Increment(Variable, u8, bool),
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
        Token::Symbol(operator @ (b"++" | b"--")) => {
            let Token::Name(name) = tokens.next() else { return Err(Error::Syntax) };
            let variable = Variable::parse(name).ok_or(Error::Syntax)?;
            Increment(variable, operator[0], true)
        }
        Token::Symbol(b"-") => Negate(Box::new(expression(tokens, 6, depth + 1)?)),
        Token::Symbol(b"(") => Group(parenthesized(tokens, depth)?),
        _ => return Err(Error::Syntax),
    };
    if let Token::Symbol(operator @ (b"++" | b"--")) = tokens.peek() {
        let Read(variable) = left else { return Err(Error::Syntax) };
        tokens.next();
        left = Increment(variable, operator[0], false);
    }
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

    fn expect(&mut self, symbol: &[u8]) -> Result<(), Error> {
        if self.next() == Token::Symbol(symbol) {
            Ok(())
        } else {
            Err(Error::Syntax)
        }
    }

    fn next(&mut self) -> Token<'a> {
        if self.1 == 256 {
            return Token::Invalid;
        }
        self.1 += 1;
        while self.0.first().is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r')) {
            self.0 = &self.0[1..];
        }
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
            let pair = match self.0.get(1) {
                Some(b'=') => b"+-*/%^=<>!".contains(&first),
                Some(&second) => matches!(first, b'+' | b'-') && first == second,
                None => false,
            };
            let length = 1 + usize::from(pair);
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
    parentheses: usize,
    braces: usize,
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
            // The lexer recognizes quit as soon as its final delimiter arrives,
            // including while a block is still open.
            if !byte.is_ascii_lowercase()
                && self.statement.strip_suffix(b"quit").is_some_and(|prefix| {
                    prefix.last().is_none_or(|previous| !previous.is_ascii_lowercase())
                })
            {
                return Ok(true);
            }
            match byte {
                b'(' => self.parentheses += 1,
                b')' => self.parentheses = self.parentheses.saturating_sub(1),
                b'{' => self.braces += 1,
                b'}' => self.braces = self.braces.saturating_sub(1),
                b'\n' if self.parentheses == 0 && self.braces == 0 => return Ok(true),
                _ => (),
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
        if self.comment || self.quoted || self.parentheses != 0 || self.braces != 0 {
            Err(Error::Syntax)
        } else {
            Ok(self.take())
        }
    }
}
