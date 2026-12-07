#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/time_locale.rs"]
mod time_locale;

use alloc::vec::Vec;
use core::fmt::{self, Write};
use dcpu32_programs::{
    calendar::{resolve_timezone, LocalTime},
    io::{diagnostic, write_all},
    startup::Startup,
    terminal_messages::{device_path, terminal_name},
};
use dcpu32_user::{
    close, open, stat, tcgetsid, ttyname, EINVAL, EIO, ENODEV, ENOTTY, ENXIO,
    O_NOCTTY, O_RDONLY, TTY_NAME_MAX,
    calendar::{TimeLocale, TimeZone, format::format_localized},
    stat::{Stat, S_IFCHR, S_IFMT},
    time::{clock_gettime, last_realtime_change, CLOCK_REALTIME},
    utmpx::{self, Utmpx, BOOT_TIME, DEAD_PROCESS, INIT_PROCESS, LOGIN_PROCESS, NEW_TIME, OLD_TIME, USER_PROCESS},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const USERS: u16 = 1 << USER_PROCESS;
const CLOCK_TIMES: u16 = (1 << OLD_TIME) | (1 << NEW_TIME);
const ALL: u16 = USERS | (1 << BOOT_TIME) | (1 << DEAD_PROCESS) | (1 << INIT_PROCESS)
    | (1 << LOGIN_PROCESS) | CLOCK_TIMES;

#[derive(Default)]
struct Options {
    records: u16,
    current: bool,
    state: bool,
    idle: bool,
    headings: bool,
    quick: bool,
    short: bool,
}

impl Options {
    fn parse<'a>(start: &Startup<'a>) -> Result<(Self, Option<&'a [u8]>), u32> {
        let mut args = start.operands().peekable();
        let mut options = Self::default();
        while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
            args.next();
            if arg == b"--" {
                break;
            }
            for &flag in &arg[1..] {
                match flag {
                    b'a' => {
                        options.records |= ALL;
                        options.state = true;
                        options.idle = true;
                    }
                    b'b' => options.records |= 1 << BOOT_TIME,
                    b'd' => options.records |= 1 << DEAD_PROCESS,
                    b'l' => options.records |= 1 << LOGIN_PROCESS,
                    b'p' => options.records |= 1 << INIT_PROCESS,
                    // DCPU-32 has no init run levels or corresponding records.
                    b'r' => options.records |= 1 << 1,
                    b't' => options.records |= CLOCK_TIMES,
                    b'H' => options.headings = true,
                    b'm' => options.current = true,
                    b'q' => options.quick = true,
                    b's' => options.short = true,
                    b'T' => options.state = true,
                    b'u' => options.idle = true,
                    _ => return Err(EINVAL),
                }
            }
        }
        let file = match (args.next(), args.next()) {
            (Some(b"am"), Some(b"i" | b"I")) if args.next().is_none() => {
                options.current = true;
                None
            }
            (file, None) => file,
            _ => return Err(EINVAL),
        };
        if options.records == 0 {
            options.records = USERS;
        }
        if options.quick {
            options = Self { records: USERS, quick: true, ..Self::default() };
        }
        Ok((options, file))
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let (options, file) = match Options::parse(start) {
        Ok(value) => value,
        Err(_) => {
            diagnostic(b"who", b"", b"usage: who [-abdHlmprstTuq] [file] | who am i");
            return 2;
        }
    };
    match report(start, options, file) {
        Ok(()) => 0,
        Err(_) => {
            diagnostic(b"who", file.unwrap_or_default(), b"cannot read or report accounting records");
            1
        }
    }
}

fn report(start: &Startup<'_>, options: Options, file: Option<&[u8]>) -> Result<(), u32> {
    let mut terminal = [0; TTY_NAME_MAX];
    let current = if options.current {
        match current_terminal(&mut terminal) {
            Ok((line, sid)) => Some((line, sid)),
            Err(ENXIO | ENODEV | ENOTTY) => return Ok(()),
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    let mut zone_data = Vec::new();
    let zone = if options.quick {
        None
    } else {
        let name = start.environment().find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or_default();
        resolve_timezone(name, &mut zone_data)
    };
    let locale = if options.quick { dcpu32_user::ffi::time_locale() } else { time_locale::from_environment(start) };
    let now = options.idle.then(|| clock_gettime(CLOCK_REALTIME).map(|time| time.tv_sec).ok()).flatten();
    let mut count = 0;
    if options.headings {
        let mut heading = Line::new();
        heading.bytes(b"NAME")?;
        if options.state {
            heading.bytes(b" S")?;
        }
        heading.bytes(b" LINE TIME")?;
        if options.idle {
            heading.bytes(b" IDLE PID")?;
        }
        heading.finish()?;
    }
    let clock_change = if file.is_none() && !options.current && options.records & CLOCK_TIMES != 0 {
        last_realtime_change()?
    } else {
        None
    };
    let records = if clock_change.is_some() { options.records & !CLOCK_TIMES } else { options.records };
    if records != 0 {
        utmpx::visit(file, |entry| {
            if records & (1 << entry.ut_type) == 0 {
                return Ok(());
            }
            let line = terminal_name(text(&entry.ut_line));
            if let Some((selected, sid)) = current {
                if entry.ut_type != USER_PROCESS || (line, entry.ut_pid) != (selected, sid) {
                    return Ok(());
                }
            }
            if options.quick {
                if count != 0 {
                    write_all(1, b" ")?;
                }
                write_all(1, text(&entry.ut_user))?;
                count += 1;
                return Ok(());
            }
            print_entry(entry, line, zone.as_ref(), locale, now, &options)
        })?;
    }
    if let Some((before, after)) = clock_change {
        for (ut_type, ut_tv) in [(OLD_TIME, before), (NEW_TIME, after)] {
            print_entry(Utmpx { ut_type, ut_tv, ..Utmpx::EMPTY }, b"", zone.as_ref(), locale, now, &options)?;
        }
    }
    if options.quick {
        let mut line = Line::new();
        writeln!(line, "\n# users={count}").map_err(|_| EIO)?;
        line.flush()?;
    }
    Ok(())
}

fn current_terminal(output: &mut [u8; TTY_NAME_MAX]) -> Result<(&[u8], i32), u32> {
    let fd = open(b"/dev/tty", O_RDONLY | O_NOCTTY)?;
    let result = tcgetsid(fd).and_then(|sid| {
        ttyname(fd, output).map(|name| (terminal_name(name.to_bytes()), sid))
    });
    let closed = close(fd);
    let terminal = result?;
    closed?;
    Ok(terminal)
}

fn text(field: &[u8]) -> &[u8] {
    field.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn terminal_info(line: &[u8]) -> Option<Stat> {
    let mut buffer = [0; TTY_NAME_MAX];
    stat(device_path(line, &mut buffer)?).ok().filter(|info| info.st_mode & S_IFMT == S_IFCHR)
}

fn print_entry(
    entry: Utmpx, terminal: &[u8], zone: Option<&TimeZone<'_>>, locale: &TimeLocale, now: Option<i64>, options: &Options,
) -> Result<(), u32> {
    let mut line = Line::new();
    let (name, device) = match entry.ut_type {
        BOOT_TIME => (b"".as_slice(), b"system boot".as_slice()),
        LOGIN_PROCESS => (b"LOGIN".as_slice(), terminal),
        OLD_TIME => (b"".as_slice(), b"old time".as_slice()),
        NEW_TIME => (b"".as_slice(), b"new time".as_slice()),
        _ => (text(&entry.ut_user), terminal),
    };
    let info = if options.state || options.idle { terminal_info(terminal) } else { None };
    line.bytes(name)?;
    if options.state && entry.ut_type != LOGIN_PROCESS {
        let state = match info {
            Some(info) if info.st_mode & 0o022 != 0 => b'+',
            Some(_) => b'-',
            None if terminal.is_empty() => b' ',
            None => b'?',
        };
        line.bytes(&[b' ', state])?;
    }
    line.bytes(b" ")?;
    line.bytes(device)?;
    line.bytes(b" ")?;
    let local = LocalTime::from_zone(entry.ut_tv.tv_sec, zone.ok_or(EINVAL)?).ok_or(EINVAL)?;
    format_localized(&mut |bytes: &[u8]| line.bytes(bytes), b"%b %e %H:%M", &local, locale)?;
    if options.idle && entry.ut_type == USER_PROCESS {
        line.bytes(b" ")?;
        match now.zip(info).filter(|(_, info)| info.st_atim.tv_sec != 0 || info.st_atim.tv_nsec != 0) {
            Some((now, info)) => {
                let elapsed = now.saturating_sub(info.st_atim.tv_sec).max(0);
                match elapsed {
                    0..=59 => line.bytes(b".")?,
                    86_401.. => line.bytes(b"old")?,
                    _ => write!(line, "{:02}:{:02}", elapsed / 3600, elapsed / 60 % 60)
                        .map_err(|_| EIO)?,
                }
            }
            None => line.bytes(b"?")?,
        }
    }
    if !options.short && (options.idle || entry.ut_type != USER_PROCESS) && entry.ut_pid > 0 {
        write!(line, " {}", entry.ut_pid).map_err(|_| EIO)?;
    }
    if !options.short && entry.ut_type == DEAD_PROCESS {
        line.bytes(b" term=? exit=?")?;
    }
    line.finish()
}

struct Line {
    data: [u8; 160],
    used: usize,
}

impl Line {
    fn new() -> Self {
        Self { data: [0; 160], used: 0 }
    }

    fn flush(&mut self) -> Result<(), u32> {
        write_all(1, &self.data[..self.used])?;
        self.used = 0;
        Ok(())
    }

    fn bytes(&mut self, mut data: &[u8]) -> Result<(), u32> {
        while !data.is_empty() {
            if self.used == self.data.len() {
                self.flush()?;
            }
            let count = data.len().min(self.data.len() - self.used);
            self.data[self.used..self.used + count].copy_from_slice(&data[..count]);
            self.used += count;
            data = &data[count..];
        }
        Ok(())
    }

    fn finish(mut self) -> Result<(), u32> {
        self.bytes(b"\n")?;
        self.flush()
    }
}

impl Write for Line {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.bytes(value.as_bytes()).map_err(|_| fmt::Error)
    }
}
