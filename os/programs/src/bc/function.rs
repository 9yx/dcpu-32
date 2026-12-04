//! Function definitions and dynamically scoped call bindings.
use super::{Calculator, Emit, Error, Expression, Lexer, Number, Token, expression};
use super::alloc::{collections::BTreeMap, rc::Rc, vec::Vec};
use super::statement::{Context, Flow, Statement, statement_list};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Binding {
    Scalar(usize),
    Array(usize),
}

pub(super) enum Argument {
    Scalar(Expression),
    Array(usize),
}

enum Value {
    Scalar(Number),
    Array(BTreeMap<u32, Number>),
}

pub(super) struct Function {
    parameters: Vec<Binding>,
    locals: Vec<Binding>,
    body: Vec<Statement>,
}

impl Function {
    pub(super) fn parse(tokens: &mut Lexer<'_>) -> Result<(usize, Self), Error> {
        let index = identifier(tokens)?;
        tokens.expect(b"(")?;
        let parameters = if tokens.peek() == Token::Symbol(b")") {
            Vec::new()
        } else {
            bindings(tokens)?
        };
        tokens.expect(b")")?;
        tokens.expect(b"{")?;
        tokens.expect(b"\n")?;
        let locals = if tokens.peek() == Token::Name(b"auto") {
            tokens.next();
            let locals = bindings(tokens)?;
            if !matches!(tokens.next(), Token::Symbol(b";" | b"\n")) {
                return Err(Error::Syntax);
            }
            if locals.iter().any(|binding| parameters.contains(binding)) {
                return Err(Error::Syntax);
            }
            locals
        } else {
            Vec::new()
        };
        let body = statement_list(tokens, Token::Symbol(b"}"), 0, Context::function())?;
        Ok((index, Self { parameters, locals, body }))
    }
}

fn identifier(tokens: &mut Lexer<'_>) -> Result<usize, Error> {
    let Token::Name([letter]) = tokens.next() else { return Err(Error::Syntax) };
    Ok(usize::from(letter - b'a'))
}

fn bindings(tokens: &mut Lexer<'_>) -> Result<Vec<Binding>, Error> {
    let mut list = Vec::new();
    loop {
        let index = identifier(tokens)?;
        let binding = if tokens.peek() == Token::Symbol(b"[") {
            tokens.next();
            tokens.expect(b"]")?;
            Binding::Array(index)
        } else {
            Binding::Scalar(index)
        };
        if list.contains(&binding) {
            return Err(Error::Syntax);
        }
        list.push(binding);
        if tokens.peek() != Token::Symbol(b",") {
            return Ok(list);
        }
        tokens.next();
    }
}

pub(super) fn arguments(tokens: &mut Lexer<'_>, depth: u8) -> Result<Vec<Argument>, Error> {
    let mut list = Vec::new();
    if tokens.peek() != Token::Symbol(b")") {
        loop {
            let mut probe = *tokens;
            let array = identifier(&mut probe).ok().filter(|_| {
                probe.expect(b"[").is_ok() && probe.expect(b"]").is_ok()
            });
            let argument = if let Some(index) = array {
                *tokens = probe;
                Argument::Array(index)
            } else {
                Argument::Scalar(expression(tokens, 0, depth)?)
            };
            list.push(argument);
            if tokens.peek() != Token::Symbol(b",") {
                break;
            }
            tokens.next();
        }
    }
    tokens.expect(b")")?;
    Ok(list)
}

impl Calculator {
    pub(super) fn call_function(
        &mut self, index: usize, arguments: &[Argument], emit: &mut Emit<'_>,
    ) -> Result<Number, Error> {
        if self.call_depth == 32 {
            return Err(Error::Limit);
        }
        let Some(function) = self.functions[index].as_ref().map(Rc::clone) else {
            if self.math_library {
                return self.call_math(b'a' + index as u8, arguments, emit);
            }
            return Err(Error::Function);
        };
        if arguments.len() != function.parameters.len() {
            return Err(Error::Function);
        }

        // Resolve arguments in the caller's scope before installing any bindings.
        let mut frame = Vec::with_capacity(arguments.len() + function.locals.len());
        for (binding, argument) in function.parameters.iter().copied().zip(arguments) {
            let value = match (binding, argument) {
                (Binding::Scalar(_), Argument::Scalar(expression)) => Value::Scalar(self.evaluate(expression, emit)?),
                (Binding::Array(_), Argument::Array(index)) => Value::Array(self.arrays[*index].clone()),
                _ => return Err(Error::Function),
            };
            frame.push((binding, value));
        }
        for binding in function.locals.iter().copied() {
            let value = match binding {
                Binding::Scalar(_) => Value::Scalar(Number::integer(0)),
                Binding::Array(_) => Value::Array(BTreeMap::new()),
            };
            frame.push((binding, value));
        }

        for (binding, value) in &mut frame {
            self.swap_binding(*binding, value);
        }
        let previous_base = self.literal_base.replace(self.ibase);
        self.call_depth += 1;
        let result = self.run_list(&function.body, emit);
        self.call_depth -= 1;
        self.literal_base = previous_base;
        for (binding, value) in &mut frame {
            self.swap_binding(*binding, value);
        }
        match result? {
            Flow::Return(number) => Ok(number),
            _ => Ok(Number::integer(0)),
        }
    }

    fn call_math(
        &mut self, name: u8, arguments: &[Argument], emit: &mut Emit<'_>,
    ) -> Result<Number, Error> {
        match (name, arguments) {
            (b'a' | b'c' | b'e' | b'l' | b's', [Argument::Scalar(argument)]) => {
                let argument = self.evaluate(argument, emit)?;
                argument.math(name, self.scale)
            }
            (b'j', [Argument::Scalar(order), Argument::Scalar(argument)]) => {
                let order = self.evaluate(order, emit)?;
                let argument = self.evaluate(argument, emit)?;
                argument.bessel(&order, self.scale)
            }
            _ => Err(Error::Function),
        }
    }

    fn swap_binding(&mut self, binding: Binding, value: &mut Value) {
        use core::mem::swap;
        match (binding, value) {
            (Binding::Scalar(index), Value::Scalar(number)) => swap(&mut self.scalars[index], number),
            (Binding::Array(index), Value::Array(array)) => swap(&mut self.arrays[index], array),
            _ => unreachable!("checked assignment storage"),
        }
    }
}
