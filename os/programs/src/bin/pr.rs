#![no_std]
#![no_main]

extern crate alloc;

#[path = "pr/layout.rs"]
mod layout;
#[path = "common/lines.rs"]
mod lines;
#[path = "common/time_locale.rs"]
mod time_locale;

use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use dcpu32_programs::{
    calendar::{LocalTime, resolve_timezone},
    io::{diagnostic, read_byte, write_all},
    startup::Startup,
};
use dcpu32_user::{
    EINTR, EINVAL, ENOMEM, O_RDONLY, close, fstat, isatty, open,
    calendar::{TimeLocale, TimeZone, format::format_localized},
    encoding::case::CaseMapping,
    ffi::{locale_regex_case, select_environment_ctype, wcwidth},
    time::{CLOCK_REALTIME, clock_gettime},
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::signal::{SIGINT, SigAction, raise, sigaction};
use layout::{Io, Options, Tabs};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run; allocator);

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

#[cfg(target_arch = "dcpu32")]
extern "C" fn interrupt(_: i32) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

fn check_interrupt() -> Result<(), u32> {
    if INTERRUPTED.load(Ordering::Relaxed) { Err(EINTR) } else { Ok(()) }
}

struct Source {
    fd: Option<i32>,
    reader: LineReader,
    exhausted: bool,
}

impl Source {
    fn open(path: &[u8]) -> Result<Self, u32> {
        let fd = if path == b"-" { None } else { Some(open(path, O_RDONLY)?) };
        Ok(Self { fd, reader: LineReader::new(), exhausted: false })
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        if let Some(fd) = self.fd {
            let _ = close(fd);
        }
    }
}

struct GuestIo<'a> {
    sources: &'a mut [Option<Source>],
    stdin: &'a mut LineReader,
    output: &'a mut BufferedOutput,
    terminal: bool,
    ctype: CaseMapping,
}

impl Io for GuestIo<'_> {
    fn character(&self, bytes: &[u8]) -> (usize, usize) {
        self.ctype.decode(bytes).map_or((1, 0), |(ch, length)| {
            (length, usize::try_from(wcwidth(ch as i32)).unwrap_or(0))
        })
    }

    fn line(&mut self, stream: usize) -> Result<Option<&[u8]>, u32> {
        check_interrupt()?;
        let Some(source) = &mut self.sources[stream] else { return Ok(None); };
        if source.exhausted {
            return Ok(None);
        }
        let line = match source.fd {
            Some(fd) => source.reader.next(fd)?,
            None => self.stdin.next(0)?,
        };
        source.exhausted = line.is_none();
        Ok(line)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), u32> {
        check_interrupt()?;
        self.output.append(bytes)
    }

    fn pause(&mut self) -> Result<(), u32> {
        if !self.terminal {
            return Ok(());
        }
        check_interrupt()?;
        self.output.flush()?;
        let fd = open(b"/dev/tty", O_RDONLY)?;
        let result = (|| {
            write_all(2, b"\x07")?;
            while let Some(byte) = read_byte(fd)? {
                if byte == b'\n' { break; }
            }
            Ok(())
        })();
        result.and(close(fd))
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { select_environment_ctype() };
    let ctype = locale_regex_case();
    let Some((options, mut paths)) = parse(start, ctype) else {
        diagnostic(b"pr", b"", b"usage: pr [+page] [-column] [-adfFmprt] [-e[char][gap]] [-h header] [-i[char][gap]] [-l lines] [-n[char][width]] [-o offset] [-s[char]] [-w width] [file ...]");
        return 2;
    };
    if paths.is_empty() {
        paths.push(b"-");
    }
    let terminal = isatty(1).unwrap_or(false);
    #[cfg(target_arch = "dcpu32")]
    if terminal && sigaction(SIGINT, Some(SigAction::handler(interrupt, 0, 0))).is_err() {
        diagnostic(b"pr", b"", b"cannot install interrupt handler");
        return 1;
    }
    let timezone = start.environment().find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or(b"");
    let mut storage = Vec::new();
    let headers = !options.plain && options.length > 10;
    let zone = if headers { resolve_timezone(timezone, &mut storage) } else { None };
    let locale = if headers {
        time_locale::from_environment(start)
    } else {
        dcpu32_user::ffi::time_locale()
    };
    let mut output = BufferedOutput::new(1);
    let mut stdin = LineReader::new();
    let mut errors = Vec::new();
    let mut failed = false;
    let mut report = |path, message, opening| {
        failed = true;
        if check_interrupt().is_err() || (opening && options.quiet) {
            return;
        }
        if terminal {
            errors.push((path, message));
        } else {
            diagnostic(b"pr", path, message);
        }
    };
    if options.merge {
        let mut sources = Vec::new();
        for path in paths {
            if check_interrupt().is_err() { break; }
            let source = Source::open(path);
            if source.is_err() {
                report(path, b"cannot open input", true);
            }
            sources.push(source.ok());
        }
        let columns = sources.len();
        let mut io = GuestIo { sources: &mut sources, output: &mut output, stdin: &mut stdin, terminal, ctype };
        if columns != 0 && format(&mut io, &options, columns, None, b"", zone.as_ref(), locale).is_err() {
            report(b"", b"cannot format or write input", false);
        }
    } else {
        for path in paths {
            if check_interrupt().is_err() { break; }
            let source = match Source::open(path) {
                Ok(source) => source,
                Err(_) => {
                    report(path, b"cannot open input", true);
                    continue;
                }
            };
            let fd = source.fd;
            let title = if fd.is_some() { path } else { b"" };
            let mut sources = [Some(source)];
            let mut io = GuestIo { sources: &mut sources, output: &mut output, stdin: &mut stdin, terminal, ctype };
            if format(&mut io, &options, options.columns, fd, title, zone.as_ref(), locale).is_err() {
                report(path, b"cannot format or write input", false);
                break;
            }
        }
    }
    if check_interrupt().is_ok() && output.flush().is_err() {
        report(b"", b"cannot write output", false);
    }
    for (path, message) in errors {
        diagnostic(b"pr", path, message);
    }
    #[cfg(target_arch = "dcpu32")]
    if check_interrupt().is_err() {
        let _ = sigaction(SIGINT, Some(SigAction::DEFAULT));
        let _ = raise(SIGINT);
        return 128 + SIGINT;
    }
    i32::from(failed)
}

fn format(
    io: &mut GuestIo<'_>, options: &Options<'_>, columns: usize, file: Option<i32>,
    title: &[u8], zone: Option<&TimeZone<'_>>, locale: &TimeLocale,
) -> Result<(), u32> {
    let mut date = Vec::new();
    if !options.plain && options.length > 10 {
        let time = match file {
            Some(fd) => fstat(fd)?.st_mtim.tv_sec,
            None => clock_gettime(CLOCK_REALTIME)?.tv_sec,
        };
        let local = LocalTime::from_zone(time, zone.ok_or(EINVAL)?).ok_or(EINVAL)?;
        format_localized(&mut |bytes: &[u8]| {
            date.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
            date.extend_from_slice(bytes);
            Ok(())
        }, b"%b %e %H:%M %Y", &local, locale)?;
    }
    layout::format(io, options, columns, options.header.unwrap_or(title), &date)
}

fn parse<'a>(start: &Startup<'a>, ctype: CaseMapping) -> Option<(Options<'a>, Vec<&'a [u8]>)> {
    let mut options = Options::default();
    let mut args = start.operands().peekable();
    while let Some(word) = args.next_if(|word| word.len() > 1 && matches!(word[0], b'-' | b'+')) {
        if word == b"--" { break; }
        if word[0] == b'+' {
            options.first_page = number(&word[1..])?.try_into().ok()?;
            continue;
        }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            let option = flags;
            flags = rest;
            match flag {
                b'a' => options.across = true,
                b'd' => options.double = true,
                b'f' | b'F' => {
                    options.form_feed = true;
                    options.pause_first |= flag == b'f';
                }
                b'm' => options.merge = true,
                b'p' => options.pause_each = true,
                b'r' => options.quiet = true,
                b't' => options.plain = true,
                b'h' | b'l' | b'o' | b'w' => {
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    match flag {
                        b'h' => options.header = Some(value),
                        b'l' => options.length = number(value)?,
                        b'o' => options.offset = unsigned(value)?,
                        _ => options.width = Some(number(value)?),
                    }
                    break;
                }
                b'e' | b'i' | b'n' => {
                    let (marker, digits) = match rest.first() {
                        Some(byte) if !byte.is_ascii_digit() => rest.split_at(ctype.decode(rest)?.1),
                        _ => (b"\t".as_slice(), rest),
                    };
                    let width = if digits.is_empty() { 0 } else { unsigned(digits)? };
                    let tabs = Tabs { marker, gap: if width == 0 { 8 } else { width } };
                    match flag {
                        b'e' => options.input_tabs = Some(tabs),
                        b'i' => options.output_tabs = Some(tabs),
                        _ => options.numbers = Some((marker, if width == 0 { 5 } else { width })),
                    }
                    break;
                }
                b's' => {
                    options.separator = Some(if rest.is_empty() { b"\t" }
                        else if ctype.decode(rest)?.1 == rest.len() { rest }
                        else { return None; });
                    break;
                }
                b'0'..=b'9' => {
                    let length = option.iter().take_while(|byte| byte.is_ascii_digit()).count();
                    options.columns = number(&option[..length])?;
                    flags = &option[length..];
                }
                _ => return None,
            }
        }
    }
    if options.merge && (options.columns != 1 || options.across) {
        return None;
    }
    // Leave room for column arithmetic and the page trailer.
    if [options.columns, options.length, options.width.unwrap_or(72), options.offset,
        options.numbers.map_or(0, |(_, width)| width)].iter().any(|&value| value > i32::MAX as usize)
    {
        return None;
    }
    Some((options, args.collect()))
}

fn number(bytes: &[u8]) -> Option<usize> {
    unsigned(bytes).filter(|&value| value != 0)
}

fn unsigned(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(bytes).ok()?.parse().ok()
}
