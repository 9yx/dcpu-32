use super::*;
use dcpu32_user::regex::{Regex, Syntax};

// Translate lex quoting, definitions and escapes to POSIX extended expressions.
fn pattern<'a>(s: &mut &'a str, defs: &BTreeMap<&str, String>) -> Result<String> {
    let mut out = String::new();
    let (mut quote, mut class) = (false, false);
    while let Some(c) = s.chars().next() {
        if c.is_whitespace() && !quote && !class {
            break;
        }
        *s = &s[c.len_utf8()..];
        if c == '\\' {
            let next = s.chars().next().ok_or("unfinished escape")?;
            *s = &s[next.len_utf8()..];
            match next {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                'r' => out.push('\r'),
                _ => {
                    if ".^$[]()|*+?{}\\".contains(next) {
                        out.push('\\');
                    }
                    out.push(next);
                }
            }
        } else if c == '"' && !class {
            quote = !quote;
        } else if quote {
            if ".^$[]()|*+?{}\\".contains(c) {
                out.push('\\');
            }
            out.push(c);
        } else if c == '{' && !class && s.as_bytes().first().is_some_and(|b| !b.is_ascii_digit()) {
            let (name, after) = s.split_once('}').ok_or("unfinished definition")?;
            let value = defs.get(name).ok_or("unknown definition")?;
            out.push('(');
            out.push_str(value);
            out.push(')');
            *s = after;
        } else {
            if !class && (c == '/' || c == '<' && out.is_empty()) {
                return Err("unsupported trailing context or start condition");
            }
            if c == '[' {
                class = true;
            } else if c == ']' {
                class = false;
            }
            out.push(c);
        }
        if out.len() > 4096 {
            return Err(LIMIT);
        }
    }
    if quote || class || out.is_empty() {
        return Err("invalid lex pattern");
    }
    Ok(out)
}

pub fn generate(text: &str) -> Result<String> {
    let src = sections(text)?;
    let mut defs = BTreeMap::new();
    let mut size = 0;
    for line in src.declarations {
        let (name, value) = line
            .split_once(char::is_whitespace)
            .ok_or("invalid definition")?;
        if !identifier(name) {
            return Err("invalid definition name");
        }
        let mut tail = value.trim();
        let re = pattern(&mut tail, &defs)?;
        if !tail.is_empty() {
            return Err("unexpected definition suffix");
        }
        size += re.len();
        if size > 32768 {
            return Err(LIMIT);
        }
        defs.insert(name, re);
    }
    let mut rules = src.rules;
    let mut patterns = String::new();
    let mut actions = String::new();
    let mut n = 0;
    let mut shared = false;
    while !rules.trim_start().is_empty() {
        rules = rules.trim_start();
        let re = pattern(&mut rules, &defs)?;
        let compiled = Regex::compile(re.as_bytes(), Syntax::Extended { minimal: false })
            .map_err(|_| "invalid regular expression")?;
        if compiled
            .matcher()
            .and_then(|mut m| m.is_match(b"", Default::default()))
            .map_err(|_| LIMIT)?
        {
            return Err("rule matches empty input");
        }
        let bol = re.starts_with('^');
        let re = re.strip_prefix('^').unwrap_or(&re);
        write!(patterns, "{{{},\"^(", bol as u8).unwrap();
        for b in re.bytes() {
            match b {
                b'"' | b'\\' => {
                    patterns.push('\\');
                    patterns.push(b as char);
                }
                32..=126 => patterns.push(b as char),
                _ => write!(patterns, "\\{b:03o}").unwrap(),
            }
        }
        patterns.push_str(")\"},\n");
        rules = rules.trim_start_matches([' ', '\t']);
        let code = if rules.starts_with('{') {
            action(&mut rules)?
        } else {
            let (line, tail) = rules.split_once('\n').unwrap_or((rules, ""));
            rules = tail;
            line.trim()
        };
        if code.is_empty() {
            return Err("missing lex action");
        }
        writeln!(actions, "case {n}:").unwrap();
        shared = code == "|";
        if !shared {
            writeln!(actions, "{code}\nbreak;").unwrap();
        }
        n += 1;
        if n > 256 || patterns.len() > 65536 {
            return Err(LIMIT);
        }
    }
    if n == 0 || shared {
        return Err("missing lex rule or action");
    }
    let mut c = src.prologue;
    let (prelude, body) = include_str!("scanner.c.in")
        .split_once("/* RULES */")
        .unwrap();
    c.push_str(prelude);
    c.push_str(&patterns);
    let (head, end) = body.split_once("/* ACTIONS */").unwrap();
    c.push_str(head);
    c.push_str(&actions);
    c.push_str(end);
    c.push_str(src.tail);
    Ok(c)
}
