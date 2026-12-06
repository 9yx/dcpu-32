//! SCCS v4 history encoding and decoding without filesystem dependencies.
use alloc::{collections::{BTreeMap, BTreeSet}, format, vec::Vec};

use super::uu::{Format as UuFormat, decode_historical};

type DecodeError = &'static [u8];
const FORMAT: DecodeError = b"invalid SCCS v4 history";
type Sid = [u32; 4];

struct Delta<'a> {
    sid: Sid,
    name: &'a [u8],
    predecessor: u32,
    removed: bool,
    include: Vec<u32>,
    exclude: Vec<u32>,
    ignore: Vec<u32>,
}

pub(super) struct Revision<'a> {
    pub id: &'a [u8],
    pub text: Vec<u8>,
    pub next: Option<Vec<u8>>,
}

#[derive(Default)]
pub(super) struct Selection<'a> {
    pub revision: Option<&'a [u8]>,
    pub include: Option<&'a [u8]>,
    pub exclude: Option<&'a [u8]>,
}

pub(super) struct Edit<'a> {
    pub person: &'a [u8],
    pub groups: &'a [u32],
    pub branch: bool,
}

pub(super) struct InitialDelta<'a> {
    pub sid: &'a [u8],
    pub timestamp: &'a [u8],
    pub author: &'a [u8],
    pub comment: &'a [u8],
    pub description: &'a [u8],
    pub source: &'a [u8],
    pub binary: bool,
}

pub(super) fn initial_history(delta: InitialDelta<'_>) -> Result<Vec<u8>, DecodeError> {
    let has_control_record = |bytes: &[u8]| {
        bytes.split(|&byte| byte == b'\n').any(|line| line.starts_with(b"\x01"))
    };
    if delta.comment.contains(&0) || delta.description.contains(&0)
        || has_control_record(delta.description)
        || (!delta.description.is_empty() && !delta.description.ends_with(b"\n"))
    {
        return Err(b"invalid SCCS comment or description");
    }

    let encoded = delta.binary || delta.source.contains(&0) || has_control_record(delta.source)
        || (!delta.source.is_empty() && !delta.source.ends_with(b"\n"));
    let line_bytes = UuFormat::Historical.line_bytes();
    let inserted = if encoded {
        delta.source.len().div_ceil(line_bytes) + 1
    } else {
        delta.source.iter().filter(|&&byte| byte == b'\n').count()
    };
    let mut archive = b"\x01h00000\n".to_vec();
    archive.extend_from_slice(format!("\x01s {:05}/00000/00000\n", inserted.min(99999)).as_bytes());
    archive.extend_from_slice(b"\x01d D ");
    for field in [delta.sid, delta.timestamp, delta.author] {
        archive.extend_from_slice(field);
        archive.push(b' ');
    }
    archive.extend_from_slice(b"1 0\n");
    if !delta.comment.is_empty() {
        for line in delta.comment.split(|&byte| byte == b'\n') {
            archive.extend_from_slice(b"\x01c ");
            archive.extend_from_slice(line);
            archive.push(b'\n');
        }
    }
    archive.extend_from_slice(b"\x01e\n\x01u\n\x01U\n");
    archive.extend_from_slice(if encoded { b"\x01f e 1\n" } else { b"\x01f e 0\n" });
    archive.extend_from_slice(b"\x01t\n");
    archive.extend_from_slice(delta.description);
    archive.extend_from_slice(b"\x01T\n\x01I 1\n");
    if encoded {
        let mut line = [0; 77];
        for chunk in delta.source.chunks(line_bytes) {
            let count = UuFormat::Historical.encode_line(chunk, &mut line);
            archive.extend_from_slice(&line[..count]);
        }
        archive.extend_from_slice(b"`\n");
    } else {
        archive.extend_from_slice(delta.source);
    }
    archive.extend_from_slice(b"\x01E 1\n");

    let (signed, _) = checksums(&archive[8..]);
    archive[2..7].copy_from_slice(format!("{signed:05}").as_bytes());
    Ok(archive)
}

fn checksums(payload: &[u8]) -> (u16, u16) {
    payload.iter().fold((0u16, 0u16), |(signed, unsigned), &byte| {
        (signed.wrapping_add_signed(i16::from(byte as i8)), unsigned.wrapping_add(u16::from(byte)))
    })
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

fn next_sid(deltas: &BTreeMap<u32, Delta<'_>>, base: Sid, branch: bool, release: u32) -> Result<Vec<u8>, DecodeError> {
    let active = deltas.values().filter(|delta| !delta.removed);
    let [r, l, b, s] = base;
    let later = active.clone().any(|delta| {
        let next = delta.sid;
        if b == 0 { next[2] == 0 && next > base } else { next[..3] == base[..3] && next[3] > s }
    });
    if branch || later {
        let maximum = active.filter(|delta| delta.sid[..2] == base[..2]).map(|delta| delta.sid[2]).max().unwrap_or(0);
        let branch = maximum.checked_add(1).ok_or(FORMAT)?;
        return Ok(format!("{r}.{l}.{branch}.1").into_bytes());
    }
    if release > r { return Ok(format!("{release}.1").into_bytes()); }
    if b == 0 {
        let level = l.checked_add(1).ok_or(FORMAT)?;
        Ok(format!("{r}.{level}").into_bytes())
    } else {
        let sequence = s.checked_add(1).ok_or(FORMAT)?;
        Ok(format!("{r}.{l}.{b}.{sequence}").into_bytes())
    }
}

fn applied_deltas(deltas: &BTreeMap<u32, Delta<'_>>, selected: u32) -> Result<BTreeSet<u32>, DecodeError> {
    let mut applied = BTreeSet::new();
    let mut serial = selected;
    while serial != 0 {
        let delta = deltas.get(&serial).filter(|delta| !delta.removed).ok_or(FORMAT)?;
        applied.insert(serial);
        serial = delta.predecessor;
    }

    // Work from newer to older so that an included delta can add its own inclusions.
    // An inclusion names a delta directly; the selected revision supplies the ancestry.
    for (serial, delta) in deltas.range(..=selected).rev() {
        if applied.contains(serial) {
            for included in &delta.include {
                if deltas.get(included).is_none_or(|delta| delta.removed) { return Err(FORMAT); }
                applied.insert(*included);
            }
        }
    }
    // An older delta's exclusions still apply if a newer delta excludes that delta later.
    for (serial, delta) in deltas.range(..=selected) {
        if applied.contains(serial) {
            for excluded in &delta.exclude {
                if !deltas.contains_key(excluded) { return Err(FORMAT); }
                applied.remove(excluded);
            }
        }
    }
    // Ignoring a delta suppresses that delta's changes and leaves its ancestors available.
    for (serial, delta) in deltas.range(..=selected).rev() {
        if applied.contains(serial) {
            for ignored in &delta.ignore {
                if !deltas.contains_key(ignored) { return Err(FORMAT); }
                applied.remove(ignored);
            }
        }
    }
    Ok(applied)
}

fn listed_deltas(deltas: &BTreeMap<u32, Delta<'_>>, list: Option<&[u8]>) -> Result<BTreeSet<u32>, DecodeError> {
    let mut listed = BTreeSet::new();
    let Some(list) = list else { return Ok(listed); };
    const INVALID_LIST: DecodeError = b"invalid SCCS SID list";
    let serial = |name| {
        let (id, count) = sid(name).map_err(|_| INVALID_LIST)?;
        if !matches!(count, 2 | 4) { return Err(INVALID_LIST); }
        deltas.iter().find(|(_, delta)| !delta.removed && delta.sid == id)
            .map(|(&serial, _)| serial).ok_or(b"SCCS SID in list not found".as_slice())
    };
    for range in list.split(|&byte| byte == b',') {
        let mut endpoints = range.splitn(2, |&byte| byte == b'-');
        let start = serial(endpoints.next().ok_or(INVALID_LIST)?)?;
        let mut current = endpoints.next().map(serial).transpose()?.unwrap_or(start);
        while current != start {
            if current < start { return Err(b"SCCS range start is not an ancestor of its end"); }
            let delta = deltas.get(&current).ok_or(FORMAT)?;
            if !delta.removed { listed.insert(current); }
            current = delta.predecessor;
        }
        listed.insert(start);
    }
    Ok(listed)
}

pub(super) fn decode<'a>(
    archive: &'a [u8], selection: &Selection<'_>, module: &[u8], keywords: bool,
    edit: Option<&Edit<'_>>,
) -> Result<Revision<'a>, DecodeError> {
    let mut lines = archive.split_inclusive(|&byte| byte == b'\n');
    let header = lines.next().ok_or(FORMAT)?;
    let checksum = header.strip_prefix(b"\x01h").and_then(|line| line.strip_suffix(b"\n")).ok_or(FORMAT)?;
    if checksum.starts_with(b"V") { return Err(b"unsupported SCCS history version"); }
    let wanted = u16::try_from(number(checksum)?).map_err(|_| FORMAT)?;
    let payload = &archive[header.len()..];
    let (signed, unsigned) = checksums(payload);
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
        let mut delta = Delta { sid, name, predecessor, removed, include: Vec::new(), exclude: Vec::new(), ignore: Vec::new() };
        loop {
            let line = lines.next().ok_or(FORMAT)?;
            let (code, list) = match line.get(..2) {
                Some(b"\x01e") if control(line, b'e') == Some(b"") => break,
                Some(b"\x01i") => (b'i', &mut delta.include),
                Some(b"\x01x") => (b'x', &mut delta.exclude),
                Some(b"\x01g") => (b'g', &mut delta.ignore),
                Some(b"\x01c" | b"\x01m") => continue,
                _ => return Err(FORMAT),
            };
            for field in words(control(line, code).ok_or(FORMAT)?) {
                let reference = number(field)?;
                if reference == 0 || reference > serial { return Err(FORMAT); }
                if reference != serial { list.push(reference); }
            }
        }
        if deltas.insert(serial, delta).is_some() { return Err(FORMAT); }
    }

    let mut restricted = false;
    let mut authorized = false;
    loop {
        let line = lines.next().ok_or(FORMAT)?;
        if control(line, b'U') == Some(b"") { break; }
        let Some(edit) = edit else { continue; };
        let line = line.trim_ascii();
        if line.is_empty() { continue; }
        restricted = true;
        let denied = line.starts_with(b"!");
        let entry = line.strip_prefix(b"!").unwrap_or(line);
        if entry == edit.person || number(entry).is_ok_and(|group| edit.groups.contains(&group)) {
            if denied { return Err(b"user is not authorized to edit SCCS history"); }
            authorized = true;
        }
    }
    if restricted && !authorized { return Err(b"user is not authorized to edit SCCS history"); }
    let mut default_sid = None;
    let mut module = module;
    let mut kind = b"".as_slice();
    let mut custom = b"".as_slice();
    let mut encoded = false;
    let mut branches = false;
    let mut floor = 0;
    let mut ceiling = u32::MAX;
    let mut locks = b"".as_slice();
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
            Some(b'b') => branches = true,
            Some(b'f') if edit.is_some() => floor = number(value)?,
            Some(b'c') if edit.is_some() => ceiling = number(value)?,
            Some(b'l') if edit.is_some() => locks = value,
            Some(b'e') => match value {
                b"0" => encoded = false,
                b"1" => encoded = true,
                _ => return Err(b"invalid SCCS encoding flag"),
            },
            _ => (),
        }
    }
    if !lines.by_ref().any(|line| control(line, b'T') == Some(b"")) { return Err(FORMAT); }

    let (prefix, count) = selection.revision.or(default_sid).map(sid).transpose()?.unwrap_or(([0; 4], 0));
    let new_release = if edit.is_some() && count == 1
        && deltas.values().all(|delta| delta.removed || delta.sid[0] < prefix[0])
    {
        prefix[0]
    } else {
        0
    };
    let (&selected, delta) = deltas.iter().filter(|(_, delta)| {
        !delta.removed && (new_release != 0 || delta.sid[..count] == prefix[..count]) && (count >= 3 || delta.sid[2] == 0)
    }).max_by_key(|(_, delta)| delta.sid).ok_or(b"SCCS revision not found".as_slice())?;
    let next = if let Some(edit) = edit {
        let next = next_sid(&deltas, delta.sid, edit.branch && branches, new_release)?;
        let (next_id, _) = sid(&next)?;
        if !(floor..=ceiling).contains(&next_id[0]) { return Err(b"SCCS release is outside the permitted range"); }
        for lock in locks.split(|byte| byte.is_ascii_whitespace() || *byte == b',').filter(|lock| !lock.is_empty()) {
            if lock == b"a" || number(lock)? == delta.sid[0] { return Err(b"SCCS release is locked"); }
        }
        Some(next)
    } else {
        None
    };
    let mut applied = applied_deltas(&deltas, selected)?;
    let excluded = listed_deltas(&deltas, selection.exclude)?;
    applied.retain(|serial| !excluded.contains(serial));
    // Explicit inclusion takes priority when the same SID occurs in both lists.
    applied.extend(listed_deltas(&deltas, selection.include)?);

    let mut open = BTreeMap::new();
    let mut visible = false;
    let mut raw = Vec::new();
    for line in lines {
        if line.starts_with(b"\x01") {
            let code = *line.get(1).ok_or(FORMAT)?;
            let sequence = number(control(line, code).ok_or(FORMAT)?)?;
            let applied = applied.contains(&sequence);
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

    let text = if encoded {
        decode_binary(&raw)?
    } else if keywords {
        expand_keywords(&raw, delta.name, module, kind, custom)
    } else {
        raw
    };
    Ok(Revision { id: delta.name, text, next })
}

fn decode_binary(raw: &[u8]) -> Result<Vec<u8>, DecodeError> {
    const INVALID: DecodeError = b"invalid SCCS binary revision";
    let mut lines = raw.split_inclusive(|&byte| byte == b'\n');
    let mut output = Vec::new();
    let mut chunk = [0; 45];
    for line in lines.by_ref() {
        let line = line.strip_suffix(b"\n").ok_or(INVALID)?;
        let count = decode_historical(line, &mut chunk).ok_or(INVALID)?;
        if count == 0 {
            return if lines.next().is_none() { Ok(output) } else { Err(INVALID) };
        }
        output.extend_from_slice(&chunk[..count]);
    }
    Err(INVALID)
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
