//! Byte-oriented macro expansion. The caller owns files, subprocesses and output.
extern crate alloc;
use alloc::{collections::BTreeMap, string::ToString, vec, vec::Vec};
use core::mem;

type Bytes = Vec<u8>;
pub type Result<T> = core::result::Result<T, &'static [u8]>;
pub const LIMIT: usize = 64 * 1024;
const FULL: &[u8] = b"expansion limit exceeded";
const INVALID: &[u8] = b"invalid argument";

pub trait Host {
    fn load(&mut self, path: &[u8]) -> Result<Bytes>;
    fn write(&mut self, fd: i32, data: &[u8]) -> Result<()>;
    fn command(&mut self, command: &[u8]) -> Result<i32>;
    fn temporary(&mut self, template: &mut [u8]) -> Result<()>;
}

#[derive(Clone)]
enum Definition {
    Builtin(&'static [u8]),
    Text(Bytes),
}

struct Call {
    name: Bytes,
    definition: Definition,
    args: Vec<Bytes>,
    nesting: usize,
    leading: bool,
}

pub struct Processor {
    names: BTreeMap<Bytes, Vec<Definition>>,
    quote: (Bytes, Bytes),
    comment: (Bytes, Bytes),
    streams: [Bytes; 10],
    diversion: i32,
    wrap: Bytes,
    status: i32,
    exit: Option<i32>,
    sync: bool,
    budget: usize,
}

fn number(value: &[u8]) -> Result<i32> {
    core::str::from_utf8(value.trim_ascii())
        .ok()
        .and_then(|s| s.parse().ok())
        .ok_or(INVALID)
}

fn append(to: &mut Bytes, data: &[u8]) -> Result<()> {
    if to.len() + data.len() > LIMIT {
        return Err(FULL);
    }
    to.extend_from_slice(data);
    Ok(())
}

fn take(input: &mut Bytes, delimiter: &[u8]) -> bool {
    if delimiter.is_empty() || !input.iter().rev().take(delimiter.len()).eq(delimiter) {
        return false;
    }
    input.truncate(input.len() - delimiter.len());
    true
}

impl Definition {
    fn accepts_bare_name(&self) -> bool {
        match self {
            Self::Text(_) => true,
            Self::Builtin(op) => matches!(
                *op,
                b"divert"
                    | b"dnl"
                    | b"changequote"
                    | b"changecom"
                    | b"dumpdef"
                    | b"shift"
                    | b"undivert"
                    | b"divnum"
                    | b"errprint"
                    | b"m4wrap"
                    | b"m4exit"
                    | b"sysval"
            ),
        }
    }
}

impl Default for Processor {
    fn default() -> Self {
        let builtins: &[&[u8]] = &[
            b"define",
            b"pushdef",
            b"popdef",
            b"undefine",
            b"ifdef",
            b"ifelse",
            b"defn",
            b"dnl",
            b"changequote",
            b"changecom",
            b"eval",
            b"expr",
            b"incr",
            b"decr",
            b"len",
            b"index",
            b"substr",
            b"translit",
            b"shift",
            b"include",
            b"sinclude",
            b"divert",
            b"divnum",
            b"undivert",
            b"syscmd",
            b"sysval",
            b"errprint",
            b"dumpdef",
            b"m4exit",
            b"m4wrap",
            b"maketemp",
            b"mkstemp",
        ];
        Self {
            names: builtins
                .iter()
                .map(|&name| (name.to_vec(), vec![Definition::Builtin(name)]))
                .collect(),
            quote: (b"`".to_vec(), b"'".to_vec()),
            comment: (b"#".to_vec(), b"\n".to_vec()),
            streams: Default::default(),
            diversion: 0,
            wrap: vec![],
            status: 0,
            exit: None,
            sync: false,
            budget: 2 * LIMIT,
        }
    }
}

impl Processor {
    pub fn run<'a>(
        &mut self,
        host: &mut impl Host,
        args: impl Iterator<Item = &'a [u8]>,
    ) -> Result<i32> {
        let mut args = args.peekable();
        let mut options = true;
        let mut files = false;
        while let Some(arg) = args.next() {
            if options && arg.len() > 1 && arg[0] == b'-' {
                match arg {
                    b"--" => options = false,
                    b"-s" => self.sync = true,
                    [b'-', op @ (b'D' | b'U'), tail @ ..] => {
                        let value = if tail.is_empty() {
                            args.next().ok_or(INVALID)?
                        } else {
                            tail
                        };
                        if *op == b'U' {
                            self.names.remove(value);
                        } else {
                            let mut pair = value.splitn(2, |&b| b == b'=');
                            let name = pair.next().unwrap();
                            self.define(name, pair.next().unwrap_or_default(), false)?;
                        }
                    }
                    _ => return Err(b"usage: m4 [-s] [-D name[=value]] [-U name] [file ...]"),
                }
            } else {
                self.file(host, arg)?;
                files = true;
                if self.exit.is_some() {
                    break;
                }
            }
        }
        if !files {
            self.file(host, b"-")?;
        }
        while self.exit.is_none() && !self.wrap.is_empty() {
            let text = mem::take(&mut self.wrap);
            self.scan(host, text)?;
        }
        self.diversion = 0;
        if self.exit.unwrap_or(0) == 0 {
            for n in 1..10 {
                self.undivert(n)?;
            }
        }
        self.flush(host)?;
        Ok(self.exit.unwrap_or(0))
    }

    fn file(&mut self, host: &mut impl Host, file: &[u8]) -> Result<()> {
        let text = host.load(file)?;
        if self.sync {
            self.emit(b"#line 1 \"")?;
            self.emit(file)?;
            self.emit(b"\"\n")?;
        }
        self.scan(host, text)?;
        self.flush(host)
    }

    fn define(&mut self, name: &[u8], text: &[u8], push: bool) -> Result<()> {
        if name.is_empty() {
            return Err(INVALID);
        }
        let stack = self.names.entry(name.to_vec()).or_default();
        if !push {
            stack.pop();
        }
        stack.push(Definition::Text(text.to_vec()));
        Ok(())
    }

    fn emit(&mut self, text: &[u8]) -> Result<()> {
        if let Some(out) = self.streams.get_mut(self.diversion as usize) {
            append(out, text)?;
        }
        Ok(())
    }

    fn flush(&mut self, host: &mut impl Host) -> Result<()> {
        if !self.streams[0].is_empty() {
            host.write(1, &self.streams[0])?;
            self.streams[0].clear();
        }
        Ok(())
    }

    fn undivert(&mut self, n: i32) -> Result<()> {
        if (1..=9).contains(&n) && n != self.diversion {
            let text = mem::take(&mut self.streams[n as usize]);
            self.emit(&text)?;
        }
        Ok(())
    }

    // Keep unread bytes in reverse order. A replacement can form a token
    // or an argument list together with the original input that follows it.
    fn scan(&mut self, host: &mut impl Host, mut input: Bytes) -> Result<()> {
        input.reverse();
        let mut calls: Vec<Call> = vec![];
        let mut token = vec![];
        while let Some(&first) = input.last() {
            token.clear();
            if let Some(call) = calls.last_mut() {
                if call.leading && first.is_ascii_whitespace() {
                    input.pop();
                    continue;
                }
                call.leading = false;
            }
            if take(&mut input, &self.quote.0) {
                let mut depth = 1;
                loop {
                    if take(&mut input, &self.quote.1) {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                        token.extend(&self.quote.1);
                    } else if take(&mut input, &self.quote.0) {
                        depth += 1;
                        token.extend(&self.quote.0);
                    } else {
                        token.push(input.pop().ok_or(b"unclosed quote".as_slice())?);
                    }
                }
            } else if take(&mut input, &self.comment.0) {
                token.extend(&self.comment.0);
                while !input.is_empty() {
                    if take(&mut input, &self.comment.1) {
                        token.extend(&self.comment.1);
                        break;
                    }
                    token.push(input.pop().unwrap());
                }
            } else if first.is_ascii_alphabetic() || first == b'_' {
                while input
                    .last()
                    .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                {
                    token.push(input.pop().unwrap());
                }
                if let Some(definition) = self
                    .names
                    .get(&token)
                    .and_then(|s| s.last())
                    .filter(|def| input.last() == Some(&b'(') || def.accepts_bare_name())
                    .cloned()
                {
                    if calls.len() >= 64 {
                        return Err(FULL);
                    }
                    let parens = take(&mut input, b"(");
                    let call = Call {
                        name: mem::take(&mut token),
                        definition,
                        args: vec![],
                        nesting: 0,
                        leading: true,
                    };
                    if parens {
                        calls.push(Call {
                            args: vec![vec![]],
                            ..call
                        });
                    } else {
                        self.expand(host, call, &mut input)?;
                        if self.exit.is_some() {
                            return Ok(());
                        }
                    }
                    continue;
                }
            } else {
                input.pop();
                if let Some(call) = calls.last_mut() {
                    match first {
                        b'(' => call.nesting += 1,
                        b')' if call.nesting == 0 => {
                            self.expand(host, calls.pop().unwrap(), &mut input)?;
                            if self.exit.is_some() {
                                return Ok(());
                            }
                            continue;
                        }
                        b')' => call.nesting -= 1,
                        b',' if call.nesting == 0 => {
                            if call.args.len() >= 1024 {
                                return Err(FULL);
                            }
                            call.args.push(vec![]);
                            call.leading = true;
                            continue;
                        }
                        _ => (),
                    }
                }
                token.push(first);
            }
            if let Some(call) = calls.last_mut() {
                append(call.args.last_mut().unwrap(), &token)?;
            } else {
                self.emit(&token)?;
            }
        }
        if !calls.is_empty() {
            return Err(b"unclosed argument list");
        }
        Ok(())
    }
    fn quoted(&self, out: &mut Bytes, text: &[u8]) -> Result<()> {
        append(out, &self.quote.0)?;
        append(out, text)?;
        append(out, &self.quote.1)
    }

    fn join(&self, out: &mut Bytes, args: &[Bytes], quote: bool) -> Result<()> {
        for (i, arg) in args.iter().enumerate() {
            if i > 0 {
                append(out, b",")?;
            }
            if quote {
                self.quoted(out, arg)?;
            } else {
                append(out, arg)?;
            }
        }
        Ok(())
    }

    fn expand(&mut self, host: &mut impl Host, call: Call, input: &mut Bytes) -> Result<()> {
        self.budget = self.budget.checked_sub(64).ok_or(FULL)?;
        let args = &call.args;
        let arg = |i: usize| args.get(i).map(Vec::as_slice).unwrap_or_default();
        let a = arg(0);
        let b = arg(1);
        let c = arg(2);
        let mut out = vec![];
        match call.definition {
            Definition::Text(body) => {
                let mut bytes = body.into_iter().peekable();
                while let Some(byte) = bytes.next() {
                    if byte == b'$' {
                        let value = match bytes.peek() {
                            Some(b'0') => call.name.as_slice(),
                            Some(d @ b'1'..=b'9') => arg((d - b'1') as usize),
                            Some(b'#') => {
                                append(&mut out, args.len().to_string().as_bytes())?;
                                b""
                            }
                            Some(x @ (b'*' | b'@')) => {
                                self.join(&mut out, args, *x == b'@')?;
                                b""
                            }
                            _ => {
                                append(&mut out, b"$")?;
                                continue;
                            }
                        };
                        bytes.next();
                        append(&mut out, value)?;
                    } else {
                        append(&mut out, &[byte])?;
                    }
                }
            }
            Definition::Builtin(op) => match op {
                b"define" | b"pushdef" => self.define(a, b, op == b"pushdef")?,
                b"undefine" | b"popdef" => {
                    for name in args {
                        if op == b"undefine"
                            || self.names.get_mut(name).is_some_and(|s| {
                                s.pop();
                                s.is_empty()
                            })
                        {
                            self.names.remove(name);
                        }
                    }
                }
                b"ifdef" => out.extend(if self.names.contains_key(a) { b } else { c }),
                b"ifelse" => {
                    let mut rest = args.as_slice();
                    while let [left, right, yes, tail @ ..] = rest {
                        if left == right {
                            out.extend(yes);
                            break;
                        }
                        if let [no] = tail {
                            out.extend(no);
                            break;
                        }
                        rest = tail;
                    }
                }
                b"defn" => {
                    for name in args {
                        if let Some(Definition::Text(text)) =
                            self.names.get(name).and_then(|s| s.last())
                        {
                            self.quoted(&mut out, text)?;
                        }
                    }
                }
                b"dnl" => while input.pop().is_some_and(|ch| ch != b'\n') {},
                b"changequote" => {
                    self.quote = match args.len() {
                        0 => (b"`".to_vec(), b"'".to_vec()),
                        1 => (a.to_vec(), a.to_vec()),
                        _ => (a.to_vec(), b.to_vec()),
                    }
                }
                b"changecom" => {
                    self.comment = (
                        a.to_vec(),
                        if b.is_empty() {
                            b"\n".to_vec()
                        } else {
                            b.to_vec()
                        },
                    )
                }
                b"len" => out = a.len().to_string().into_bytes(),
                b"index" => {
                    let n = if b.is_empty() {
                        0
                    } else {
                        a.windows(b.len())
                            .position(|s| s == b)
                            .map_or(-1, |i| i as i32)
                    };
                    out = n.to_string().into_bytes();
                }
                b"substr" => {
                    let start = number(b)? as usize;
                    let len = if c.is_empty() {
                        a.len()
                    } else {
                        number(c)?.max(0) as usize
                    };
                    out.extend(a.iter().skip(start).take(len));
                }
                b"translit" => {
                    for ch in a {
                        match b.iter().position(|v| v == ch) {
                            None => out.push(*ch),
                            Some(i) => {
                                if let Some(replacement) = c.get(i) {
                                    out.push(*replacement);
                                }
                            }
                        }
                    }
                }
                b"shift" => self.join(&mut out, args.get(1..).unwrap_or_default(), true)?,
                b"incr" => out = number(a)?.wrapping_add(1).to_string().into_bytes(),
                b"decr" => out = number(a)?.wrapping_sub(1).to_string().into_bytes(),
                b"eval" | b"expr" => {
                    let n = crate::shell::integer_expression(a).map_err(|_| INVALID)?;
                    let radix = if b.is_empty() { 10 } else { number(b)? };
                    let width = if c.is_empty() { 0 } else { number(c)? };
                    if !(2..=36).contains(&radix) || !(0..=4096).contains(&width) {
                        return Err(INVALID);
                    }
                    let mut v = n.unsigned_abs();
                    loop {
                        out.push(
                            b"0123456789abcdefghijklmnopqrstuvwxyz"[(v % radix as u32) as usize],
                        );
                        v /= radix as u32;
                        if v == 0 {
                            break;
                        }
                    }
                    out.resize(out.len().max(width as usize), b'0');
                    if n < 0 {
                        out.push(b'-');
                    }
                    out.reverse();
                }
                b"include" | b"sinclude" => match host.load(a) {
                    Ok(data) => out = data,
                    Err(_) if op == b"sinclude" => (),
                    Err(e) => return Err(e),
                },
                b"divert" => self.diversion = if a.is_empty() { 0 } else { number(a)? },
                b"divnum" => out = self.diversion.to_string().into_bytes(),
                b"undivert" => {
                    if args.is_empty() {
                        for n in 1..10 {
                            self.undivert(n)?;
                        }
                    } else {
                        for n in args {
                            self.undivert(number(n)?)?;
                        }
                    }
                }
                b"syscmd" => {
                    self.flush(host)?;
                    self.status = host.command(a)?;
                }
                b"sysval" => out = self.status.to_string().into_bytes(),
                b"errprint" => {
                    self.flush(host)?;
                    host.write(2, a)?;
                }
                b"dumpdef" => {
                    for (name, stack) in &self.names {
                        if args.is_empty() || args.contains(name) {
                            let text = match stack.last().unwrap() {
                                Definition::Text(s) => s.as_slice(),
                                Definition::Builtin(s) => s,
                            };
                            for part in [name.as_slice(), b":\t", text, b"\n"] {
                                host.write(2, part)?;
                            }
                        }
                    }
                }
                b"m4exit" => self.exit = Some(if a.is_empty() { 0 } else { number(a)? & 255 }),
                b"m4wrap" => append(&mut self.wrap, a)?,
                b"maketemp" | b"mkstemp" => {
                    out = a.to_vec();
                    host.temporary(&mut out)?;
                }
                _ => unreachable!(),
            },
        }
        self.budget = self.budget.checked_sub(out.len()).ok_or(FULL)?;
        if input.len() + out.len() > LIMIT {
            return Err(FULL);
        }
        input.extend(out.into_iter().rev());
        Ok(())
    }
}

#[cfg(test)]
mod tests;
