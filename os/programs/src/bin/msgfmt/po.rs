use alloc::{collections::BTreeMap, vec::Vec};

use super::format;

type Result<T> = core::result::Result<T, Error>;

pub(super) struct Error {
    pub line: u64,
    pub message: &'static [u8],
}

#[derive(Default)]
pub(super) struct Catalog {
    pub entries: BTreeMap<Vec<u8>, Vec<u8>>,
    plurals: Option<usize>,
}

pub(super) type Catalogs = BTreeMap<Vec<u8>, Catalog>;

#[derive(Clone, Copy, Default)]
struct Flags {
    fuzzy: bool,
    c_format: bool,
}

#[derive(PartialEq)]
enum Kind {
    Domain,
    Id,
    Plural,
    Text(Option<usize>),
}

struct Statement {
    line: u64,
    kind: Kind,
    value: Vec<u8>,
    flags: Flags,
}

pub(super) fn compile(
    input: &[u8], catalogs: &mut Catalogs, unified: bool, use_fuzzy: bool, check: bool,
) -> Result<()> {
    let statements = parse(input)?;
    let mut statements = statements.into_iter().peekable();
    let mut domain = b"messages".to_vec();
    if statements.peek().is_none() {
        catalogs.entry(domain).or_default();
        return Ok(());
    }
    while let Some(statement) = statements.next() {
        let line = statement.line;
        let error = |message| Error { line, message };
        if statement.kind == Kind::Domain {
            if !unified {
                domain = statement.value;
                if domain.is_empty() {
                    return Err(error(b"empty domain"));
                }
            }
            catalogs.entry(domain.clone()).or_default();
            continue;
        }
        if statement.kind != Kind::Id {
            return Err(error(b"expected msgid or domain"));
        }

        let catalog = catalogs.entry(domain.clone()).or_default();
        let plural = statements.next_if(|item| item.kind == Kind::Plural);
        let count = if plural.is_some() {
            catalog.plurals.ok_or_else(|| error(b"plural message requires a Plural-Forms header"))?
        } else {
            1
        };
        let mut translation = Vec::new();
        for index in 0..count {
            let item = statements.next().ok_or_else(|| error(b"missing msgstr"))?;
            let expected = Kind::Text(plural.as_ref().map(|_| index));
            if item.kind != expected {
                return Err(Error { line: item.line, message: b"expected the next msgstr" });
            }
            if check && !statement.value.is_empty() && !item.value.is_empty() {
                let source = if let Some(plural) = &plural {
                    if index != 0 { &plural.value } else { &statement.value }
                } else {
                    &statement.value
                };
                if source.starts_with(b"\n") != item.value.starts_with(b"\n")
                    || source.ends_with(b"\n") != item.value.ends_with(b"\n")
                {
                    return Err(Error { line: item.line, message: b"translation changes leading or trailing newline" });
                }
                if statement.flags.c_format && !format::matches(source, &item.value) {
                    return Err(Error { line: item.line, message: b"translation changes printf conversions" });
                }
            }
            if index != 0 {
                translation.push(0);
            }
            translation.extend_from_slice(&item.value);
        }
        if statement.value.is_empty() {
            if plural.is_some() {
                return Err(error(b"catalog header cannot be plural"));
            }
            catalog.plurals = plural_count(&translation).map_err(error)?.or(catalog.plurals);
        }
        if (!use_fuzzy && statement.flags.fuzzy) || translation.iter().all(|&byte| byte == 0) {
            continue;
        }
        let mut key = statement.value;
        if let Some(plural) = plural {
            key.push(0);
            key.extend_from_slice(&plural.value);
        }
        match catalog.entries.entry(key) {
            alloc::collections::btree_map::Entry::Vacant(slot) => {
                slot.insert(translation);
            }
            alloc::collections::btree_map::Entry::Occupied(slot) if slot.get() == &translation => {}
            _ => return Err(error(b"conflicting duplicate msgid")),
        }
    }
    Ok(())
}

fn plural_count(header: &[u8]) -> core::result::Result<Option<usize>, &'static [u8]> {
    let Some(forms) = header.split(|&byte| byte == b'\n')
        .find_map(|line| line.strip_prefix(b"Plural-Forms:")) else { return Ok(None); };
    let mut count = None;
    let mut expression = false;
    for field in forms.split(|&byte| byte == b';') {
        let field = field.trim_ascii();
        let Some(equal) = field.iter().position(|&byte| byte == b'=') else { continue; };
        let name = field[..equal].trim_ascii();
        let value = field[equal + 1..].trim_ascii();
        match name {
            b"nplurals" => count = decimal(value).filter(|&value| value != 0),
            b"plural" => expression = !value.is_empty(),
            _ => {}
        }
    }
    match (count, expression) {
        (Some(count), true) => Ok(Some(count)),
        _ => Err(b"invalid Plural-Forms header"),
    }
}

fn parse(input: &[u8]) -> Result<Vec<Statement>> {
    let mut statements = Vec::<Statement>::new();
    let mut flags = Flags::default();
    for (index, record) in input.split(|&byte| byte == b'\n').enumerate() {
        let line = index as u64 + 1;
        let error = |message| Error { line, message };
        let record = record.trim_ascii();
        if record.is_empty() {
            continue;
        }
        if let Some(comment) = record.strip_prefix(b"#,") {
            for flag in comment.split(|&byte| byte == b',').map(<[u8]>::trim_ascii) {
                match flag {
                    b"fuzzy" => flags.fuzzy = true,
                    b"c-format" => flags.c_format = true,
                    b"no-c-format" => flags.c_format = false,
                    _ => {}
                }
            }
            continue;
        }
        if record.starts_with(b"#") {
            continue;
        }
        if record.starts_with(b"\"") {
            let previous = statements.last_mut().ok_or_else(|| error(b"unexpected continuation"))?;
            quoted(record, &mut previous.value).map_err(error)?;
            continue;
        }

        let end = record.iter().position(u8::is_ascii_whitespace).unwrap_or(record.len());
        let (word, text) = record.split_at(end);
        let kind = match word {
            b"domain" => Kind::Domain,
            b"msgid" => Kind::Id,
            b"msgid_plural" => Kind::Plural,
            b"msgstr" => Kind::Text(None),
            _ => {
                let index = word.strip_prefix(b"msgstr[").and_then(|word| word.strip_suffix(b"]"))
                    .and_then(decimal).ok_or_else(|| error(b"unknown directive"))?;
                Kind::Text(Some(index))
            }
        };
        let mut value = Vec::new();
        quoted(text.trim_ascii_start(), &mut value).map_err(error)?;
        let flags = if kind == Kind::Id { core::mem::take(&mut flags) } else { Flags::default() };
        statements.push(Statement { line, kind, value, flags });
    }
    Ok(statements)
}

fn quoted(mut input: &[u8], output: &mut Vec<u8>) -> core::result::Result<(), &'static [u8]> {
    input = input.strip_prefix(b"\"").ok_or(b"expected quoted string".as_slice())?;
    while let Some((&byte, rest)) = input.split_first() {
        input = rest;
        let byte = match byte {
            b'"' if input.is_empty() => return Ok(()),
            b'"' => return Err(b"unexpected data after quoted string"),
            b'\\' => {
                let (&escaped, rest) = input.split_first().ok_or(b"unfinished escape".as_slice())?;
                input = rest;
                match escaped {
                    b'a' => 7, b'b' => 8, b't' => 9, b'n' => 10, b'v' => 11, b'f' => 12, b'r' => 13,
                    b'?' | b'\'' | b'"' | b'\\' => escaped,
                    b'0'..=b'7' => {
                        let mut value = u16::from(escaped - b'0');
                        for _ in 0..2 {
                            let Some((&digit @ b'0'..=b'7', rest)) = input.split_first() else { break; };
                            input = rest;
                            value = value * 8 + u16::from(digit - b'0');
                        }
                        u8::try_from(value).map_err(|_| b"escape outside the byte range".as_slice())?
                    }
                    b'x' => {
                        let mut value = None::<u8>;
                        while let Some((&next, rest)) = input.split_first() {
                            let Some(digit) = (next as char).to_digit(16) else { break };
                            value = Some(value.unwrap_or(0).checked_mul(16)
                                .and_then(|value| value.checked_add(digit as u8))
                                .ok_or(b"escape outside the byte range".as_slice())?);
                            input = rest;
                        }
                        value.ok_or(b"empty hexadecimal escape".as_slice())?
                    }
                    _ => return Err(b"unknown escape"),
                }
            }
            _ => byte,
        };
        if byte == 0 {
            return Err(b"embedded NUL in message");
        }
        output.push(byte);
    }
    Err(b"unterminated quoted string")
}

pub(super) fn decimal(input: &[u8]) -> Option<usize> {
    if input.is_empty() || !input.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(input).ok()?.parse().ok()
}
