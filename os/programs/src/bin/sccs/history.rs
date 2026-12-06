//! SCCS v4 text history decoding. This module has no filesystem dependencies.
use alloc::{collections::BTreeMap, vec::Vec};

type DecodeError = &'static [u8];
const FORMAT: DecodeError = b"invalid SCCS v4 history";
type Sid = [u32; 4];

struct Delta<'a> {
    sid: Sid,
    name: &'a [u8],
    predecessor: u32,
    removed: bool,
    has_overrides: bool,
}

pub(super) struct Revision<'a> {
    pub id: &'a [u8],
    pub text: Vec<u8>,
}

fn number(bytes: &[u8]) -> Result<u32, DecodeError> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return Err(FORMAT);
    }
    core::str::from_utf8(bytes).ok().and_then(|value| value.parse().ok()).ok_or(FORMAT)
}

fn sid(bytes: &[u8]) -> Result<(Sid, usize), DecodeError> {
    let mut fields = [0; 4];
    let mut count = 0;
    for field in bytes.split(|&byte| byte == b'.') {
        let field = number(field)?;
        if count == fields.len() || field == 0 { return Err(FORMAT); }
        fields[count] = field;
        count += 1;
    }
    Ok((fields, count))
}

fn words(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|byte| byte.is_ascii_whitespace()).filter(|field| !field.is_empty())
}

fn control(line: &[u8], code: u8) -> Option<&[u8]> {
    let tail = line.strip_prefix(&[1, code])?;
    tail.first().is_none_or(u8::is_ascii_whitespace).then(|| tail.trim_ascii())
}

pub(super) fn decode<'a>(
    archive: &'a [u8], requested: Option<&[u8]>, module: &[u8], keywords: bool,
) -> Result<Revision<'a>, DecodeError> {
    let mut lines = archive.split_inclusive(|&byte| byte == b'\n');
    let header = lines.next().ok_or(FORMAT)?;
    let checksum = header.strip_prefix(b"\x01h").and_then(|line| line.strip_suffix(b"\n")).ok_or(FORMAT)?;
    if checksum.starts_with(b"V") { return Err(b"unsupported SCCS history version"); }
    let wanted = u16::try_from(number(checksum)?).map_err(|_| FORMAT)?;
    let payload = &archive[header.len()..];
    let (signed, unsigned) = payload.iter().fold((0u16, 0u16), |(signed, unsigned), &byte| {
        (signed.wrapping_add_signed(i16::from(byte as i8)), unsigned.wrapping_add(u16::from(byte)))
    });
    if wanted != signed && wanted != unsigned { return Err(b"SCCS history checksum mismatch"); }

    let mut deltas = BTreeMap::new();
    loop {
        let line = lines.next().ok_or(FORMAT)?;
        if control(line, b'u') == Some(b"") { break; }
        control(line, b's').ok_or(FORMAT)?;
        let mut fields = words(control(lines.next().ok_or(FORMAT)?, b'd').ok_or(FORMAT)?);
        let removed = match fields.next() {
            Some(b"D") => false,
            Some(b"R") => true,
            _ => return Err(FORMAT),
        };
        let name = fields.next().ok_or(FORMAT)?;
        let (sid, count) = sid(name)?;
        if count != 2 && count != 4 { return Err(FORMAT); }
        let serial = number(fields.nth(3).ok_or(FORMAT)?)?;
        let predecessor = number(fields.next().ok_or(FORMAT)?)?;
        if serial == 0 || predecessor >= serial || fields.next().is_some() { return Err(FORMAT); }
        let mut has_overrides = false;
        loop {
            let line = lines.next().ok_or(FORMAT)?;
            match line.get(..2) {
                Some(b"\x01e") if control(line, b'e') == Some(b"") => break,
                Some(b"\x01i" | b"\x01x" | b"\x01g") => has_overrides = true,
                Some(b"\x01c" | b"\x01m") => (),
                _ => return Err(FORMAT),
            }
        }
        let delta = Delta { sid, name, predecessor, removed, has_overrides };
        if deltas.insert(serial, delta).is_some() { return Err(FORMAT); }
    }

    if !lines.by_ref().any(|line| control(line, b'U') == Some(b"")) { return Err(FORMAT); }
    let mut default_sid = None;
    let mut module = module;
    let mut kind = b"".as_slice();
    let mut custom = b"".as_slice();
    loop {
        let line = lines.next().ok_or(FORMAT)?;
        if control(line, b't') == Some(b"") { break; }
        let flag = control(line, b'f').ok_or(FORMAT)?;
        let value = flag.get(1..).ok_or(FORMAT)?.trim_ascii();
        match flag.first() {
            Some(b'd') => default_sid = Some(value),
            Some(b'm') => module = value,
            Some(b't') => kind = value,
            Some(b'q') => custom = value,
            Some(b'e') if value != b"0" => return Err(b"encoded SCCS history is unsupported"),
            _ => (),
        }
    }
    if !lines.by_ref().any(|line| control(line, b'T') == Some(b"")) { return Err(FORMAT); }

    let (prefix, count) = requested.or(default_sid).map(sid).transpose()?.unwrap_or(([0; 4], 0));
    let (&selected, delta) = deltas.iter().filter(|(_, delta)| {
        !delta.removed && delta.sid[..count] == prefix[..count] && (count >= 3 || delta.sid[2] == 0)
    }).max_by_key(|(_, delta)| delta.sid).ok_or(b"SCCS revision not found".as_slice())?;
    let mut active = Vec::new();
    let mut serial = selected;
    while serial != 0 {
        let entry = deltas.get(&serial).filter(|entry| !entry.removed).ok_or(FORMAT)?;
        if entry.has_overrides { return Err(b"SCCS delta selection overrides are unsupported"); }
        active.push(serial);
        serial = entry.predecessor;
    }
    active.reverse();

    let mut open = BTreeMap::new();
    let mut visible = false;
    let mut raw = Vec::new();
    for line in lines {
        if line.starts_with(b"\x01") {
            let code = *line.get(1).ok_or(FORMAT)?;
            let sequence = number(control(line, code).ok_or(FORMAT)?)?;
            let applied = active.binary_search(&sequence).is_ok();
            match code {
                b'I' | b'D' if deltas.contains_key(&sequence) => {
                    let disposition = if code == b'I' { Some(applied) } else { applied.then_some(false) };
                    if open.insert(sequence, disposition).is_some() { return Err(FORMAT); }
                }
                b'E' => { open.remove(&sequence).ok_or(FORMAT)?; }
                _ => return Err(FORMAT),
            }
            // Controls may overlap. The most recent applicable marker determines visibility.
            visible = open.values().rev().find_map(|&disposition| disposition).unwrap_or(false);
        } else if visible {
            raw.extend_from_slice(line);
        } else if open.is_empty() {
            return Err(FORMAT);
        }
    }
    if !open.is_empty() { return Err(FORMAT); }

    let text = if keywords {
        expand_keywords(&raw, delta.name, module, kind, custom)
    } else {
        raw
    };
    Ok(Revision { id: delta.name, text })
}

fn expand_keywords(raw: &[u8], id: &[u8], module: &[u8], kind: &[u8], custom: &[u8]) -> Vec<u8> {
    let mut output = Vec::with_capacity(raw.len());
    let mut parts = id.split(|&byte| byte == b'.');
    let release = parts.next().unwrap_or(b"0");
    let level = parts.next().unwrap_or(b"0");
    let branch = parts.next().unwrap_or(b"0");
    let sequence = parts.next().unwrap_or(b"0");
    let mut tail = raw;
    while let Some((&byte, rest)) = tail.split_first() {
        let value = match tail {
            [b'%', keyword, b'%', ..] => match keyword {
                b'I' => Some(id),
                b'R' => Some(release),
                b'L' => Some(level),
                b'B' => Some(branch),
                b'S' => Some(sequence),
                b'M' => Some(module),
                b'Y' => Some(kind),
                b'Q' => Some(custom),
                b'Z' => Some(b"@(#)".as_slice()),
                b'W' => {
                    output.extend_from_slice(b"@(#)");
                    output.extend_from_slice(module);
                    output.push(b'\t');
                    Some(id)
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(value) = value {
            output.extend_from_slice(value);
            tail = &tail[3..];
        } else {
            output.push(byte);
            tail = rest;
        }
    }
    output
}
