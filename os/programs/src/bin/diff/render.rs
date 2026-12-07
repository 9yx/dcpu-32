//! Render a sequence of edit regions in the POSIX diff output formats.
use core::{fmt, fmt::Write, ops::Range};
use dcpu32_programs::{calendar::LocalTime, calendar_format, io::number};
use dcpu32_user::{EINVAL, EIO, calendar::{TimeZone, format::format_localized}, ffi::time_locale, stat::Timespec};
use super::{changes::Change, lines::BufferedOutput};

#[derive(Clone, Copy)]
pub(super) enum Format {
    Normal,
    Ed,
    Forward,
    Context(usize),
    Unified(usize),
}

impl Format {
    pub(super) fn has_header(self) -> bool {
        matches!(self, Self::Context(_) | Self::Unified(_))
    }
}

pub(super) struct File<'a> {
    pub(super) name: &'a [u8],
    pub(super) stamp: Timespec,
    pub(super) lines: &'a [&'a [u8]],
}

pub(super) fn write(
    output: &mut BufferedOutput, format: Format, zone: Option<&TimeZone<'_>>,
    left: File<'_>, right: File<'_>, changes: &[Change],
) -> Result<(), u32> {
    let output = &mut Output(output);
    match format {
        Format::Normal => write_normal(output.0, left.lines, right.lines, changes),
        Format::Ed => changes.iter().rev().try_for_each(|change| ed(output, right.lines, change, false)),
        Format::Forward => changes.iter().try_for_each(|change| ed(output, right.lines, change, true)),
        Format::Context(width) | Format::Unified(width) => {
            let unified = matches!(format, Format::Unified(_));
            header(output, if unified { b"--- " } else { b"*** " }, &left, zone, unified)?;
            header(output, if unified { b"+++ " } else { b"--- " }, &right, zone, unified)?;
            let mut first = 0;
            while first < changes.len() {
                let mut end = first + 1;
                while end < changes.len()
                    && changes[end].before.start - changes[end - 1].before.end <= width.saturating_mul(2)
                {
                    end += 1;
                }
                let group = &changes[first..end];
                let front = width.min(group[0].before.start).min(group[0].after.start);
                let last = &group[group.len() - 1];
                let back = width.min(left.lines.len() - last.before.end).min(right.lines.len() - last.after.end);
                let a = group[0].before.start - front..last.before.end + back;
                let b = group[0].after.start - front..last.after.end + back;
                if unified {
                    unified_group(output, left.lines, right.lines, group, a, b)?;
                } else {
                    context_group(output, left.lines, right.lines, group, a, b)?;
                }
                first = end;
            }
            Ok(())
        }
    }
}

pub(super) fn write_normal(
    output: &mut BufferedOutput, left: &[&[u8]], right: &[&[u8]], changes: &[Change],
) -> Result<(), u32> {
    normal(&mut Output(output), left, right, changes)
}

fn action(change: &Change) -> u8 {
    if change.before.is_empty() { b'a' } else if change.after.is_empty() { b'd' } else { b'c' }
}

fn normal(
    output: &mut Output<'_>, left: &[&[u8]], right: &[&[u8]], changes: &[Change],
) -> Result<(), u32> {
    for change in changes {
        output.range(&change.before, false, b",")?;
        output.bytes(&[action(change)])?;
        output.range(&change.after, false, b",")?;
        output.bytes(b"\n")?;
        output.lines(b"< ", &left[change.before.clone()])?;
        if action(change) == b'c' {
            output.bytes(b"---\n")?;
        }
        output.lines(b"> ", &right[change.after.clone()])?;
    }
    Ok(())
}

fn ed(output: &mut Output<'_>, right: &[&[u8]], change: &Change, forward: bool) -> Result<(), u32> {
    let command = [action(change)];
    if forward {
        output.bytes(&command)?;
        output.range(&change.before, false, b" ")?;
    } else {
        output.range(&change.before, false, b",")?;
        output.bytes(&command)?;
    }
    output.bytes(b"\n")?;
    if change.after.is_empty() {
        return Ok(());
    }

    let lines = &right[change.after.clone()];
    for &line in lines {
        output.bytes(if !forward && line == b".\n" { b"..\n" } else { line })?;
    }
    output.bytes(b".\n")?;
    if !forward {
        for (index, &line) in lines.iter().enumerate() {
            if line == b".\n" {
                output.number((change.before.start + index + 1) as u64)?;
                output.bytes(b"s/^\\.\\.$/./\n")?;
            }
        }
    }
    Ok(())
}

fn unified_group(
    output: &mut Output<'_>, left: &[&[u8]], right: &[&[u8]], group: &[Change],
    a: Range<usize>, b: Range<usize>,
) -> Result<(), u32> {
    output.bytes(b"@@ -")?;
    output.range(&a, true, b",")?;
    output.bytes(b" +")?;
    output.range(&b, true, b",")?;
    output.bytes(b" @@\n")?;
    let mut previous = a.start;
    for change in group {
        output.lines(b" ", &left[previous..change.before.start])?;
        output.lines(b"-", &left[change.before.clone()])?;
        output.lines(b"+", &right[change.after.clone()])?;
        previous = change.before.end;
    }
    output.lines(b" ", &left[previous..a.end])
}

fn context_group(
    output: &mut Output<'_>, left: &[&[u8]], right: &[&[u8]], group: &[Change],
    a: Range<usize>, b: Range<usize>,
) -> Result<(), u32> {
    output.bytes(b"***************\n*** ")?;
    output.range(&a, false, b",")?;
    output.bytes(b" ****\n")?;
    context_side(output, left, group, a, false)?;
    output.bytes(b"--- ")?;
    output.range(&b, false, b",")?;
    output.bytes(b" ----\n")?;
    context_side(output, right, group, b, true)
}

fn context_side(
    output: &mut Output<'_>, lines: &[&[u8]], group: &[Change], extent: Range<usize>, after: bool,
) -> Result<(), u32> {
    let mut previous = extent.start;
    for change in group {
        let span = if after { &change.after } else { &change.before };
        output.lines(b"  ", &lines[previous..span.start])?;
        let flag = match action(change) {
            b'c' => b"! ",
            _ if after => b"+ ",
            _ => b"- ",
        };
        output.lines(flag, &lines[span.clone()])?;
        previous = span.end;
    }
    output.lines(b"  ", &lines[previous..extent.end])
}

fn header(
    output: &mut Output<'_>, prefix: &[u8], file: &File<'_>, zone: Option<&TimeZone<'_>>, unified: bool,
) -> Result<(), u32> {
    let clock = LocalTime::from_zone(file.stamp.tv_sec, zone.ok_or(EINVAL)?).ok_or(EINVAL)?;
    output.bytes(prefix)?;
    output.bytes(file.name)?;
    if unified {
        output.bytes(b"\t")?;
        calendar_format::format(output, "%Y-%m-%d %H:%M:%S", &clock).map_err(|_| EIO)?;
        write!(output, ".{:09} ", file.stamp.tv_nsec).map_err(|_| EIO)?;
        calendar_format::format(output, "%z", &clock).map_err(|_| EIO)?;
    } else {
        output.bytes(b" ")?;
        format_localized(&mut |bytes: &[u8]| {
            // A locale format can contain line breaks, but each header occupies one line.
            for (index, part) in bytes.split(|&byte| matches!(byte, b'\n' | b'\r')).enumerate() {
                if index != 0 { output.bytes(b" ")?; }
                output.bytes(part)?;
            }
            Ok(())
        }, b"%c", &clock, time_locale())?;
    }
    output.bytes(b"\n")
}

struct Output<'a>(&'a mut BufferedOutput);

impl Output<'_> {
    fn bytes(&mut self, data: &[u8]) -> Result<(), u32> {
        self.0.append(data)
    }

    fn number(&mut self, n: u64) -> Result<(), u32> {
        self.bytes(number(n, &mut [0; 20]))
    }

    fn range(&mut self, range: &Range<usize>, unified: bool, separator: &[u8]) -> Result<(), u32> {
        let start = range.start + usize::from(!range.is_empty());
        self.number(start as u64)?;
        if range.len() > 1 || (unified && range.is_empty()) {
            self.bytes(separator)?;
            let end = if unified { range.len() } else { range.end };
            self.number(end as u64)?;
        }
        Ok(())
    }

    fn lines(&mut self, prefix: &[u8], lines: &[&[u8]]) -> Result<(), u32> {
        for line in lines {
            self.bytes(prefix)?;
            self.bytes(line)?;
            if !line.ends_with(b"\n") {
                self.bytes(b"\n\\ No newline at end of file\n")?;
            }
        }
        Ok(())
    }
}

impl fmt::Write for Output<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.bytes(text.as_bytes()).map_err(|_| fmt::Error)
    }
}
