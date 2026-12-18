use super::*;
use alloc::collections::BTreeSet;

mod tables;

pub struct Output {
    pub header: String,
    pub source: String,
    pub report: String,
}
#[derive(Clone, Copy, PartialEq)]
enum Assoc {
    Left,
    Right,
    Non,
}
type Priority = (usize, Assoc);
struct Rule<'a> {
    left: &'a str,
    right: Vec<&'a str>,
    code: String,
    prec: Option<Priority>,
}
struct Grammar<'a> {
    tokens: BTreeMap<&'a str, i32>,
    precedence: BTreeMap<&'a str, Priority>,
    rules: Vec<Rule<'a>>,
}
const BAD: &str = "invalid grammar";

fn character(s: &str) -> Result<i32> {
    let b = match s.as_bytes() {
        [b'\'', b, b'\''] => *b,
        [b'\'', b'\\', c, b'\''] => match c {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'\\' | b'\'' => *c,
            _ => return Err(BAD),
        },
        _ => return Err(BAD),
    };
    if b == 0 {
        return Err(BAD);
    }
    Ok(b.into())
}
fn skip(s: &mut &str) -> Result<()> {
    loop {
        *s = s.trim_start();
        if s.starts_with("//") || s.starts_with("/*") {
            *s = &s[literal(s)?.unwrap()..];
        } else {
            return Ok(());
        }
    }
}
fn symbol<'a>(s: &mut &'a str) -> Result<&'a str> {
    skip(s)?;
    let len = if s.starts_with('\'') {
        literal(s)?.unwrap()
    } else {
        s.bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == b'_')
            .count()
    };
    let name = &s[..len];
    if !identifier(name) && character(name).is_err() {
        return Err(BAD);
    }
    *s = &s[len..];
    Ok(name)
}
fn translate(mut s: &str, count: usize) -> Result<String> {
    let mut out = String::new();
    while !s.is_empty() {
        if let Some(n) = literal(s)? {
            out.push_str(&s[..n]);
            s = &s[n..];
        } else if let Some(rest) = s.strip_prefix("$$") {
            out.push_str("yyval");
            s = rest;
        } else if let Some(rest) = s.strip_prefix('$') {
            let len = rest.bytes().take_while(u8::is_ascii_digit).count();
            let n = rest[..len].parse::<usize>().map_err(|_| BAD)?;
            if n == 0 || n > count {
                return Err("semantic value out of range");
            }
            write!(out, "yyvalues[yytop-{}]", count - n).unwrap();
            s = &rest[len..];
        } else {
            let c = s.chars().next().unwrap();
            out.push(c);
            s = &s[c.len_utf8()..];
        }
    }
    Ok(out)
}

fn parse<'a>(src: &Source<'a>) -> Result<Grammar<'a>> {
    let mut tokens = BTreeMap::new();
    tokens.insert("$end", 0);
    let mut precedence = BTreeMap::new();
    let mut start = None;
    let mut level = 0;
    for line in &src.declarations {
        let mut words = line.split_ascii_whitespace().peekable();
        let assoc = match words.next() {
            Some("%start") => {
                start = Some(words.next().ok_or(BAD)?);
                continue;
            }
            Some("%token") => None,
            Some("%left") => Some(Assoc::Left),
            Some("%right") => Some(Assoc::Right),
            Some("%nonassoc") => Some(Assoc::Non),
            _ => return Err("unsupported declaration"),
        };
        level += 1;
        while let Some(word) = words.next() {
            let name = word.trim_end_matches(',');
            if identifier(name) {
                let code = if words
                    .peek()
                    .is_some_and(|s| s.as_bytes()[0].is_ascii_digit())
                {
                    words
                        .next()
                        .unwrap()
                        .trim_end_matches(',')
                        .parse::<i32>()
                        .map_err(|_| BAD)?
                } else {
                    *tokens.get(name).unwrap_or(&-1)
                };
                if code == 0 {
                    return Err(BAD);
                }
                tokens.insert(name, code);
            } else {
                tokens.insert(name, character(name)?);
            }
            if let Some(a) = assoc {
                precedence.insert(name, (level, a));
            }
        }
    }
    let mut s = src.rules;
    let mut rules = vec![];
    let mut nonterminals = BTreeSet::new();
    loop {
        skip(&mut s)?;
        if s.is_empty() {
            break;
        }
        let left = symbol(&mut s)?;
        if !identifier(left) || tokens.contains_key(left) {
            return Err(BAD);
        }
        nonterminals.insert(left);
        skip(&mut s)?;
        s = s.strip_prefix(':').ok_or(BAD)?;
        loop {
            let mut right = vec![];
            let mut code = String::new();
            let mut prec = None;
            loop {
                skip(&mut s)?;
                if s.is_empty() || s.starts_with([';', '|']) {
                    break;
                }
                if !code.is_empty() {
                    return Err("mid-rule actions unsupported");
                }
                if s.starts_with('{') {
                    code = translate(action(&mut s)?, right.len())?;
                    continue;
                }
                if let Some(rest) = s.strip_prefix("%prec") {
                    s = rest;
                    prec = Some(*precedence.get(symbol(&mut s)?).ok_or(BAD)?);
                    continue;
                }
                let name = symbol(&mut s)?;
                if name.starts_with('\'') {
                    tokens.insert(name, character(name)?);
                }
                if tokens.contains_key(name) {
                    prec = precedence.get(name).copied();
                }
                right.push(name);
                if right.len() > 64 {
                    return Err(LIMIT);
                }
            }
            rules.push(Rule {
                left,
                right,
                code,
                prec,
            });
            if rules.len() > 128 {
                return Err(LIMIT);
            }
            if let Some(rest) = s.strip_prefix('|') {
                s = rest;
            } else {
                s = s.strip_prefix(';').unwrap_or(s);
                break;
            }
        }
    }
    let start = start.or_else(|| rules.first().map(|r| r.left)).ok_or(BAD)?;
    rules.insert(
        0,
        Rule {
            left: "$accept",
            right: vec![start],
            code: String::new(),
            prec: None,
        },
    );
    if tokens.len() > 64 {
        return Err(LIMIT);
    }
    let mut numbers = BTreeSet::new();
    for &v in tokens.values() {
        if v >= 0 && !numbers.insert(v) {
            return Err("duplicate token number");
        }
    }
    let mut next = 257;
    for line in &src.declarations {
        for name in line.split_ascii_whitespace().skip(1) {
            if let Some(v) = tokens.get_mut(name.trim_end_matches(',')) {
                if *v < 0 {
                    while !numbers.insert(next) {
                        next += 1;
                    }
                    *v = next;
                }
            }
        }
    }
    for rule in &rules {
        if rule
            .right
            .iter()
            .any(|name| !tokens.contains_key(name) && !nonterminals.contains(name))
        {
            return Err("undefined symbol");
        }
    }
    Ok(Grammar {
        tokens,
        precedence,
        rules,
    })
}

pub fn generate(text: &str, prefix: &str, debug: bool) -> Result<Output> {
    if !identifier(prefix) {
        return Err("invalid symbol prefix");
    }
    let src = sections(text)?;
    let grammar = parse(&src)?;
    let mut header = String::new();
    if prefix != "yy" {
        for symbol in ["parse", "lex", "error", "lval", "debug", "char", "nerrs"] {
            writeln!(header, "#define yy{symbol} {prefix}{symbol}").unwrap();
        }
    }
    for (name, code) in &grammar.tokens {
        if identifier(name) {
            writeln!(header, "#define {name} {code}").unwrap();
        }
    }
    header.push_str("#ifndef YYSTYPE\n#define YYSTYPE int\n#endif\nextern YYSTYPE yylval;\nint yyparse(void);\n");
    let (tables, report) = tables::build(&grammar)?;
    let mut source = format!("#define YYDEBUG {}\n", debug as u8);
    let aliases = header.find("#ifndef YYSTYPE").unwrap();
    source.push_str(&header[..aliases]);
    source.push_str(&src.prologue);
    source.push_str(&header[aliases..]);
    source.push_str(&tables);
    let (before, after) = include_str!("parser.c.in")
        .split_once("/* ACTIONS */")
        .unwrap();
    source.push_str(before);
    for (n, r) in grammar.rules.iter().enumerate().skip(1) {
        if !r.code.is_empty() {
            writeln!(source, "case {n}: {}\nbreak;", r.code).unwrap();
        }
    }
    source.push_str(after);
    source.push_str(src.tail);
    Ok(Output {
        source,
        header,
        report,
    })
}
