//! Source generators. Parsers own their tables; guest adapters own POSIX I/O.
extern crate alloc;
use alloc::{collections::BTreeMap, format, string::String, vec, vec::Vec};
use core::fmt::Write;
pub mod lex;
pub mod yacc;

pub type Result<T> = core::result::Result<T, &'static str>;
const LIMIT: &str = "specification too large";

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .enumerate()
            .all(|(i, c)| c == b'_' || c.is_ascii_alphabetic() || i > 0 && c.is_ascii_digit())
}

struct Source<'a> {
    prologue: String,
    declarations: Vec<&'a str>,
    rules: &'a str,
    tail: &'a str,
}
fn sections(text: &str) -> Result<Source<'_>> {
    if text.len() > 32768 || text.contains('\0') {
        return Err(LIMIT);
    }
    let mut prologue = String::new();
    let mut declarations = vec![];
    let mut code = false;
    let mut rules = None;
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        let s = line.trim();
        if !code && s == "%%" {
            if let Some(start) = rules {
                return Ok(Source {
                    prologue,
                    declarations,
                    rules: &text[start..offset],
                    tail: &text[offset + line.len()..],
                });
            }
            rules = Some(offset + line.len());
        } else if rules.is_none() {
            if code {
                if s == "%}" {
                    code = false;
                } else {
                    prologue.push_str(line);
                }
            } else if s == "%{" {
                code = true;
            } else if !s.is_empty() {
                declarations.push(s);
            }
        }
        offset += line.len();
    }
    Ok(Source {
        prologue,
        declarations,
        rules: &text[rules.ok_or("missing %%")?..],
        tail: "",
    })
}

// Return the byte length of a C string, character literal or comment.
// Braces and semantic value markers inside these regions are ordinary text.
fn literal(s: &str) -> Result<Option<usize>> {
    if s.starts_with("//") {
        return Ok(Some(s.find('\n').unwrap_or(s.len())));
    }
    if let Some(comment) = s.strip_prefix("/*") {
        return Ok(Some(comment.find("*/").ok_or("unclosed comment")? + 4));
    }
    if let Some(&quote @ (b'\'' | b'"')) = s.as_bytes().first() {
        let mut escape = false;
        for (i, c) in s.bytes().enumerate().skip(1) {
            if escape {
                escape = false;
            } else if c == quote {
                return Ok(Some(i + 1));
            } else if c == b'\\' {
                escape = true;
            }
        }
        return Err("unclosed literal");
    }
    Ok(None)
}
fn action<'a>(s: &mut &'a str) -> Result<&'a str> {
    let original = *s;
    let mut depth = 0;
    while !s.is_empty() {
        if let Some(n) = literal(s)? {
            *s = &s[n..];
            continue;
        }
        let c = s.chars().next().unwrap();
        *s = &s[c.len_utf8()..];
        if c == '{' {
            depth += 1;
        }
        if c == '}' {
            depth -= 1;
            if depth == 0 {
                return Ok(&original[..original.len() - s.len()]);
            }
        }
    }
    Err("unclosed action")
}
#[cfg(test)]
mod tests;
