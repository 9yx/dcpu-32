//! Parse and execute blocks and control-flow statements.
use super::{Calculator, Error, Expression, Lexer, Output, Token, alloc::{boxed::Box, vec::Vec}, expression};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Flow {
    Next,
    Break,
}

pub(super) enum Statement<'a> {
    Expression(Expression<'a>),
    Text(&'a [u8]),
    Block(Vec<Self>),
    If(Expression<'a>, Box<Self>),
    Loop {
        initial: Option<Expression<'a>>,
        condition: Expression<'a>,
        increment: Option<Expression<'a>>,
        body: Box<Self>,
    },
    Break,
}

pub(super) fn statement_list<'a>(
    tokens: &mut Lexer<'a>, end: Token<'a>, depth: u8, in_loop: bool,
) -> Result<Vec<Statement<'a>>, Error> {
    let mut statements = Vec::new();
    loop {
        match tokens.peek() {
            token if token == end => {
                tokens.next();
                return Ok(statements);
            }
            Token::Symbol(b";" | b"\n") => {
                tokens.next();
            }
            _ => {
                statements.push(statement(tokens, depth, in_loop)?);
                if tokens.peek() != end && !matches!(tokens.peek(), Token::Symbol(b";" | b"\n")) {
                    return Err(Error::Syntax);
                }
            }
        }
    }
}

fn statement<'a>(tokens: &mut Lexer<'a>, depth: u8, in_loop: bool) -> Result<Statement<'a>, Error> {
    if depth == 64 {
        return Err(Error::Limit);
    }
    let depth = depth + 1;
    match tokens.peek() {
        Token::Text(text) => {
            tokens.next();
            Ok(Statement::Text(text))
        }
        Token::Symbol(b"{") => {
            tokens.next();
            Ok(Statement::Block(statement_list(tokens, Token::Symbol(b"}"), depth, in_loop)?))
        }
        Token::Name(b"break") if in_loop => {
            tokens.next();
            Ok(Statement::Break)
        }
        Token::Name(name @ (b"if" | b"while" | b"for")) => {
            tokens.next();
            tokens.expect(b"(")?;
            let initial = if name == b"for" {
                let initial = expression(tokens, 0, depth)?;
                tokens.expect(b";")?;
                Some(initial)
            } else {
                None
            };
            let condition = expression(tokens, 0, depth)?;
            let increment = if name == b"for" {
                tokens.expect(b";")?;
                Some(expression(tokens, 0, depth)?)
            } else {
                None
            };
            tokens.expect(b")")?;
            let body = Box::new(statement(tokens, depth, in_loop || name != b"if")?);
            if name == b"if" {
                Ok(Statement::If(condition, body))
            } else {
                Ok(Statement::Loop { initial, condition, increment, body })
            }
        }
        _ => Ok(Statement::Expression(expression(tokens, 0, depth)?)),
    }
}

impl Calculator {
    pub(super) fn run_list<'a>(
        &mut self, statements: &[Statement<'a>], emit: &mut impl FnMut(Output<'a>) -> Result<(), Error>,
    ) -> Result<Flow, Error> {
        for statement in statements {
            if self.run_statement(statement, emit)? == Flow::Break {
                return Ok(Flow::Break);
            }
        }
        Ok(Flow::Next)
    }

    fn run_statement<'a>(
        &mut self, statement: &Statement<'a>, emit: &mut impl FnMut(Output<'a>) -> Result<(), Error>,
    ) -> Result<Flow, Error> {
        match statement {
            Statement::Expression(expression) => {
                let value = self.evaluate(expression)?;
                if !matches!(expression, Expression::Assign(..)) {
                    emit(Output::Number(value.format(self.obase)))?;
                }
            }
            Statement::Text(text) => emit(Output::Text(text))?,
            Statement::Block(statements) => return self.run_list(statements, emit),
            Statement::Break => return Ok(Flow::Break),
            Statement::If(condition, body) => {
                if self.evaluate(condition)?.is_nonzero() {
                    return self.run_statement(body, emit);
                }
            }
            Statement::Loop { initial, condition, increment, body } => {
                if let Some(initial) = initial {
                    self.evaluate(initial)?;
                }
                while self.evaluate(condition)?.is_nonzero() {
                    if self.run_statement(body, emit)? == Flow::Break {
                        break;
                    }
                    if let Some(increment) = increment {
                        self.evaluate(increment)?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }
}
