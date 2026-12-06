//! Selection and dataspec rendering for an SCCS v4 history.
use alloc::{format, vec::Vec};

use super::{
    DecodeError, Delta, FORMAT, Header, applied_deltas, collect_revision, control, decode_binary,
    keywords::{Context, Expansion}, newest_keyword_date, newline, number, read_deltas, read_header, section_offset, sid,
};

const DEFAULT: &[u8] = br":Dt:\t:DL:\nMRs:\n:MR:COMMENTS:\n:C:";

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Date([u32; 6]);

impl Date {
    pub(crate) fn cutoff(value: &[u8]) -> Result<Self, DecodeError> {
        if !(2..=12).contains(&value.len()) || value.len() % 2 != 0 { return Err(FORMAT); }
        let mut date = [0, 12, 31, 23, 59, 59];
        for (index, field) in value.chunks_exact(2).enumerate() {
            date[index] = number(field)?;
            if index == 0 { date[0] = year(date[0]); }
            if index == 1 { date[2] = month_days(date[0], date[1]).ok_or(FORMAT)?; }
        }
        Self::validate(date)
    }

    pub(crate) fn get_cutoff(value: &[u8]) -> Result<Self, DecodeError> {
        let pieces = value.split(|byte| !byte.is_ascii_digit()).filter(|part| !part.is_empty())
            .flat_map(|part| part.chunks(2));
        let mut compact = [0; 12];
        let mut count = 0;
        for piece in pieces {
            let pair = compact.get_mut(count..count + 2).ok_or(FORMAT)?;
            if piece.len() == 1 { pair.copy_from_slice(&[b'0', piece[0]]); }
            else { pair.copy_from_slice(piece); }
            count += 2;
        }
        Self::cutoff(&compact[..count])
    }

    pub(super) fn from_delta(delta: &Delta<'_>) -> Result<Self, DecodeError> {
        let mut date = [0; 6];
        let mut fields = delta.date.split(|&byte| byte == b'/').chain(delta.time.split(|&byte| byte == b':'));
        let yyyy = fields.next().ok_or(FORMAT)?;
        date[0] = number(yyyy)?;
        if yyyy.len() == 2 { date[0] = year(date[0]); }
        for item in &mut date[1..] { *item = number(fields.next().ok_or(FORMAT)?)?; }
        if fields.next().is_some() { return Err(FORMAT); }
        Self::validate(date)
    }

    pub(crate) fn from_clock_fields(fields: [u32; 6]) -> Self { Self(fields) }

    pub(super) fn keyword_parts(self) -> [[u8; 8]; 3] {
        let [year, month, day, hour, minute, second] = self.0.map(|value| {
            [b'0' + ((value / 10) % 10) as u8, b'0' + (value % 10) as u8]
        });
        let join = |[a, b]: [u8; 2], [c, d]: [u8; 2], [e, f]: [u8; 2], separator| [a, b, separator, c, d, separator, e, f];
        [
            join(year, month, day, b'/'),
            join(month, day, year, b'/'),
            join(hour, minute, second, b':'),
        ]
    }

    fn validate(date: [u32; 6]) -> Result<Self, DecodeError> {
        let [year, month, day, hour, minute, second] = date;
        if day == 0 || day > month_days(year, month).ok_or(FORMAT)?
            || hour > 23 || minute > 59 || second > 59
        {
            return Err(FORMAT);
        }
        Ok(Self(date))
    }
}

fn year(two_digits: u32) -> u32 {
    two_digits + if two_digits >= 69 { 1900 } else { 2000 }
}

fn month_days(year: u32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(28 + u32::from(year % 4 == 0 && (year % 100 != 0 || year % 400 == 0))),
        _ => None,
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Direction {
    #[default]
    Exact,
    Earlier,
    Later,
}

#[derive(Default)]
pub(crate) struct Options<'a> {
    pub all: bool,
    pub revision: Option<&'a [u8]>,
    pub explicit_revision: bool,
    pub cutoff: Option<Date>,
    pub direction: Direction,
    pub dataspec: Option<&'a [u8]>,
}

pub(crate) fn print(
    archive: &[u8], name: &[u8], path: &[u8], full_path: &[u8], module: &[u8],
    now: Option<Date>, options: &Options<'_>, mut output: impl FnMut(&[u8]) -> Result<(), DecodeError>,
) -> Result<(), DecodeError> {
    let (mut lines, deltas) = read_deltas(archive)?;
    let header = read_header(archive, &mut lines, None)?;
    let available = || deltas.iter().rev().filter(|(_, delta)| options.all || !delta.removed);
    let anchor = if let Some(id) = options.revision {
        let (id, _) = sid(id)?;
        Some(available().find(|(_, delta)| delta.sid == id).map(|(&serial, _)| serial)
            .ok_or(b"SCCS revision not found".as_slice())?)
    } else if options.explicit_revision || (options.direction == Direction::Exact && options.dataspec.is_some()) {
        available().next().map(|(&serial, _)| serial)
    } else {
        None
    };
    let default = options.dataspec.is_none() && !options.explicit_revision
        && options.cutoff.is_none() && options.direction == Direction::Exact;

    if default {
        output(path)?;
        output(b":\n\n")?;
    }
    let body = &archive[section_offset(archive, &lines)..];
    let module = header.module.unwrap_or(module);
    let mut buffer = Vec::new();
    for (&serial, delta) in available() {
        let selected = match options.cutoff {
            Some(cutoff) if options.direction == Direction::Earlier => Date::from_delta(delta)? <= cutoff,
            Some(cutoff) => Date::from_delta(delta)? >= cutoff,
            None => anchor.is_none_or(|anchor| match options.direction {
                Direction::Exact => serial == anchor,
                Direction::Earlier => serial <= anchor,
                Direction::Later => serial >= anchor,
            }),
        };
        if !selected { continue; }
        let mut render = Render {
            name, path: full_path, module, header: &header,
            body, delta, serial, gotten: None,
        };
        let mut get = || {
            let applied = applied_deltas(&deltas, serial, delta.removed, None)?;
            let raw = collect_revision(archive, lines.clone(), &deltas, &applied, None, None)?;
            if header.encoded && !(delta.removed && raw.is_empty()) { decode_binary(&raw, None) }
            else {
                let context = Context { name, path: full_path, now };
                let latest = newest_keyword_date(&raw, &deltas, &applied)?;
                Ok(Expansion::new(delta.name, module, header.kind, header.custom, &context, latest).render(&raw))
            }
        };
        render.format(options.dataspec.unwrap_or(DEFAULT), &mut buffer, &mut get)?;
        buffer.push(b'\n');
        output(&buffer)?;
        buffer.clear();
    }
    Ok(())
}

struct Render<'a> {
    name: &'a [u8],
    path: &'a [u8],
    module: &'a [u8],
    header: &'a Header<'a>,
    body: &'a [u8],
    delta: &'a Delta<'a>,
    serial: u32,
    gotten: Option<Vec<u8>>,
}

impl Render<'_> {
    fn format(
        &mut self, mut spec: &[u8], out: &mut Vec<u8>,
        get: &mut impl FnMut() -> Result<Vec<u8>, DecodeError>,
    ) -> Result<(), DecodeError> {
        while let Some((&byte, rest)) = spec.split_first() {
            spec = rest;
            if byte == b'\\' {
                if let Some((&escaped, after)) = rest.split_first() {
                    match escaped {
                        b'n' if after.is_empty() => break,
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'\\' => out.push(b'\\'),
                        _ => out.extend_from_slice(&[byte, escaped]),
                    }
                    spec = after;
                    continue;
                }
            }
            if byte == b':' {
                let key = match rest {
                    [key, b':', ..] => Some(&rest[..1]),
                    [_, _, b':', ..] => Some(&rest[..2]),
                    _ => None,
                };
                if let Some(key) = key {
                    if self.field(key, out, get)? {
                        spec = &rest[key.len() + 1..];
                        continue;
                    }
                }
            }
            out.push(byte);
        }
        Ok(())
    }

    fn field(
        &mut self, key: &[u8], out: &mut Vec<u8>,
        get: &mut impl FnMut() -> Result<Vec<u8>, DecodeError>,
    ) -> Result<bool, DecodeError> {
        let delta = self.delta;
        let h = self.header;
        let date = |index| delta.date.split(|&byte| byte == b'/').nth(index).unwrap_or_default();
        let time = |index| delta.time.split(|&byte| byte == b':').nth(index).unwrap_or_default();
        let flag = |code| flag_value(h.flags, code);
        let text = match key {
            b"Dt" => return self.composite(b":DT: :I: :D: :T: :P: :DS: :DP:", out, get),
            b"DI" => return self.composite(b":Dn:/:Dx:/:Dg:", out, get),
            b"W" => return self.composite(b":Z::M:\t:I:", out, get),
            b"A" => return self.composite(b":Z::Y: :M: :I::Z:", out, get),
            b"DL" => return self.composite(b":Li:/:Ld:/:Lu:", out, get),
            b"Li" | b"Ld" | b"Lu" => {
                let index = match key[1] { b'i' => 0, b'd' => 1, _ => 2 };
                let count = number(delta.stats.split(|&byte| byte == b'/').nth(index).ok_or(FORMAT)?)?;
                out.extend_from_slice(format!("{count:05}").as_bytes());
                return Ok(true);
            }
            b"DT" => delta.kind_record,
            b"I" => delta.name,
            b"B" | b"S" if delta.sid[2] == 0 => b"",
            b"R" | b"L" | b"B" | b"S" | b"DS" | b"DP" => {
                let n = match key {
                    b"R" => delta.sid[0], b"L" => delta.sid[1], b"B" => delta.sid[2],
                    b"S" => delta.sid[3], b"DS" => self.serial, _ => delta.predecessor,
                };
                out.extend_from_slice(format!("{n}").as_bytes());
                return Ok(true);
            }
            b"D" => return self.composite(b":Dy:/:Dm:/:Dd:", out, get),
            b"Dy" => { let y = date(0); &y[y.len().saturating_sub(2)..] }
            b"Dm" => date(1),
            b"Dd" => date(2),
            b"T" => delta.time,
            b"Th" => time(0),
            b"Tm" => time(1),
            b"Ts" => time(2),
            b"P" => delta.author,
            b"Dn" | b"Dx" | b"Dg" => {
                let numbers = match key[1] { b'n' => &delta.include, b'x' => &delta.exclude, _ => &delta.ignore };
                for (index, serial) in numbers.iter().enumerate() {
                    if index != 0 { out.push(b' '); }
                    out.extend_from_slice(format!("{serial}").as_bytes());
                }
                return Ok(true);
            }
            b"MR" | b"C" => {
                let marker = if key == b"MR" { b"\x01m" } else { b"\x01c" };
                for line in delta.notes.split_inclusive(newline) {
                    if let Some(text) = line.strip_prefix(marker) {
                        out.extend_from_slice(text.strip_prefix(b" ").or_else(|| text.strip_prefix(b"\t")).unwrap_or(text));
                    }
                }
                return Ok(true);
            }
            b"UN" => if h.users.is_empty() { b"none\n" } else { h.users },
            b"FL" => { print_flags(h, out); return Ok(true); }
            b"Y" => h.kind,
            b"MF" => yes_no(h.validator.is_some()),
            b"MP" => h.validator.unwrap_or(b"none"),
            b"KF" => yes_no(h.identification.is_some()),
            b"KV" => h.identification.unwrap_or_default(),
            b"BF" => yes_no(h.branches),
            b"J" => yes_no(h.joint),
            b"LK" => flag(b'l').unwrap_or(b"none"),
            b"Q" => h.custom,
            b"M" => self.module,
            b"FB" => flag(b'f').unwrap_or(b"none"),
            b"CB" => flag(b'c').unwrap_or(b"none"),
            b"Ds" => h.default_sid.unwrap_or(b"none"),
            b"ND" => yes_no(flag(b'n').is_some()),
            b"FD" => if h.description.is_empty() { b"none\n" } else { h.description },
            b"BD" => self.body,
            b"GB" => {
                if self.gotten.is_none() { self.gotten = Some(get()?); }
                self.gotten.as_deref().unwrap_or_default()
            }
            b"Z" => b"@(#)",
            b"F" => self.name,
            b"PN" => self.path,
            _ => return Ok(false),
        };
        out.extend_from_slice(text);
        Ok(true)
    }

    fn composite(
        &mut self, spec: &[u8], out: &mut Vec<u8>, get: &mut impl FnMut() -> Result<Vec<u8>, DecodeError>,
    ) -> Result<bool, DecodeError> {
        self.format(spec, out, get)?;
        Ok(true)
    }
}

fn flag_value(flags: &[u8], key: u8) -> Option<&[u8]> {
    flags.split_inclusive(newline).filter_map(|line| control(line, b'f'))
        .filter_map(|line| line.strip_prefix(&[key]).map(<[u8]>::trim_ascii)).last()
}

fn print_flags(header: &Header<'_>, out: &mut Vec<u8>) {
    for (flag, label, with_value) in [
        (b'b', b"branch".as_slice(), false), (b'c', b"ceiling", true), (b'd', b"default SID", true),
        (b'e', b"encoded", false), (b'f', b"floor", true), (b'i', b"id keywd err/warn", false),
        (b'j', b"joint edit", false), (b'l', b"locked releases", true), (b'm', b"module", true),
        (b'n', b"null delta", false), (b'q', b"csect name", true), (b't', b"type", true),
        (b'v', b"validate MRs", true),
    ] {
        if flag == b'e' && !header.encoded { continue; }
        if let Some(value) = flag_value(header.flags, flag) {
            out.extend_from_slice(label);
            if with_value {
                out.push(b'\t');
                out.extend_from_slice(value);
            }
            out.push(b'\n');
        }
    }
}

fn yes_no(present: bool) -> &'static [u8] {
    if present { b"yes" } else { b"no" }
}
