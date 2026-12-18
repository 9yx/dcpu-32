use super::*;
use alloc::boxed::Box;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Word(String),
    Text(String),
    Num(f64),
    Pattern(String),
    Op(&'static str),
    End,
}

fn lex(mut s: &str) -> Result<Vec<Token>> {
    let mut tokens = Vec::new();
    while let Some(c) = s.chars().next() {
        s = &s[c.len_utf8()..];
        if c == '#' {
            s = s.trim_start_matches(|v| v != '\n');
            continue;
        }
        if c == '\\' && s.starts_with('\n') {
            s = &s[1..];
            continue;
        }
        if c != '\n' && c.is_whitespace() {
            continue;
        }
        let operand = matches!(
            tokens.last(),
            Some(Token::Word(_) | Token::Num(_) | Token::Text(_) | Token::Op(")" | "]"))
        );
        let token = if c == '"' || (c == '/' && !operand) {
            let mut out = String::new();
            loop {
                let Some(v) = s.chars().next() else {
                    return Err("unterminated literal");
                };
                s = &s[v.len_utf8()..];
                if v == c {
                    break;
                }
                if v == '\\' {
                    let esc = s.chars().next().ok_or(SYNTAX)?;
                    s = &s[esc.len_utf8()..];
                    let ch = match esc {
                        'n' => '\n',
                        't' => '\t',
                        'r' => '\r',
                        _ => {
                            if c == '/' && esc != '/' {
                                out.push('\\');
                            }
                            esc
                        }
                    };
                    out.push(ch);
                } else {
                    out.push(v);
                }
            }
            if c == '/' {
                Token::Pattern(out)
            } else {
                Token::Text(out)
            }
        } else if c.is_ascii_digit() || c == '.' {
            let mut n = c.to_string();
            while let Some(&v) = s.as_bytes().first() {
                if !(v.is_ascii_digit()
                    || matches!(v, b'.' | b'e' | b'E')
                    || (matches!(v, b'+' | b'-') && n.ends_with(['e', 'E'])))
                {
                    break;
                }
                n.push(v as char);
                s = &s[1..];
            }
            Token::Num(n.parse().map_err(|_| SYNTAX)?)
        } else if c.is_ascii_alphabetic() || c == '_' {
            let end = s
                .find(|v: char| !v.is_ascii_alphanumeric() && v != '_')
                .unwrap_or(s.len());
            let mut name = c.to_string();
            name.push_str(&s[..end]);
            s = &s[end..];
            Token::Word(name)
        } else {
            // Match compound operators before their single-character prefixes.
            let op = if c == '\n' {
                ";"
            } else {
                let op = [
                    "==", "!=", "<=", ">=", "!~", "++", "--", "+=", "-=", "*=", "/=", "&&", "||",
                    ">>", "(", ")", "{", "}", "[", "]", ";", ",", "$", "+", "-", "*", "/", "%",
                    "^", "=", "!", "~", "|", "<", ">", "?", ":",
                ]
                .into_iter()
                .find(|op| op.starts_with(c) && s.starts_with(&op[1..]))
                .ok_or(SYNTAX)?;
                s = &s[op.len() - 1..];
                op
            };
            Token::Op(op)
        };
        if tokens.len() >= 2048 {
            return Err("program too large");
        }
        tokens.push(token);
    }
    tokens.push(Token::End);
    Ok(tokens)
}

pub(super) enum Expr {
    Value(Value),
    Var(String),
    Array(String, Box<Expr>),
    Pattern(String),
    Call(String, Vec<Expr>),
    Unary(&'static str, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Get(String, Box<Expr>, bool),
    Choice(Box<Expr>, Box<Expr>, Box<Expr>),
}
pub(super) enum Stmt {
    Block(Vec<Stmt>),
    Eval(Expr),
    Print(bool, Vec<Expr>, Option<(Expr, bool)>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Loop(Expr, Option<Box<Expr>>, Box<Stmt>),
    For(String, String, Box<Stmt>),
    Next,
    Exit(Option<Expr>),
}
pub(super) enum When {
    Begin,
    End,
    Each(Option<Expr>),
}
pub(super) type Rules = Vec<(When, Stmt)>;

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    depth: usize,
}
impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at]
    }
    fn pop(&mut self) -> Result<Token> {
        let t = self.peek().clone();
        if t == Token::End {
            return Err(SYNTAX);
        }
        self.at += 1;
        Ok(t)
    }
    fn eat(&mut self, c: &'static str) -> bool {
        if self.peek() == &Token::Op(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn need(&mut self, c: &'static str) -> Result<()> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(SYNTAX)
        }
    }
    fn word(&mut self, w: &str) -> bool {
        if matches!(self.peek(),Token::Word(name) if name==w) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn name(&mut self) -> Result<String> {
        if let Token::Word(n) = self.pop()? {
            Ok(n)
        } else {
            Err(SYNTAX)
        }
    }
    fn end(&self) -> bool {
        matches!(self.peek(), Token::End | Token::Op(";" | "}"))
    }
    fn list(&mut self, print: bool) -> Result<Vec<Expr>> {
        let mut args = vec![];
        loop {
            args.push(self.expr(0, print)?);
            if !self.eat(",") {
                return Ok(args);
            }
        }
    }
    fn expr(&mut self, min: u8, print: bool) -> Result<Expr> {
        self.depth += 1;
        if self.depth > 32 {
            return Err("expression too deep");
        }
        let mut lhs = match self.pop()? {
            Token::Text(s) => Expr::Value(Value::Text(s)),
            Token::Pattern(s) => Expr::Pattern(s),
            Token::Num(n) => Expr::Value(Value::Num(n)),
            Token::Op("(") => {
                let e = self.expr(0, false)?;
                self.need(")")?;
                e
            }
            Token::Op(c @ ("$" | "!" | "+" | "-" | "++" | "--")) => {
                let prec = if c == "$" {
                    13
                } else if matches!(c, "++" | "--") {
                    12
                } else {
                    10
                };
                Expr::Unary(c, Box::new(self.expr(prec, print)?))
            }
            Token::Word(n) if n == "getline" => {
                let target = self.name()?;
                self.need("<")?;
                Expr::Get(target, Box::new(self.expr(6, false)?), false)
            }
            Token::Word(n) if self.eat("(") => {
                let args = if self.eat(")") {
                    vec![]
                } else {
                    let a = self.list(false)?;
                    self.need(")")?;
                    a
                };
                Expr::Call(n, args)
            }
            Token::Word(n) if self.eat("[") => {
                let k = self.expr(0, false)?;
                self.need("]")?;
                Expr::Array(n, Box::new(k))
            }
            Token::Word(n) if n == "length" => Expr::Call(n, vec![]),
            Token::Word(n) => Expr::Var(n),
            _ => return Err(SYNTAX),
        };
        let mut chain = 0;
        loop {
            let op = match self.peek() {
                Token::Op(c) => *c,
                Token::Word(w) if w == "else" => break,
                Token::Text(_) | Token::Num(_) | Token::Word(_) => "concat",
                _ => break,
            };
            let prec = match op {
                "=" | "+=" | "-=" | "*=" | "/=" => 1,
                "?" => 2,
                "||" => 3,
                "&&" => 4,
                "~" | "!~" | "|" => 5,
                ">" if print => break,
                "==" | "!=" | "<" | ">" | "<=" | ">=" => 6,
                "concat" | "$" | "(" => 7,
                "+" | "-" => 8,
                "*" | "/" | "%" => 9,
                "^" => 11,
                "++" | "--" => 12,
                _ => break,
            };
            if prec < min {
                break;
            }
            chain += 1;
            if chain > 48 {
                return Err("expression too long");
            }
            if prec != 7 {
                self.at += 1;
            }
            lhs = match op {
                "++" | "--" => {
                    Expr::Unary(if op == "++" { "post++" } else { "post--" }, Box::new(lhs))
                }
                "|" => {
                    if !self.word("getline") {
                        return Err(SYNTAX);
                    }
                    Expr::Get(self.name()?, Box::new(lhs), true)
                }
                "?" => {
                    let yes = self.expr(0, false)?;
                    self.need(":")?;
                    Expr::Choice(Box::new(lhs), Box::new(yes), Box::new(self.expr(2, print)?))
                }
                _ => {
                    let rhs = self.expr(
                        if matches!(prec, 1 | 11) {
                            prec
                        } else {
                            prec + 1
                        },
                        print,
                    )?;
                    Expr::Binary(
                        if prec == 7 { "concat" } else { op },
                        Box::new(lhs),
                        Box::new(rhs),
                    )
                }
            };
        }
        self.depth -= 1;
        Ok(lhs)
    }
    fn stmt(&mut self) -> Result<Stmt> {
        self.depth += 1;
        if self.depth > 32 {
            return Err("statement too deep");
        }
        while self.eat(";") {}
        let result = if self.eat("{") {
            let mut body = vec![];
            loop {
                while self.eat(";") {}
                if self.eat("}") {
                    break;
                }
                let st = self.stmt()?;
                if !self.end()
                    && !matches!(
                        st,
                        Stmt::Block(_) | Stmt::For(..) | Stmt::Loop(..) | Stmt::If(..)
                    )
                {
                    return Err(SYNTAX);
                }
                body.push(st);
            }
            Stmt::Block(body)
        } else if self.word("if") {
            let cond = self.condition()?;
            let yes = Box::new(self.stmt()?);
            let mark = self.at;
            while self.eat(";") {}
            let no = if self.word("else") {
                Some(Box::new(self.stmt()?))
            } else {
                self.at = mark;
                None
            };
            Stmt::If(cond, yes, no)
        } else if self.word("while") {
            Stmt::Loop(self.condition()?, None, Box::new(self.stmt()?))
        } else if self.word("for") {
            self.need("(")?;
            if matches!(self.tokens.get(self.at+1),Some(Token::Word(w)) if w=="in") {
                let key = self.name()?;
                self.at += 1;
                let array = self.name()?;
                self.need(")")?;
                Stmt::For(key, array, Box::new(self.stmt()?))
            } else {
                let mut block = vec![];
                if !self.eat(";") {
                    block.push(Stmt::Eval(self.expr(0, false)?));
                    self.need(";")?;
                }
                let condition = if self.eat(";") {
                    Expr::Value(Value::Num(1.))
                } else {
                    let e = self.expr(0, false)?;
                    self.need(";")?;
                    e
                };
                let update = if self.eat(")") {
                    None
                } else {
                    let e = self.expr(0, false)?;
                    self.need(")")?;
                    Some(Box::new(e))
                };
                block.push(Stmt::Loop(condition, update, Box::new(self.stmt()?)));
                Stmt::Block(block)
            }
        } else if self.word("exit") {
            Stmt::Exit(if self.end() {
                None
            } else {
                Some(self.expr(0, false)?)
            })
        } else if self.word("next") {
            Stmt::Next
        } else if self.word("print") || self.word("printf") {
            let fmt = matches!(&self.tokens[self.at-1],Token::Word(w) if w=="printf");
            let args = if self.end() || matches!(self.peek(), Token::Op(">" | ">>")) {
                vec![]
            } else {
                self.list(true)?
            };
            let dest = if self.eat(">") {
                Some((self.expr(0, false)?, false))
            } else if self.eat(">>") {
                Some((self.expr(0, false)?, true))
            } else {
                None
            };
            Stmt::Print(fmt, args, dest)
        } else {
            Stmt::Eval(self.expr(0, false)?)
        };
        self.depth -= 1;
        Ok(result)
    }
    fn condition(&mut self) -> Result<Expr> {
        self.need("(")?;
        let c = self.expr(0, false)?;
        self.need(")")?;
        Ok(c)
    }
}

pub(super) fn parse(text: &str) -> Result<Rules> {
    let mut p = Parser {
        tokens: lex(text)?,
        at: 0,
        depth: 0,
    };
    let mut rules = vec![];
    loop {
        while p.eat(";") {}
        if p.peek() == &Token::End {
            break;
        }
        let when = if p.word("BEGIN") {
            When::Begin
        } else if p.word("END") {
            When::End
        } else if p.peek() == &Token::Op("{") {
            When::Each(None)
        } else {
            When::Each(Some(p.expr(0, false)?))
        };
        let action = if p.end() && matches!(when, When::Each(Some(_))) {
            Stmt::Print(false, vec![], None)
        } else {
            if p.peek() != &Token::Op("{") {
                return Err(SYNTAX);
            }
            p.stmt()?
        };
        rules.push((when, action));
    }
    Ok(rules)
}
