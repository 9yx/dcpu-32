//! SCCS v4 history encoding and decoding without filesystem dependencies.
use alloc::{collections::{BTreeMap, BTreeSet}, format, vec::Vec};
use core::ops::Range;

#[path = "history/keywords.rs"]
pub(super) mod keywords;

#[path = "history/metadata.rs"]
pub(super) mod metadata;

#[path = "report.rs"]
pub(super) mod report;

use super::changes;
use super::uu::{Format as UuFormat, decode_historical};

type DecodeError = &'static [u8];
const FORMAT: DecodeError = b"invalid SCCS v4 history";
pub(super) type Sid = [u32; 4];

struct Delta<'a> {
    sid: Sid,
    name: &'a [u8],
    author: &'a [u8],
    kind_record: &'a [u8],
    date: &'a [u8],
    time: &'a [u8],
    stats: &'a [u8],
    notes: &'a [u8],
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
    pub summary: Option<Vec<u8>>,
    pub selection_report: Vec<u8>,
    pub adjusted_lists: Option<(Vec<u8>, Vec<u8>)>,
    policy: MrPolicy<'a>,
    trace: Option<Trace<'a>>,
}

struct Trace<'a> {
    body: usize,
    lines: Vec<Range<usize>>,
    predecessor: u32,
    serial: u32,
    encoded: bool,
    identification: Option<&'a [u8]>,
    null_deltas: bool,
    include: BTreeSet<u32>,
    exclude: BTreeSet<u32>,
    ignore: BTreeSet<u32>,
    ids: BTreeSet<Sid>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct Selection<'a> {
    pub revision: Option<&'a [u8]>,
    pub include: Option<&'a [u8]>,
    pub exclude: Option<&'a [u8]>,
    pub cutoff: Option<report::Date>,
    pub top: bool,
    pub summary: bool,
    pub prefix_sid: bool,
    pub prefix_module: bool,
    pub report_lists: bool,
}

pub(super) struct Edit<'a> {
    pub person: &'a [u8],
    pub groups: &'a [u32],
    pub branch: bool,
    pub reserved: &'a [(&'a [u8], &'a [u8])],
}

pub(super) struct InitialDelta<'a> {
    pub sid: &'a [u8],
    pub timestamp: &'a [u8],
    pub author: &'a [u8],
    pub comment: &'a [u8],
    pub description: &'a [u8],
    pub source: &'a [u8],
    pub binary: bool,
    pub requests: &'a [Vec<u8>],
}

#[derive(Clone, Copy, Default)]
pub(super) struct MrPolicy<'a> {
    pub validator: Option<&'a [u8]>,
    pub kind: &'a [u8],
}

fn valid_description(text: &[u8]) -> bool {
    !text.contains(&0) && (text.is_empty() || text.ends_with(b"\n"))
        && !text.split(|&byte| byte == b'\n').any(|line| line.starts_with(b"\x01"))
}

pub(super) fn initial_history(delta: InitialDelta<'_>) -> Result<Vec<u8>, DecodeError> {
    if delta.comment.contains(&0) || !valid_description(delta.description) {
        return Err(b"invalid SCCS comment or description");
    }

    let encoded = delta.binary || needs_encoding(delta.source);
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
    write_requests(&mut archive, delta.requests);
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
    append_source(&mut archive, delta.source, encoded);
    archive.extend_from_slice(b"\x01E 1\n");

    seal(&mut archive);
    Ok(archive)
}

fn write_requests(output: &mut Vec<u8>, requests: &[Vec<u8>]) {
    for request in requests {
        output.extend_from_slice(b"\x01m ");
        output.extend_from_slice(request);
        output.push(b'\n');
    }
}

fn needs_encoding(source: &[u8]) -> bool {
    source.contains(&0) || (!source.is_empty() && !source.ends_with(b"\n"))
        || source.split(|&byte| byte == b'\n').any(|line| line.starts_with(b"\x01"))
}

fn append_source(output: &mut Vec<u8>, source: &[u8], encoded: bool) {
    if encoded {
        let mut line = [0; 77];
        for chunk in source.chunks(UuFormat::Historical.line_bytes()) {
            let count = UuFormat::Historical.encode_line(chunk, &mut line);
            output.extend_from_slice(&line[..count]);
        }
        output.extend_from_slice(b"`\n");
    } else {
        output.extend_from_slice(source);
    }
}

fn seal(archive: &mut [u8]) {
    let (signed, _) = checksums(&archive[8..]);
    archive[2..7].copy_from_slice(format!("{signed:05}").as_bytes());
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

fn sid_components(bytes: &[u8]) -> Result<(Sid, usize), DecodeError> {
    let mut fields = [0; 4];
    let mut count = 0;
    for field in bytes.split(|&byte| byte == b'.') {
        *fields.get_mut(count).ok_or(FORMAT)? = number(field)?;
        count += 1;
    }
    Ok((fields, count))
}

pub(super) fn sid(bytes: &[u8]) -> Result<(Sid, usize), DecodeError> {
    let (fields, count) = sid_components(bytes)?;
    if fields[..count].contains(&0) { return Err(FORMAT); }
    Ok((fields, count))
}

pub(super) fn initial_trunk_sid(bytes: &[u8]) -> Option<(u32, u32)> {
    let ([release, level, branch, sequence], count) = sid_components(bytes).ok()?;
    if !(1..=9999).contains(&release) || (count > 1 && level == 0) || branch != 0 || sequence != 0 {
        return None;
    }
    Some((release, level.max(1)))
}

pub(super) fn full_sid(bytes: &[u8]) -> bool {
    sid(bytes).is_ok_and(|(_, count)| matches!(count, 2 | 4))
}

fn words(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    bytes.split(|byte| byte.is_ascii_whitespace()).filter(|field| !field.is_empty())
}

fn control(line: &[u8], code: u8) -> Option<&[u8]> {
    let tail = line.strip_prefix(&[1, code])?;
    tail.first().is_none_or(u8::is_ascii_whitespace).then(|| tail.trim_ascii())
}

fn next_sid(deltas: &BTreeMap<u32, Delta<'_>>, base: Sid, branch: bool, release: u32, reserved: &[Sid]) -> Result<Vec<u8>, DecodeError> {
    let active = deltas.values().filter(|delta| !delta.removed);
    let [r, l, b, s] = base;
    let later = active.clone().any(|delta| {
        let next = delta.sid;
        if b == 0 { next[2] == 0 && next > base } else { next[..3] == base[..3] && next[3] > s }
    });
    let next = if release > r {
        [release, 1, 0, 0]
    } else if b == 0 {
        let level = l.checked_add(1).ok_or(FORMAT)?;
        [r, level, 0, 0]
    } else {
        let sequence = s.checked_add(1).ok_or(FORMAT)?;
        [r, l, b, sequence]
    };
    if branch || later || reserved.contains(&next) {
        let maximum = active.map(|delta| delta.sid).chain(reserved.iter().copied())
            .filter(|id| id[..2] == base[..2]).map(|id| id[2]).max().unwrap_or(0);
        let branch = maximum.checked_add(1).ok_or(FORMAT)?;
        return Ok(format!("{r}.{l}.{branch}.1").into_bytes());
    }
    let [r, l, b, s] = next;
    Ok(if b == 0 { format!("{r}.{l}") } else { format!("{r}.{l}.{b}.{s}") }.into_bytes())
}

fn applied_deltas(
    deltas: &BTreeMap<u32, Delta<'_>>, selected: u32, allow_removed: bool,
    mut reasons: Option<&mut BTreeMap<u32, u8>>,
) -> Result<BTreeSet<u32>, DecodeError> {
    let mut applied = BTreeSet::new();
    let mut serial = selected;
    while serial != 0 {
        let delta = deltas.get(&serial).filter(|delta| allow_removed || !delta.removed).ok_or(FORMAT)?;
        applied.insert(serial);
        serial = delta.predecessor;
    }

    // Work from newer to older so that an included delta can add its own inclusions.
    // An inclusion names a delta directly; the selected revision supplies the ancestry.
    for (serial, delta) in deltas.range(..=selected).rev() {
        if applied.contains(serial) {
            for included in &delta.include {
                if deltas.get(included).is_none_or(|delta| !allow_removed && delta.removed) { return Err(FORMAT); }
                applied.insert(*included);
                if let Some(reasons) = &mut reasons { reasons.insert(*included, b'I'); }
            }
        }
    }
    // An older delta's exclusions still apply if a newer delta excludes that delta later.
    for (serial, delta) in deltas.range(..=selected) {
        if applied.contains(serial) {
            for excluded in &delta.exclude {
                if !deltas.contains_key(excluded) { return Err(FORMAT); }
                applied.remove(excluded);
                if let Some(reasons) = &mut reasons { reasons.insert(*excluded, b'X'); }
            }
        }
    }
    // Ignoring a delta suppresses that delta's changes and leaves its ancestors available.
    for (serial, delta) in deltas.range(..=selected).rev() {
        if applied.contains(serial) {
            for ignored in &delta.ignore {
                if !deltas.contains_key(ignored) { return Err(FORMAT); }
                applied.remove(ignored);
                if let Some(reasons) = &mut reasons { reasons.insert(*ignored, b'G'); }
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

#[derive(Clone, Copy)]
pub(super) enum Keywords<'a> {
    Raw,
    Expand(&'a keywords::Context<'a>),
    RequireWhenConfigured(&'a keywords::Context<'a>),
}

pub(super) fn has_identification(text: &[u8]) -> bool {
    text.windows(3).any(|word| {
        word[0] == b'%' && word[2] == b'%' && b"MIRLBSDHTEGUYFPQCZWA".contains(&word[1])
    })
}

pub(super) fn check_identification(text: &[u8], requirement: Option<&[u8]>) -> Result<(), DecodeError> {
    let Some(required) = requirement else { return Ok(()); };
    if required.is_empty() && has_identification(text)
        || !required.is_empty() && text.windows(required.len()).any(|window| window == required)
    {
        Ok(())
    } else {
        Err(b"SCCS identification keyword requirement not met")
    }
}

pub(super) fn decode<'a>(
    archive: &'a [u8], selection: &Selection<'_>, module: &[u8], keywords: Keywords<'_>,
    edit: Option<&Edit<'_>>,
) -> Result<Revision<'a>, DecodeError> {
    decode_revision(archive, selection, module, keywords, edit, None)
}

type Lines<'a> = core::slice::SplitInclusive<'a, u8, fn(&u8) -> bool>;

fn newline(byte: &u8) -> bool { *byte == b'\n' }

fn read_deltas(archive: &[u8]) -> Result<(Lines<'_>, BTreeMap<u32, Delta<'_>>), DecodeError> {
    let mut lines = archive.split_inclusive(newline as fn(&u8) -> bool);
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
        let stats = control(line, b's').ok_or(FORMAT)?;
        let mut counts = stats.split(|&byte| byte == b'/');
        for _ in 0..3 {
            if number(counts.next().ok_or(FORMAT)?)? > 99_999 { return Err(FORMAT); }
        }
        if counts.next().is_some() { return Err(FORMAT); }
        let mut fields = words(control(lines.next().ok_or(FORMAT)?, b'd').ok_or(FORMAT)?);
        let kind_record = fields.next().ok_or(FORMAT)?;
        let removed = match kind_record {
            b"D" => false,
            b"R" => true,
            _ => return Err(FORMAT),
        };
        let name = fields.next().ok_or(FORMAT)?;
        let (sid, count) = sid(name)?;
        if count != 2 && count != 4 { return Err(FORMAT); }
        let date = fields.next().ok_or(FORMAT)?;
        let time = fields.next().ok_or(FORMAT)?;
        let author = fields.next().ok_or(FORMAT)?;
        let serial = number(fields.next().ok_or(FORMAT)?)?;
        let predecessor = number(fields.next().ok_or(FORMAT)?)?;
        if serial == 0 || predecessor >= serial || fields.next().is_some() { return Err(FORMAT); }
        let notes_start = section_offset(archive, &lines);
        let mut delta = Delta {
            sid, name, author, kind_record, date, time, stats, notes: b"", predecessor, removed,
            include: Vec::new(), exclude: Vec::new(), ignore: Vec::new(),
        };
        loop {
            let line = lines.next().ok_or(FORMAT)?;
            let (code, list) = match line.get(..2) {
                Some(b"\x01e") if control(line, b'e') == Some(b"") => {
                    delta.notes = &archive[notes_start..line_offset(archive, line)];
                    break;
                }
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

    Ok((lines, deltas))
}

struct Header<'a> {
    module: Option<&'a [u8]>,
    kind: &'a [u8],
    validator: Option<&'a [u8]>,
    custom: &'a [u8],
    default_sid: Option<&'a [u8]>,
    encoded: bool,
    branches: bool,
    joint: bool,
    floor: u32,
    ceiling: u32,
    locks: &'a [u8],
    users: &'a [u8],
    flags: &'a [u8],
    description: &'a [u8],
    identification: Option<&'a [u8]>,
    null_deltas: bool,
}

fn read_header<'a>(archive: &'a [u8], lines: &mut Lines<'a>, edit: Option<&Edit<'_>>) -> Result<Header<'a>, DecodeError> {
    let mut restricted = false;
    let mut authorized = false;
    let start = section_offset(archive, lines);
    let users = loop {
        let line = lines.next().ok_or(FORMAT)?;
        if control(line, b'U') == Some(b"") { break &archive[start..line_offset(archive, line)]; }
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
    };
    if restricted && !authorized { return Err(b"user is not authorized to edit SCCS history"); }
    let mut default_sid = None;
    let mut module = None;
    let mut kind = b"".as_slice();
    let mut validator = None;
    let mut custom = b"".as_slice();
    let mut encoded = false;
    let mut branches = false;
    let mut joint = false;
    let mut floor = 0;
    let mut ceiling = u32::MAX;
    let mut locks = b"".as_slice();
    let mut identification = None;
    let mut null_deltas = false;
    let start = section_offset(archive, lines);
    let flags = loop {
        let line = lines.next().ok_or(FORMAT)?;
        if control(line, b't') == Some(b"") { break &archive[start..line_offset(archive, line)]; }
        let flag = control(line, b'f').ok_or(FORMAT)?;
        let raw_value = flag.get(1..).ok_or(FORMAT)?;
        let value = raw_value.trim_ascii();
        match flag.first() {
            Some(b'd') => default_sid = Some(value),
            Some(b'm') => module = Some(value),
            Some(b't') => kind = value,
            Some(b'q') => custom = value,
            Some(b'b') => branches = true,
            Some(b'j') => joint = true,
            Some(b'n') => null_deltas = true,
            Some(b'i') => {
                let value = line[line_offset(line, flag) + 1..].strip_suffix(b"\n").ok_or(FORMAT)?;
                identification = Some(value.strip_prefix(b" ").or_else(|| value.strip_prefix(b"\t")).unwrap_or(value));
            }

            Some(b'f') if edit.is_some() => floor = number(value)?,
            Some(b'c') if edit.is_some() => ceiling = number(value)?,
            Some(b'l') if edit.is_some() => locks = value,
            Some(b'v') => validator = Some(value),
            Some(b'e') => match value {
                b"0" => encoded = false,
                b"1" => encoded = true,
                _ => return Err(b"invalid SCCS encoding flag"),
            },
            _ => (),
        }
    };
    let start = section_offset(archive, lines);
    let end = lines.find(|line| control(line, b'T') == Some(b"")).ok_or(FORMAT)?;
    let description = &archive[start..line_offset(archive, end)];

    Ok(Header { module, kind, validator, custom, default_sid, encoded, branches, joint, floor, ceiling, locks,
        users, flags, description, identification, null_deltas })

}

fn weave_control(line: &[u8]) -> Result<(u8, u32), DecodeError> {
    let code = *line.get(1).ok_or(FORMAT)?;
    let sequence = number(control(line, code).ok_or(FORMAT)?)?;
    Ok((code, sequence))
}

fn walk_weave(
    lines: Lines<'_>, deltas: &BTreeMap<u32, Delta<'_>>, applied: &BTreeSet<u32>,
    mut data: impl FnMut(&[u8], Option<u32>) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    let mut open = BTreeMap::new();
    let mut visible_origin = None;
    for line in lines {
        if !line.ends_with(b"\n") { return Err(FORMAT); }
        if line.starts_with(b"\x01") {
            let (code, sequence) = weave_control(line)?;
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
            visible_origin = open.iter().rev()
                .find_map(|(&serial, &disposition)| disposition.map(|visible| visible.then_some(serial)))
                .flatten();
        } else {
            if open.is_empty() { return Err(FORMAT); }
            data(line, visible_origin)?;
        }
    }
    if !open.is_empty() { return Err(FORMAT); }
    Ok(())
}

pub(super) struct Inspection<'a> {
    pub module: Option<&'a [u8]>,
    pub kind: &'a [u8],
    revisions: BTreeSet<Sid>,
}

impl Inspection<'_> {
    pub(super) fn contains(&self, revision: &[u8]) -> bool {
        sid(revision).is_ok_and(|(id, _)| self.revisions.contains(&id))
    }
}

pub(super) fn inspect(archive: &[u8]) -> Result<Inspection<'_>, DecodeError> {
    let (mut lines, deltas) = read_deltas(archive)?;
    let header = read_header(archive, &mut lines, None)?;
    let revisions = validate_deltas(&deltas, header.default_sid, lines.clone().next().is_some())?;
    let mut terminator = false;
    walk_weave(lines, &deltas, &BTreeSet::new(), |line, _| {
        let data = &line[..line.len() - 1];
        if data.contains(&0) { return Err(FORMAT); }
        if header.encoded {
            terminator |= decode_historical(data, &mut [0; 45]).ok_or(FORMAT)? == 0;
        }
        Ok(())
    })?;
    if header.encoded && !revisions.is_empty() && !terminator { return Err(FORMAT); }
    Ok(Inspection { module: header.module, kind: header.kind, revisions })
}

fn validate_deltas(
    deltas: &BTreeMap<u32, Delta<'_>>, default_sid: Option<&[u8]>, has_body: bool,
) -> Result<BTreeSet<Sid>, DecodeError> {
    let mut revisions = BTreeSet::new();
    for delta in deltas.values() {
        let missing = |serial: &u32| !deltas.contains_key(serial);
        if (delta.predecessor != 0 && missing(&delta.predecessor))
            || delta.include.iter().chain(&delta.exclude).chain(&delta.ignore).any(missing)
            || (!delta.removed && !revisions.insert(delta.sid))
        {
            return Err(FORMAT);
        }
    }
    if deltas.is_empty() || (!revisions.is_empty() && !has_body) { return Err(FORMAT); }
    if let Some(default) = default_sid { sid(default)?; }
    Ok(revisions)
}

pub(super) fn recreates(archive: &[u8], module: &[u8], working: &[u8], context: &keywords::Context<'_>) -> Result<bool, DecodeError> {
    let (mut lines, deltas) = read_deltas(archive)?;
    let header = read_header(archive, &mut lines, None)?;
    validate_deltas(&deltas, header.default_sid, lines.clone().next().is_some())?;
    let module = header.module.unwrap_or(module);
    for (&serial, delta) in deltas.iter().rev().filter(|(_, delta)| !delta.removed) {
        let applied = applied_deltas(&deltas, serial, false, None)?;
        let raw = collect_revision(archive, lines.clone(), &deltas, &applied, None, None)?;
        let matches = if header.encoded {
            decode_binary(&raw, None)? == working
        } else {
            raw == working || keywords::Expansion::new(
                delta.name, module, header.kind, header.custom, context,
                newest_keyword_date(&raw, &deltas, &applied)?,
            ).render(&raw) == working
        };
        if matches { return Ok(true); }
    }
    Ok(false)
}

pub(super) fn repair_checksum(archive: &mut [u8]) -> Result<(), DecodeError> {
    let header = archive.get(..8).ok_or(FORMAT)?;
    if !header.starts_with(b"\x01h") || header[7] != b'\n'
        || !header[2..7].iter().all(u8::is_ascii_digit)
    {
        return Err(FORMAT);
    }
    seal(archive);
    inspect(archive)?;
    Ok(())
}

pub(super) fn nearest_trunk_release(archive: &[u8], release: u32) -> Result<Option<u32>, DecodeError> {
    let (_, deltas) = read_deltas(archive)?;
    Ok(deltas.values().filter(|delta| !delta.removed && delta.sid[2] == 0 && delta.sid[0] <= release)
        .map(|delta| delta.sid[0]).max())
}

pub(super) fn same_sid(left: &[u8], right: &[u8]) -> bool {
    sid(left).is_ok_and(|id| sid(right) == Ok(id))
}

pub(super) struct Removal {
    pub archive: Vec<u8>,
    pub has_live_revisions: bool,
}

pub(super) fn remove_delta(
    archive: &[u8], revision: &[u8], authorized: impl FnOnce(&[u8]) -> bool,
) -> Result<Removal, DecodeError> {
    let (requested, _) = sid(revision)?;
    let (mut lines, deltas) = read_deltas(archive)?;
    read_header(archive, &mut lines, None)?;
    let (&serial, target) = deltas.iter().find(|(_, delta)| !delta.removed && delta.sid == requested)
        .ok_or(b"SCCS revision not found".as_slice())?;
    if !authorized(target.author) { return Err(b"user is not authorized to remove SCCS delta"); }
    if deltas.values().any(|delta| !delta.removed && (delta.predecessor == serial
        || delta.include.contains(&serial) || delta.exclude.contains(&serial) || delta.ignore.contains(&serial)))
    {
        return Err(b"SCCS delta is used by another revision");
    }

    walk_weave(lines.clone(), &deltas, &BTreeSet::new(), |_, _| Ok(()))?;
    let header_end = archive.iter().position(|&byte| byte == b'\n').ok_or(FORMAT)? + 1;
    let marker = line_offset(archive, target.kind_record);
    let weave = lines.clone().next().map_or(archive.len(), |line| line_offset(archive, line));
    let mut output = b"\x01h00000\n".to_vec();
    output.extend_from_slice(&archive[header_end..marker]);
    output.push(b'R');
    output.extend_from_slice(&archive[marker + 1..weave]);

    let mut inserted = false;
    for line in lines {
        if line.starts_with(b"\x01") {
            let (code, sequence) = weave_control(line)?;
            if sequence == serial {
                inserted = code == b'I';
                continue;
            }
            if inserted { return Err(b"SCCS insertion contains another delta"); }
        }
        if !inserted { output.extend_from_slice(line); }
    }
    seal(&mut output);
    let has_live_revisions = !inspect(&output)?.revisions.is_empty();
    Ok(Removal { archive: output, has_live_revisions })
}

fn decode_revision<'a>(
    archive: &'a [u8], selection: &Selection<'_>, module: &[u8], keywords: Keywords<'_>,
    edit: Option<&Edit<'_>>, trace: Option<&NewDelta<'_>>,
) -> Result<Revision<'a>, DecodeError> {
    let (mut lines, deltas) = read_deltas(archive)?;
    let Header { module: named_module, kind, validator, custom, default_sid, encoded, branches, joint, floor, ceiling, locks, identification, null_deltas, .. } =
        read_header(archive, &mut lines, edit)?;

    let (prefix, count) = selection.revision.or(default_sid).map(sid).transpose()?.unwrap_or(([0; 4], 0));
    let new_release = if edit.is_some() && count == 1
        && deltas.values().all(|delta| delta.removed || delta.sid[0] < prefix[0])
    {
        prefix[0]
    } else {
        0
    };
    let mut ranked = None;
    let mut selected = 0;
    for (&serial, delta) in &deltas {
        let matches = if count == 1 { delta.sid[0] <= prefix[0] } else { delta.sid[..count] == prefix[..count] };
        if delta.removed || !matches || (!selection.top && count < 3 && delta.sid[2] != 0)
        {
            continue;
        }
        if let Some(cutoff) = selection.cutoff {
            if report::Date::from_delta(delta)? > cutoff { continue; }
        }
        let rank = if selection.top { [delta.sid[0], serial, 0, 0] } else { delta.sid };
        if ranked.is_none_or(|previous| rank > previous) {
            selected = serial;
            ranked = Some(rank);
        }
    }
    let delta = deltas.get(&selected).ok_or(b"SCCS revision not found".as_slice())?;
    let next = if let Some(edit) = edit {
        let mut reserved = Vec::new();
        for &(base, next) in edit.reserved {
            if !joint && sid(base)?.0 == delta.sid { return Err(b"SCCS base revision is already checked out"); }
            reserved.push(sid(next)?.0);
        }
        let next = next_sid(&deltas, delta.sid, edit.branch && branches, new_release, &reserved)?;
        let (next_id, _) = sid(&next)?;
        if !(floor..=ceiling).contains(&next_id[0]) { return Err(b"SCCS release is outside the permitted range"); }
        for lock in locks.split(|byte| byte.is_ascii_whitespace() || *byte == b',').filter(|lock| !lock.is_empty()) {
            if lock == b"a" || number(lock)? == delta.sid[0] { return Err(b"SCCS release is locked"); }
        }
        Some(next)
    } else {
        None
    };
    let mut reasons = selection.summary.then(BTreeMap::new);
    let mut applied = applied_deltas(&deltas, selected, false, reasons.as_mut())?;
    let mut excluded = listed_deltas(&deltas, selection.exclude)?;
    applied.retain(|serial| !excluded.contains(serial));
    let included = listed_deltas(&deltas, selection.include)?;
    applied.extend(included.iter().copied());
    if let Some(reasons) = &mut reasons {
        reasons.extend(excluded.iter().map(|&serial| (serial, b'X')));
        reasons.extend(included.iter().map(|&serial| (serial, b'I')));
    }

    let mut adjusted_lists = None;
    if let Some(cutoff) = selection.cutoff {
        let mut cut_off = BTreeSet::new();
        for (&serial, delta) in deltas.iter().filter(|(_, delta)| !delta.removed) {
            if (applied.contains(&serial) || reasons.is_some()) && report::Date::from_delta(delta)? > cutoff {
                if applied.remove(&serial) { cut_off.insert(serial); }
                if let Some(reasons) = &mut reasons { reasons.insert(serial, b'C'); }
            }
        }
        if edit.is_some() && !cut_off.is_empty() {
            let include = joined_sids(included.difference(&cut_off), &deltas);
            let mut effective_excludes: BTreeSet<u32> = excluded.difference(&included).copied().collect();
            effective_excludes.extend(cut_off);
            let exclude = joined_sids(effective_excludes.iter(), &deltas);
            adjusted_lists = Some((include, exclude));
        }
    }
    let summary = reasons.map(|reasons| delta_summary(&deltas, &applied, &reasons));
    let mut selection_report = Vec::new();
    if selection.report_lists {
        for (heading, serials) in [(b"Included:\n", &included), (b"Excluded:\n", &excluded)] {
            if serials.is_empty() { continue; }
            selection_report.extend_from_slice(heading);
            for serial in serials {
                selection_report.extend_from_slice(deltas[serial].name);
                selection_report.push(b'\n');
            }
        }
    }

    let mut trace = if let Some(new) = trace {
        excluded.retain(|serial| !included.contains(serial));
        Some(Trace {
            body: lines.clone().next().map_or(archive.len(), |line| line_offset(archive, line)),
            lines: Vec::new(), predecessor: selected,
            serial: deltas.keys().next_back().ok_or(FORMAT)?.checked_add(1).ok_or(FORMAT)?,
            encoded, identification, null_deltas, include: included, exclude: excluded,
            ignore: listed_deltas(&deltas, new.ignore)?,
            ids: deltas.values().filter(|delta| !delta.removed).map(|delta| delta.sid).collect(),
        })
    } else {
        None
    };

    let mut origins = Vec::new();
    let raw = collect_revision(
        archive, lines, &deltas, &applied, trace.as_mut(), selection.prefix_sid.then_some(&mut origins),
    )?;
    let raw = if encoded { decode_binary(&raw, selection.prefix_sid.then_some(&mut origins))? } else { raw };
    if matches!(keywords, Keywords::RequireWhenConfigured(_)) { check_identification(&raw, identification)?; }
    let module = named_module.unwrap_or(module);
    let expansion = match keywords {
        Keywords::Expand(context) | Keywords::RequireWhenConfigured(context) if !encoded => {
            Some(keywords::Expansion::new(
                delta.name, module, kind, custom, context, newest_keyword_date(&raw, &deltas, &applied)?,
            ))
        }
        _ => None,
    };
    let text = if selection.prefix_sid || selection.prefix_module {
        let mut output = Vec::with_capacity(raw.len());
        for (index, line) in raw.split_inclusive(newline).enumerate() {
            if selection.prefix_module {
                output.extend_from_slice(module);
                output.push(b'\t');
            }
            if selection.prefix_sid {
                let serial = origins.get(index).ok_or(FORMAT)?;
                output.extend_from_slice(deltas.get(serial).ok_or(FORMAT)?.name);
                output.push(b'\t');
            }
            if let Some(expansion) = &expansion {
                expansion.append_line(&mut output, line, index + 1);
            } else {
                output.extend_from_slice(line);
            }
        }
        output
    } else if let Some(expansion) = expansion {
        expansion.render(&raw)
    } else {
        raw
    };
    Ok(Revision { id: delta.name, text, next, summary, selection_report, adjusted_lists, trace, policy: MrPolicy { validator, kind } })
}

fn joined_sids<'a>(serials: impl Iterator<Item = &'a u32>, deltas: &BTreeMap<u32, Delta<'_>>) -> Vec<u8> {
    let mut list = Vec::new();
    for serial in serials {
        if !list.is_empty() { list.push(b','); }
        list.extend_from_slice(deltas[serial].name);
    }
    list
}

fn delta_summary(deltas: &BTreeMap<u32, Delta<'_>>, applied: &BTreeSet<u32>, reasons: &BTreeMap<u32, u8>) -> Vec<u8> {
    let mut summary = Vec::new();
    for (&serial, delta) in deltas.iter().rev().filter(|(_, delta)| !delta.removed) {
        let used = applied.contains(&serial);
        let reason = reasons.get(&serial).copied().unwrap_or(b' ');
        summary.extend_from_slice(&[
            if used { b' ' } else { b'*' },
            if used || reason == b'G' { b' ' } else { b'*' },
            if reason == b'G' { b' ' } else { reason },
            b' ',
        ]);
        for part in [delta.name, b"\t", delta.date, b" ", delta.time, b" ", delta.author, b"\n"] {
            summary.extend_from_slice(part);
        }
        for note in delta.notes.split_inclusive(newline) {
            if let Some(text) = note.strip_prefix(b"\x01m").or_else(|| note.strip_prefix(b"\x01c")) {
                summary.push(b'\t');
                summary.extend_from_slice(text.strip_prefix(b" ").or_else(|| text.strip_prefix(b"\t")).unwrap_or(text));
            }
        }
        summary.push(b'\n');
    }
    summary
}

fn collect_revision(
    archive: &[u8], lines: Lines<'_>, deltas: &BTreeMap<u32, Delta<'_>>, applied: &BTreeSet<u32>,
    mut trace: Option<&mut Trace<'_>>, mut origins: Option<&mut Vec<u32>>,
) -> Result<Vec<u8>, DecodeError> {
    let mut raw = Vec::new();
    walk_weave(lines, deltas, applied, |line, origin| {
        if let Some(serial) = origin {
            if let Some(origins) = &mut origins { origins.push(serial); }
            if let Some(trace) = &mut trace {
                let offset = line_offset(archive, line);
                trace.lines.push(offset..offset + line.len());
            }
            raw.extend_from_slice(line);
        }
        Ok(())
    })?;

    Ok(raw)
}

fn section_offset(archive: &[u8], lines: &Lines<'_>) -> usize {
    lines.clone().next().map_or(archive.len(), |line| line_offset(archive, line))
}

fn line_offset(archive: &[u8], line: &[u8]) -> usize {
    line.as_ptr() as usize - archive.as_ptr() as usize
}

pub(super) struct NewDelta<'a> {
    pub id: &'a [u8],
    pub source: &'a [u8],
    pub author: &'a [u8],
    pub timestamp: &'a [u8],
    pub ignore: Option<&'a [u8]>,
    pub report: bool,
    pub reserved: &'a [&'a [u8]],
}

pub(super) struct Notes {
    pub comment: Vec<u8>,
    pub requests: Vec<Vec<u8>>,
}

pub(super) struct DiffReport<'a> {
    pub before: Vec<&'a [u8]>,
    pub after: Vec<u8>,
    pub changes: Vec<changes::Change>,
}

pub(super) struct Update<'a> {
    pub archive: Vec<u8>,
    pub inserted: usize,
    pub deleted: usize,
    pub unchanged: usize,
    pub diff: Option<DiffReport<'a>>,
}

pub(super) fn commit<'a>(
    archive: &'a [u8], base: &Selection<'_>, delta: NewDelta<'_>, editor: &Edit<'_>,
    notes: impl FnOnce(MrPolicy<'_>) -> Result<Notes, DecodeError>,
) -> Result<Update<'a>, DecodeError> {
    let revision = decode_revision(archive, base, b"", Keywords::Raw, Some(editor), Some(&delta))?;
    if Some(revision.id) != base.revision { return Err(b"invalid SCCS checkout base SID"); }
    let trace = revision.trace.ok_or(FORMAT)?;
    check_identification(delta.source, trace.identification)?;
    let (id, count) = sid(delta.id)?;
    if !matches!(count, 2 | 4) || trace.ids.contains(&id) { return Err(b"SCCS delta SID is already used or invalid"); }
    let [base_release, _, base_branch, _] = sid(revision.id)?.0;
    let [release, level, branch, _] = id;
    let first_skipped = if trace.null_deltas && base_branch == 0 && branch == 0 && level == 1
        && release > base_release.saturating_add(1)
    {
        if release > 9999 { return Err(b"SCCS null deltas require release numbers at most 9999"); }
        base_release + 1
    } else {
        release
    };
    let null_releases: Vec<_> = (first_skipped..release).filter(|&release| {
        !trace.ids.range([release, 0, 0, 0]..[release + 1, 0, 0, 0]).any(|sid| sid[2] == 0)
    }).collect();
    if !null_releases.is_empty() {
        for &reserved in delta.reserved {
            let [release, _, branch, _] = sid(reserved)?.0;
            if branch == 0 && null_releases.binary_search(&release).is_ok() {
                return Err(b"skipped SCCS release is checked out");
            }
        }
    }
    let serial = trace.serial.checked_add(null_releases.len() as u32).ok_or(FORMAT)?;
    let predecessor = if null_releases.is_empty() { trace.predecessor } else { serial - 1 };
    if !trace.encoded && needs_encoding(delta.source) {
        return Err(b"working file needs a binary SCCS history");
    }

    let mut source = Vec::new();
    append_source(&mut source, delta.source, trace.encoded);
    let new_lines: Vec<_> = source.split_inclusive(|&byte| byte == b'\n').collect();
    let changes = changes::between(trace.lines.len(), new_lines.len(), |old, new| {
        archive[trace.lines[old].clone()] == *new_lines[new]
    }).map_err(|_| b"cannot compare SCCS revisions".as_slice())?;
    let inserted = changes.iter().map(|change| change.after.len()).sum::<usize>();
    let deleted = changes.iter().map(|change| change.before.len()).sum::<usize>();
    let unchanged = trace.lines.len() - deleted;
    let notes = notes(revision.policy)?;
    if notes.comment.contains(&0) { return Err(b"invalid SCCS delta comment"); }
    let mut output = b"\x01h00000\n".to_vec();
    output.extend_from_slice(format!("\x01s {:05}/{:05}/{:05}\n", inserted.min(99999), deleted.min(99999), unchanged.min(99999)).as_bytes());
    write_delta_header(&mut output, delta.id, &delta, serial, predecessor);
    for (record, references) in [(b"\x01i", &trace.include), (b"\x01x", &trace.exclude)] {
        if !references.is_empty() {
            output.extend_from_slice(record);
            for serial in references {
                output.extend_from_slice(format!(" {serial}").as_bytes());
            }
            output.push(b'\n');
        }
    }
    let ignore_at = output.len();
    write_requests(&mut output, &notes.requests);
    for line in notes.comment.split(|&byte| byte == b'\n') {
        output.extend_from_slice(b"\x01c ");
        output.extend_from_slice(line);
        output.push(b'\n');
    }
    output.extend_from_slice(b"\x01e\n");
    for (index, release) in null_releases.into_iter().enumerate().rev() {
        let null_serial = trace.serial + index as u32;
        let previous = if index == 0 { trace.predecessor } else { null_serial - 1 };
        output.extend_from_slice(b"\x01s 00000/00000/00000\n");
        write_delta_header(&mut output, format!("{release}.1").as_bytes(), &delta, null_serial, previous);
        output.extend_from_slice(b"\x01c AUTO NULL DELTA\n\x01e\n");
    }
    output.extend_from_slice(&archive[8..trace.body]);

    let deletion = format!("\x01D {serial}\n");
    let insertion = format!("\x01I {serial}\n");
    let end = format!("\x01E {serial}\n");
    let mut cursor = trace.body;
    for change in &changes {
        let removed = &trace.lines[change.before.clone()];
        let mut lines = removed.iter().peekable();
        while let Some(first) = lines.next() {
            let mut last = first;
            while let Some(next) = lines.next_if(|next| next.start == last.end) {
                last = next;
            }
            output.extend_from_slice(&archive[cursor..first.start]);
            output.extend_from_slice(deletion.as_bytes());
            output.extend_from_slice(&archive[first.start..last.end]);
            output.extend_from_slice(end.as_bytes());
            cursor = last.end;
        }
        if !change.after.is_empty() {
            // Anchor replacement text after the deleted rows. Insertions without a
            // deletion use the next visible row or the end of the last visible row.
            let anchor = removed.last().map(|line| line.end).unwrap_or_else(|| {
                trace.lines.get(change.before.start).map(|line| line.start)
                    .or_else(|| trace.lines.last().map(|line| line.end)).unwrap_or(archive.len())
            });
            output.extend_from_slice(&archive[cursor..anchor]);
            output.extend_from_slice(insertion.as_bytes());
            for line in &new_lines[change.after.clone()] {
                output.extend_from_slice(line);
            }
            output.extend_from_slice(end.as_bytes());
            cursor = anchor;
        }
    }
    output.extend_from_slice(&archive[cursor..]);
    seal(&mut output);

    let exact = Selection { revision: Some(delta.id), ..Selection::default() };
    if decode(&output, &exact, b"", Keywords::Raw, None)?.text != delta.source {
        return Err(b"new SCCS delta did not reproduce the working file");
    }
    if !trace.ignore.is_empty() {
        // The ignore list changes subsequent retrieval, not the edit already recorded.
        let mut record = b"\x01g".to_vec();
        for serial in trace.ignore {
            record.extend_from_slice(format!(" {serial}").as_bytes());
        }
        record.push(b'\n');
        output.splice(ignore_at..ignore_at, record);
        seal(&mut output);
        decode(&output, &exact, b"", Keywords::Raw, None)?;
    }
    let diff = delta.report.then(|| DiffReport {
        before: trace.lines.into_iter().map(|line| &archive[line]).collect(),
        after: source,
        changes,
    });
    Ok(Update { archive: output, inserted, deleted, unchanged, diff })
}

fn decode_binary(raw: &[u8], mut origins: Option<&mut Vec<u32>>) -> Result<Vec<u8>, DecodeError> {
    const INVALID: DecodeError = b"invalid SCCS binary revision";
    let mut lines = raw.split_inclusive(|&byte| byte == b'\n');
    let mut output = Vec::new();
    let mut chunk = [0; 45];
    let mut encoded_origins = origins.as_deref_mut().map(|origins| core::mem::take(origins).into_iter());
    let mut start_of_line = true;
    for line in lines.by_ref() {
        let line = line.strip_suffix(b"\n").ok_or(INVALID)?;
        let count = decode_historical(line, &mut chunk).ok_or(INVALID)?;
        if count == 0 {
            return if lines.next().is_none() { Ok(output) } else { Err(INVALID) };
        }
        let bytes = &chunk[..count];
        if let (Some(origins), Some(encoded_origins)) = (&mut origins, &mut encoded_origins) {
            let origin = encoded_origins.next().ok_or(INVALID)?;
            for &byte in bytes {
                if start_of_line { origins.push(origin); }
                start_of_line = byte == b'\n';
            }
        }
        output.extend_from_slice(bytes);
    }
    Err(INVALID)
}

fn write_delta_header(output: &mut Vec<u8>, id: &[u8], delta: &NewDelta<'_>, serial: u32, predecessor: u32) {
    output.extend_from_slice(b"\x01d D ");
    for field in [id, delta.timestamp, delta.author] {
        output.extend_from_slice(field);
        output.push(b' ');
    }
    output.extend_from_slice(format!("{serial} {predecessor}\n").as_bytes());
}

fn newest_keyword_date(
    raw: &[u8], deltas: &BTreeMap<u32, Delta<'_>>, applied: &BTreeSet<u32>,
) -> Result<Option<report::Date>, DecodeError> {
    if !raw.windows(3).any(|word| matches!(word, b"%E%" | b"%G%" | b"%U%")) { return Ok(None); }
    applied.iter().next_back().and_then(|serial| deltas.get(serial)).map(report::Date::from_delta).transpose()
}
