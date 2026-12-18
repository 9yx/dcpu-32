//! AWK rules and record processing. Files and processes belong to the guest adapter.
extern crate alloc;
use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use dcpu32_user::regex::{MatchOptions, Regex, Syntax};
mod parse;
use parse::{Expr, Stmt, When};

pub type Result<T> = core::result::Result<T, &'static str>;
const SYNTAX: &str = "invalid program";
const LIMIT: &str = "resource limit exceeded";
pub trait Host {
    fn print(&mut self, output: Option<(&str, bool)>, text: &str) -> Result<()>;
    fn getline(&mut self, name: &str, pipe: bool) -> Result<Option<String>>;
    fn close(&mut self, name: &str) -> Result<i32>;
}

#[derive(Clone, Default)]
enum Value {
    #[default]
    Empty,
    Num(f64),
    Text(String),
    Input(String),
}
impl Value {
    fn string(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Num(n) => n.to_string(),
            Self::Text(s) | Self::Input(s) => s.clone(),
        }
    }
    fn numeric(&self) -> Option<f64> {
        match self {
            Self::Num(n) => Some(*n),
            Self::Empty => Some(0.),
            Self::Input(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
    fn num(&self) -> f64 {
        if let Some(n) = self.numeric() {
            return n;
        }
        let s = match self {
            Self::Input(s) | Self::Text(s) => s.trim_start(),
            _ => return 0.,
        };
        let mut end = 0;
        for (i, c) in s.char_indices() {
            if !(c.is_ascii_digit()
                || c == '.'
                || matches!(c, 'e' | 'E')
                || matches!(c, '+' | '-') && (i == 0 || s[..i].ends_with(['e', 'E'])))
            {
                break;
            }
            end = i + 1;
        }
        s[..end].parse().unwrap_or(0.)
    }
    fn truth(&self) -> bool {
        self.numeric()
            .map_or_else(|| !self.string().is_empty(), |n| n != 0.)
    }
    fn boolean(b: bool) -> Self {
        Self::Num(if b { 1. } else { 0. })
    }
}

fn regex(pattern: &str) -> Result<Regex> {
    Regex::compile(pattern.as_bytes(), Syntax::Extended { minimal: false })
        .map_err(|_| "invalid regular expression")
}
fn matches(pattern: &str, text: &str) -> Result<bool> {
    regex(pattern)?
        .matcher()
        .map_err(|_| LIMIT)?
        .is_match(text.as_bytes(), Default::default())
        .map_err(|_| LIMIT)
}
fn split<'a>(line: &'a str, fs: &str) -> Result<Vec<&'a str>> {
    if line.is_empty() {
        return Ok(vec![]);
    }
    let mut fields = Vec::new();
    if fs == " " {
        fields.extend(line.split_ascii_whitespace().take(4097));
    } else if fs.is_empty() {
        fields.extend(line.split("").filter(|s| !s.is_empty()).take(4097));
    } else if fs.chars().count() == 1 {
        fields.extend(line.split(fs).take(4097));
    } else {
        let re = regex(fs)?;
        let mut matcher = re.matcher().map_err(|_| LIMIT)?;
        let (mut start, mut from) = (0, 0);
        while from < line.len() {
            let Some(m) = matcher
                .find_longest(
                    &line.as_bytes()[from..],
                    MatchOptions {
                        not_beginning_of_line: from > 0,
                        ..Default::default()
                    },
                )
                .map_err(|_| LIMIT)?
            else {
                break;
            };
            if m.is_empty() {
                from += m.start + 1;
                continue;
            }
            fields.push(
                line.get(start..from + m.start)
                    .ok_or("invalid UTF-8 separator")?,
            );
            if fields.len() > 4096 {
                return Err(LIMIT);
            }
            from += m.end;
            start = from;
        }
        fields.push(line.get(start..).ok_or("invalid UTF-8 separator")?);
    }
    if fields.len() > 4096 {
        return Err(LIMIT);
    }
    Ok(fields)
}

enum Place {
    Name(String),
    Key(String, String),
    Field(usize),
}
#[derive(PartialEq)]
enum Flow {
    Run,
    Next,
    Exit,
}

pub struct Program {
    rules: parse::Rules,
    state: State,
}
#[derive(Default)]
struct State {
    vars: BTreeMap<String, Value>,
    arrays: BTreeMap<String, BTreeMap<String, Value>>,
    fields: Vec<Value>,
    status: i32,
    steps: usize,
}
impl Program {
    pub fn new(source: &str) -> Result<Self> {
        let mut state = State::default();
        for (key, value) in [("FS", " "), ("OFS", " "), ("ORS", "\n")] {
            state.set(key, Value::Text(value.into()));
        }
        for key in ["NR", "FNR", "NF"] {
            state.set(key, Value::Num(0.));
        }
        Ok(Self {
            rules: parse::parse(source)?,
            state,
        })
    }
    pub fn assign(&mut self, name: &str, value: &str) -> Result<()> {
        if name.is_empty()
            || !name
                .bytes()
                .enumerate()
                .all(|(i, b)| b == b'_' || b.is_ascii_alphabetic() || i > 0 && b.is_ascii_digit())
        {
            return Err("invalid assignment");
        }
        self.state.set(name, Value::Input(value.into()));
        Ok(())
    }
    pub fn begin(&mut self, host: &mut impl Host) -> Result<bool> {
        let mut read = false;
        for (when, body) in &self.rules {
            match when {
                When::Begin => {
                    if self.state.execute(body, host)? == Flow::Exit {
                        return Ok(false);
                    }
                }
                _ => read = true,
            }
        }
        Ok(read)
    }
    pub fn file(&mut self, path: &str) {
        self.state.set("FILENAME", Value::Text(path.into()));
        self.state.set("FNR", Value::Num(0.));
    }
    pub fn record(&mut self, line: &str, host: &mut impl Host) -> Result<bool> {
        let st = &mut self.state;
        st.steps = 0;
        for name in ["NR", "FNR"] {
            st.set(name, Value::Num(st.var(name).num() + 1.));
        }
        st.record(line)?;
        for (when, body) in &self.rules {
            if let When::Each(condition) = when {
                if let Some(c) = condition {
                    if !st.eval(c, host)?.truth() {
                        continue;
                    }
                }
                match st.execute(body, host)? {
                    Flow::Run => (),
                    Flow::Next => break,
                    Flow::Exit => return Ok(false),
                }
            }
        }
        Ok(true)
    }
    pub fn end(mut self, host: &mut impl Host) -> Result<i32> {
        self.state.steps = 0;
        for (when, body) in &self.rules {
            if matches!(when, When::End) && self.state.execute(body, host)? == Flow::Exit {
                break;
            }
        }
        Ok(self.state.status)
    }
}
impl State {
    fn var(&self, key: &str) -> Value {
        self.vars.get(key).cloned().unwrap_or_default()
    }
    fn set(&mut self, key: &str, v: Value) {
        self.vars.insert(key.into(), v);
    }
    fn record(&mut self, line: &str) -> Result<()> {
        self.fields.clear();
        self.fields.push(Value::Input(line.into()));
        for s in split(line, &self.var("FS").string())? {
            self.fields.push(Value::Input(s.into()));
        }
        self.set("NF", Value::Num((self.fields.len() - 1) as f64));
        Ok(())
    }
    fn place(&mut self, e: &Expr, host: &mut impl Host) -> Result<Place> {
        Ok(match e {
            Expr::Var(n) => Place::Name(n.clone()),
            Expr::Array(n, k) => Place::Key(n.clone(), self.eval(k, host)?.string()),
            Expr::Unary("$", idx) => {
                let i = self.eval(idx, host)?.num();
                if !(0.0..=4096.0).contains(&i) {
                    return Err("invalid field");
                }
                Place::Field(i as usize)
            }
            _ => return Err("expected variable"),
        })
    }
    fn get(&self, key: &Place) -> Value {
        match key {
            Place::Name(n) => self.var(n),
            Place::Key(n, k) => self
                .arrays
                .get(n)
                .and_then(|a| a.get(k))
                .cloned()
                .unwrap_or_default(),
            Place::Field(i) => self.fields.get(*i).cloned().unwrap_or_default(),
        }
    }
    fn put(&mut self, key: Place, v: Value) -> Result<()> {
        match key {
            Place::Name(n) if n != "NF" => self.set(&n, v),
            Place::Key(n, k) => {
                let map = self.arrays.entry(n).or_default();
                if map.len() >= 2048 && !map.contains_key(&k) {
                    return Err(LIMIT);
                }
                map.insert(k, v);
            }
            Place::Field(0) => self.record(&v.string())?,
            other => {
                if let Place::Field(i) = other {
                    if self.fields.len() <= i {
                        self.fields.resize(i + 1, Value::Empty);
                    }
                    self.fields[i] = v;
                } else {
                    if !(0.0..=4096.0).contains(&v.num()) {
                        return Err("invalid NF");
                    }
                    self.fields.resize(v.num() as usize + 1, Value::Empty);
                }
                let line = self.fields[1..]
                    .iter()
                    .map(Value::string)
                    .collect::<Vec<_>>()
                    .join(&self.var("OFS").string());
                self.fields[0] = Value::Input(line);
                self.set("NF", Value::Num((self.fields.len() - 1) as f64));
            }
        }
        Ok(())
    }
    fn eval(&mut self, e: &Expr, host: &mut impl Host) -> Result<Value> {
        self.steps += 1;
        if self.steps > 100000 {
            return Err(LIMIT);
        }
        Ok(match e {
            Expr::Value(v) => v.clone(),
            Expr::Pattern(p) => Value::boolean(matches(p, &self.get(&Place::Field(0)).string())?),
            Expr::Var(_) | Expr::Array(..) | Expr::Unary("$", _) => {
                let key = self.place(e, host)?;
                self.get(&key)
            }
            Expr::Get(name, path, pipe) => {
                let source = self.eval(path, host)?.string();
                match host.getline(&source, *pipe) {
                    Ok(Some(s)) => {
                        self.set(name, Value::Input(s));
                        Value::Num(1.)
                    }
                    Ok(None) => Value::Num(0.),
                    Err(_) => Value::Num(-1.),
                }
            }
            Expr::Choice(test, yes, no) => {
                let selected = if self.eval(test, host)?.truth() {
                    yes
                } else {
                    no
                };
                self.eval(selected, host)?
            }
            Expr::Unary(op @ ("++" | "--" | "post++" | "post--"), x) => {
                let key = self.place(x, host)?;
                let old = self.get(&key).num();
                let new = old
                    + if matches!(*op, "++" | "post++") {
                        1.
                    } else {
                        -1.
                    };
                self.put(key, Value::Num(new))?;
                Value::Num(if matches!(*op, "post++" | "post--") {
                    old
                } else {
                    new
                })
            }
            Expr::Unary(op, x) => {
                let a = self.eval(x, host)?;
                match *op {
                    "!" => Value::boolean(!a.truth()),
                    "-" => Value::Num(-a.num()),
                    _ => Value::Num(a.num()),
                }
            }
            Expr::Binary(op @ ("=" | "+=" | "-=" | "*=" | "/="), l, r) => {
                let key = self.place(l, host)?;
                let rhs = self.eval(r, host)?;
                let value = if *op == "=" {
                    rhs
                } else {
                    binary(*op, self.get(&key), rhs)?
                };
                self.put(key, value.clone())?;
                value
            }
            Expr::Binary(op, l, r) => {
                let left = self.eval(l, host)?;
                match *op {
                    "&&" => Value::boolean(left.truth() && self.eval(r, host)?.truth()),
                    "||" => Value::boolean(left.truth() || self.eval(r, host)?.truth()),
                    "~" | "!~" => {
                        let pat = if let Expr::Pattern(s) = r.as_ref() {
                            s.clone()
                        } else {
                            self.eval(r, host)?.string()
                        };
                        Value::boolean(matches(&pat, &left.string())? == (*op == "~"))
                    }
                    _ => binary(*op, left, self.eval(r, host)?)?,
                }
            }
            Expr::Call(name, args) => {
                let mut v = self.arguments(args, host)?;
                if name == "length" && v.is_empty() {
                    v.push(self.get(&Place::Field(0)));
                }
                match (name.as_str(), v.as_slice()) {
                    ("close", [s]) => Value::Num(host.close(&s.string())? as f64),
                    ("length", [s]) => Value::Num(s.string().chars().count() as f64),
                    ("substr", [s, i] | [s, i, _]) => Value::Text(
                        s.string()
                            .chars()
                            .skip((i.num() as usize).saturating_sub(1))
                            .take(v.get(2).map_or(usize::MAX, |n| n.num() as usize))
                            .collect(),
                    ),
                    ("index", [s, t]) => {
                        let s = s.string();
                        Value::Num(
                            s.find(&t.string())
                                .map_or(0, |i| s[..i].chars().count() + 1)
                                as f64,
                        )
                    }
                    ("toupper", [s]) => Value::Text(s.string().to_uppercase()),
                    ("tolower", [s]) => Value::Text(s.string().to_lowercase()),
                    ("sqrt", [x]) => Value::Num(libm::sqrt(x.num())),
                    ("int", [x]) => Value::Num(libm::trunc(x.num())),
                    ("sin", [x]) => Value::Num(libm::sin(x.num())),
                    ("cos", [x]) => Value::Num(libm::cos(x.num())),
                    ("log", [x]) => Value::Num(libm::log(x.num())),
                    ("exp", [x]) => Value::Num(libm::exp(x.num())),
                    ("atan2", [y, x]) => Value::Num(libm::atan2(y.num(), x.num())),
                    ("sprintf", _) => Value::Text(formatted(&v)?),
                    _ => return Err("unsupported function or wrong argument count"),
                }
            }
        })
    }
    fn arguments(&mut self, args: &[Expr], host: &mut impl Host) -> Result<Vec<Value>> {
        args.iter().map(|e| self.eval(e, host)).collect()
    }
    fn execute(&mut self, st: &Stmt, host: &mut impl Host) -> Result<Flow> {
        match st {
            Stmt::Block(list) => {
                for s in list {
                    let f = self.execute(s, host)?;
                    if f != Flow::Run {
                        return Ok(f);
                    }
                }
            }
            Stmt::Next => return Ok(Flow::Next),
            Stmt::Exit(code) => {
                if let Some(e) = code {
                    self.status = self.eval(e, host)?.num() as i32 & 255;
                }
                return Ok(Flow::Exit);
            }
            Stmt::Eval(e) => {
                self.eval(e, host)?;
            }
            Stmt::If(c, yes, no) => {
                if self.eval(c, host)?.truth() {
                    return self.execute(yes, host);
                } else if let Some(s) = no {
                    return self.execute(s, host);
                }
            }
            Stmt::Loop(c, update, body) => {
                while self.eval(c, host)?.truth() {
                    let f = self.execute(body, host)?;
                    if f != Flow::Run {
                        return Ok(f);
                    }
                    if let Some(step) = update {
                        self.eval(step, host)?;
                    }
                }
            }
            Stmt::For(key, array, body) => {
                let keys: Vec<_> = self
                    .arrays
                    .entry(array.clone())
                    .or_default()
                    .keys()
                    .cloned()
                    .collect();
                for k in keys {
                    self.set(key, Value::Input(k));
                    let f = self.execute(body, host)?;
                    if f != Flow::Run {
                        return Ok(f);
                    }
                }
            }
            Stmt::Print(fmt, args, dest) => {
                let values = self.arguments(args, host)?;
                let text = if *fmt {
                    formatted(&values)?
                } else {
                    let mut line = if values.is_empty() {
                        self.get(&Place::Field(0)).string()
                    } else {
                        values
                            .iter()
                            .map(Value::string)
                            .collect::<Vec<_>>()
                            .join(&self.var("OFS").string())
                    };
                    line.push_str(&self.var("ORS").string());
                    line
                };
                if let Some((path, append)) = dest {
                    let name = self.eval(path, host)?.string();
                    host.print(Some((&name, *append)), &text)?;
                } else {
                    host.print(None, &text)?;
                }
            }
        }
        Ok(Flow::Run)
    }
}

fn binary(op: &str, a: Value, b: Value) -> Result<Value> {
    let (x, y) = (a.num(), b.num());
    if matches!(op, "==" | "!=" | "<" | ">" | "<=" | ">=") {
        let ord = if a.numeric().is_some() && b.numeric().is_some() {
            x.partial_cmp(&y).ok_or("invalid number")?
        } else {
            a.string().cmp(&b.string())
        };
        return Ok(Value::boolean(match op {
            "==" => ord.is_eq(),
            "!=" => ord.is_ne(),
            "<" => ord.is_lt(),
            ">" => ord.is_gt(),
            "<=" => ord.is_le(),
            _ => ord.is_ge(),
        }));
    }
    Ok(Value::Num(match op {
        "+" | "+=" => x + y,
        "-" | "-=" => x - y,
        "*" | "*=" => x * y,
        "/" | "/=" | "%" if y == 0. => return Err("division by zero"),
        "/" | "/=" => x / y,
        "%" => x % y,
        "^" => libm::pow(x, y),
        "concat" => {
            let mut s = a.string();
            let t = b.string();
            if s.len() + t.len() > 65536 {
                return Err(LIMIT);
            }
            s.push_str(&t);
            return Ok(Value::Text(s));
        }
        _ => return Err(SYNTAX),
    }))
}

fn formatted(args: &[Value]) -> Result<String> {
    let (fmt, mut values) = args.split_first().ok_or(SYNTAX)?;
    let fmt = fmt.string();
    let mut rest = fmt.as_bytes();
    let mut out = Vec::new();
    while let Some(i) = rest.iter().position(|&b| b == b'%') {
        out.extend_from_slice(&rest[..i]);
        rest = &rest[i + 1..];
        if rest.starts_with(b"%") {
            out.push(b'%');
            rest = &rest[1..];
            continue;
        }
        let (v, tail) = values.split_first().ok_or("missing printf argument")?;
        values = tail;
        let spec = rest;
        let field = crate::printf::Spec::modifiers(&mut rest).map_err(|_| SYNTAX)?;
        let (&kind, next) = rest.split_first().ok_or(SYNTAX)?;
        let mods = core::str::from_utf8(&spec[..spec.len() - rest.len()]).map_err(|_| SYNTAX)?;
        rest = next;
        if kind == b'f' {
            let (width, precision) = mods.split_once('.').unwrap_or((mods, "6"));
            let width = if width.is_empty() {
                0
            } else {
                width.parse::<usize>().map_err(|_| SYNTAX)?
            };
            let precision = precision.parse::<usize>().map_err(|_| SYNTAX)?;
            if width > 4096 || precision > 128 {
                return Err(LIMIT);
            }
            out.extend(format!("{:width$.precision$}", v.num()).bytes());
        } else {
            let text = if matches!(kind, b's' | b'c') {
                v.string()
            } else {
                (v.num() as i64).to_string()
            };
            field
                .conversion(kind)
                .map_err(|_| SYNTAX)?
                .write(
                    text.as_bytes(),
                    &mut |part| {
                        if part.len() + out.len() > 65536 {
                            return Err(crate::printf::Error::Output);
                        }
                        out.extend(part);
                        Ok(())
                    },
                    &mut |_| {},
                )
                .map_err(|_| "format error")?;
        }
    }
    out.extend(rest);
    String::from_utf8(out).map_err(|_| "invalid UTF-8")
}

#[cfg(test)]
mod tests;
