//! Parse and execute blocks and control-flow statements.
use super::{Calculator, Emit, Error, Expression, Lexer, Number, Output, Token, alloc::{boxed::Box, vec::Vec}, expression};

#[derive(Clone, Copy, Default)]
pub(super) struct Context {
    in_loop: bool,
    in_function: bool,
}

impl Context {
    pub(super) fn function() -> Self {
        Self { in_loop: false, in_function: true }
    }
}

pub(super) enum Flow {
    Next,
    Break,
    Return(Number),
}

pub(super) enum Statement {
    Expression(Expression),
    Text(Box<[u8]>),
    Block(Vec<Self>),
    If(Expression, Box<Self>),
    Loop {
        initial: Option<Expression>,
        condition: Expression,
        increment: Option<Expression>,
        body: Box<Self>,
    },
    Break,
    Return(Option<Expression>),
}

pub(super) fn statement_list<'a>(
    tokens: &mut Lexer<'a>, end: Token<'a>, depth: u8, context: Context,
) -> Result<Vec<Statement>, Error> {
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
                statements.push(statement(tokens, depth, context)?);
                if tokens.peek() != end && !matches!(tokens.peek(), Token::Symbol(b";" | b"\n")) {
                    return Err(Error::Syntax);
                }
            }
        }
    }
}

fn statement(tokens: &mut Lexer<'_>, depth: u8, context: Context) -> Result<Statement, Error> {
    if depth == 64 {
        return Err(Error::Limit);
    }
    let depth = depth + 1;
    match tokens.peek() {
        Token::Text(text) => {
            tokens.next();
            Ok(Statement::Text(text.into()))
        }
        Token::Symbol(b"{") => {
            tokens.next();
            Ok(Statement::Block(statement_list(tokens, Token::Symbol(b"}"), depth, context)?))
        }
        Token::Name(b"break") if context.in_loop => {
            tokens.next();
            Ok(Statement::Break)
        }
        Token::Name(b"return") if context.in_function => {
            tokens.next();
            let value = if tokens.peek() == Token::Symbol(b"(") {
                tokens.next();
                let value = if tokens.peek() == Token::Symbol(b")") {
                    None
                } else {
                    Some(expression(tokens, 0, depth)?)
                };
                tokens.expect(b")")?;
                value
            } else {
                None
            };
            Ok(Statement::Return(value))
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
            let body_context = Context { in_loop: context.in_loop || name != b"if", ..context };
            let body = Box::new(statement(tokens, depth, body_context)?);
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
    pub(super) fn run_list(
        &mut self, statements: &[Statement], emit: &mut Emit<'_>,
    ) -> Result<Flow, Error> {
        for statement in statements {
            let flow = self.run_statement(statement, emit)?;
            if !matches!(flow, Flow::Next) {
                return Ok(flow);
            }
        }
        Ok(Flow::Next)
    }

    fn run_statement(
        &mut self, statement: &Statement, emit: &mut Emit<'_>,
    ) -> Result<Flow, Error> {
        match statement {
            Statement::Expression(expression) => {
                let value = self.evaluate(expression, emit)?;
                if !matches!(expression, Expression::Assign(..)) {
                    emit(Output::Number(value.format(self.obase)))?;
                }
            }
            Statement::Text(text) => emit(Output::Text(text))?,
            Statement::Block(statements) => return self.run_list(statements, emit),
            Statement::Break => return Ok(Flow::Break),
            Statement::Return(value) => {
                let value = match value {
                    Some(value) => self.evaluate(value, emit)?,
                    None => Number::integer(0),
                };
                return Ok(Flow::Return(value));
            }
            Statement::If(condition, body) => {
                if self.evaluate(condition, emit)?.is_nonzero() {
                    return self.run_statement(body, emit);
                }
            }
            Statement::Loop { initial, condition, increment, body } => {
                if let Some(initial) = initial {
                    self.evaluate(initial, emit)?;
                }
                while self.evaluate(condition, emit)?.is_nonzero() {
                    match self.run_statement(body, emit)? {
                        Flow::Next => (),
                        Flow::Break => break,
                        result @ Flow::Return(_) => return Ok(result),
                    }
                    if let Some(increment) = increment {
                        self.evaluate(increment, emit)?;
                    }
                }
            }
        }
        Ok(Flow::Next)
    }
}
