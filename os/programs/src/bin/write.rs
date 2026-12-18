#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/display.rs"]
mod display;

#[cfg(target_arch = "dcpu32")]
use dcpu32_programs::terminal_messages::device_path;
use alloc::vec::Vec;
use core::fmt::{self, Write};
#[cfg(target_arch = "dcpu32")]
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};
use dcpu32_programs::{
    calendar::{LocalTime, resolve_timezone},
    calendar_format,
    io::{diagnostic, write_all},
    startup::Startup,
    terminal_messages::{escape_text, terminal_name},
};
use dcpu32_user::{
    close, ctermid, read, ttyname, EINTR, EIO, ENOENT, ENOTTY,
    TTY_NAME_MAX,
    config::LOGIN_NAME_MAX, login::getlogin,
    ffi::{iswprint, iswspace},
    time::{clock_gettime, CLOCK_REALTIME},
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{
    isatty, open, O_NOCTTY, O_NOFOLLOW, O_WRONLY, exit, signal::{sigaction, SigAction, SIGINT},
    utmpx::{self, USER_PROCESS},
};

dcpu32_programs::entry!(run; allocator);

#[cfg(target_arch = "dcpu32")]
static RECIPIENT: AtomicI32 = AtomicI32::new(-1);

struct Terminal(i32);

impl Terminal {
    // The tablet exports the console on inherited descriptors only.
    #[cfg(target_arch = "aarch64")]
    fn open(path: &[u8]) -> Result<Self, u32> {
        for fd in [1, 2] {
            let mut buffer = [0; TTY_NAME_MAX];
            if ttyname(fd, &mut buffer).is_ok_and(|name| name.to_bytes() == path) {
                return dcpu32_user::dup(fd).map(Self);
            }
        }
        Err(ENOTTY)
    }

    #[cfg(target_arch = "dcpu32")]
    fn open(path: &[u8]) -> Result<Self, u32> {
        let terminal = Self(open(path, O_WRONLY | O_NOCTTY | O_NOFOLLOW)?);
        if !isatty(terminal.0)? {
            return Err(ENOTTY);
        }
        Ok(terminal)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

#[cfg(target_arch = "dcpu32")]
extern "C" fn interrupted(_: i32) {
    let fd = RECIPIENT.load(Relaxed);
    if fd >= 0 {
        let _ = write_all(fd, b"EOT\n");
    }
    exit(0);
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    args.next_if_eq(&b"--".as_slice());
    let Some(user) = args.next().filter(|user| !user.is_empty()) else {
        return error(b"", b"usage: write user [terminal]");
    };
    let requested = args.next().map(terminal_name);
    if args.next().is_some() {
        return error(b"", b"usage: write user [terminal]");
    }

    let mut name = [0; LOGIN_NAME_MAX];
    let Ok(sender) = getlogin(&mut name) else {
        return error(b"", b"cannot determine login name");
    };
    let mut source = [0; TTY_NAME_MAX];
    let Ok((alert, source)) = sender_terminal(&mut source) else {
        return error(b"", b"cannot open sender terminal");
    };

    let mut destination = [0; 32];
    let Ok((target, length, matches)) = recipient(user, requested, &mut destination) else {
        return error(user, b"no writable terminal for this login");
    };
    if matches > 1 && requested.is_none() {
        let notice = write_all(1, b"Using ").and_then(|()| write_all(1, &destination[..length]))
            .and_then(|()| write_all(1, b"\n"));
        if notice.is_err() {
            return error(user, b"cannot report selected terminal");
        }
    }

    #[cfg(target_arch = "dcpu32")]
    RECIPIENT.store(target.0, Relaxed);
    #[cfg(target_arch = "dcpu32")]
    if sigaction(SIGINT, Some(SigAction::handler(interrupted, 0, 0))).is_err() {
        return error(b"", b"cannot handle interrupt");
    }
    let zone = start.environment().find_map(|value| value.strip_prefix(b"TZ=")).unwrap_or_default();
    if announce(target.0, sender, source, zone)
        .and_then(|()| write_all(alert.0, b"\x07\x07"))
        .and_then(|()| transfer(target.0)).is_err()
    {
        return error(user, b"cannot deliver message");
    }
    #[cfg(target_arch = "dcpu32")]
    RECIPIENT.store(-1, Relaxed);
    0
}

fn sender_terminal(buffer: &mut [u8; TTY_NAME_MAX]) -> Result<(Terminal, &[u8]), u32> {
    let mut probe = [0; TTY_NAME_MAX];
    for fd in 0..=2 {
        if let Ok(name) = ttyname(fd, &mut probe) {
            let path = name.to_bytes();
            if let Ok(terminal) = Terminal::open(path) {
                let length = path.len();
                buffer[..length].copy_from_slice(path);
                return Ok((terminal, terminal_name(&buffer[..length])));
            }
        }
    }
    let terminal = Terminal::open(ctermid()?.to_bytes())?;
    let name = ttyname(terminal.0, buffer)?.to_bytes();
    Ok((terminal, terminal_name(name)))
}

// The tablet has one boot session. Resolve it through the same protected
// console-login record as logname and open the device with normal checks.
#[cfg(target_arch = "aarch64")]
fn recipient(
    name: &[u8],
    requested: Option<&[u8]>,
    selected: &mut [u8; 32],
) -> Result<(Terminal, usize, usize), u32> {
    let mut login = [0; LOGIN_NAME_MAX];
    let line = terminal_name(ctermid()?.to_bytes());
    if getlogin(&mut login)? != name || requested.is_some_and(|wanted| wanted != line) {
        return Err(ENOENT);
    }
    let terminal = Terminal::open(ctermid()?.to_bytes())?;
    let info = dcpu32_user::fstat(terminal.0)?;
    let mode = if info.st_uid == dcpu32_user::geteuid()? {
        0o200
    } else {
        let mut groups = [0; dcpu32_user::NGROUPS_MAX];
        let count = dcpu32_user::getgroups(&mut groups)?;
        if info.st_gid == dcpu32_user::getegid()? || groups[..count].contains(&info.st_gid) {
            0o020
        } else {
            0o002
        }
    };
    if info.st_mode & mode == 0 { return Err(dcpu32_user::EACCES); }
    selected.get_mut(..line.len()).ok_or(ENOTTY)?.copy_from_slice(line);
    Ok((terminal, line.len(), 1))
}

#[cfg(target_arch = "dcpu32")]
fn recipient(
    name: &[u8],
    requested: Option<&[u8]>,
    selected: &mut [u8; 32],
) -> Result<(Terminal, usize, usize), u32> {
    let mut found = None;
    let mut matches = 0;
    utmpx::visit(None, |record| {
        if record.ut_type != USER_PROCESS || text(&record.ut_user) != name {
            return Ok(());
        }
        let line = terminal_name(text(&record.ut_line));
        if requested.is_some_and(|requested| requested != line) {
            return Ok(());
        }
        if !matches!(line, b"tty" | b"console")
            && !line.strip_prefix(b"pts/").is_some_and(|id| {
                !id.is_empty() && id.iter().all(u8::is_ascii_digit)
            })
        {
            return Ok(());
        }
        matches += 1;
        if found.is_none() {
            let mut path = [0; TTY_NAME_MAX];
            if let Some(path) = device_path(line, &mut path) {
                if let Ok(terminal) = Terminal::open(path) {
                    selected[..line.len()].copy_from_slice(line);
                    found = Some((terminal, line.len()));
                }
            }
        }
        Ok(())
    })?;
    let (terminal, length) = found.ok_or(ENOENT)?;
    Ok((terminal, length, matches))
}

#[cfg(target_arch = "dcpu32")]
fn text(field: &[u8]) -> &[u8] {
    field.split(|&byte| byte == 0).next().unwrap_or_default()
}

fn announce(fd: i32, user: &[u8], line: &[u8], zone: &[u8]) -> Result<(), u32> {
    let mut out = Output { fd, data: [0; 1024], used: 0 };
    out.put(b"\nMessage from ")?;
    out.escaped(user)?;
    out.put(b" (")?;
    out.escaped(line)?;
    out.put(b") [")?;
    let now = clock_gettime(CLOCK_REALTIME)?.tv_sec;
    let mut storage = Vec::new();
    let date = resolve_timezone(zone, &mut storage)
        .and_then(|zone| LocalTime::from_zone(now, &zone))
        .or_else(|| LocalTime::new(now, b"")).ok_or(EIO)?;
    calendar_format::format(&mut out, "%b %e %H:%M", &date).map_err(|_| EIO)?;
    out.put(b"]...\n")?;
    out.flush()
}

fn transfer(fd: i32) -> Result<(), u32> {
    let decode = display::decode_from_environment(|value, width| {
        let pass = match value {
            7 | 9..=13 => true,
            0..=31 | 127 => false,
            _ => iswprint(value) != 0 || iswspace(value) != 0,
        };
        (width, pass)
    }, (1, false));
    let mut out = Output { fd, data: [0; 1024], used: 0 };
    const BLOCK: usize = 256;
    // UTF-8 needs at most three carry bytes. The other locale encodings are single-byte.
    let mut input = [0; BLOCK + 3];
    let mut pending = 0;
    loop {
        match read(0, input.get_mut(pending..pending + BLOCK).ok_or(EIO)?) {
            Ok(0) => break,
            Ok(count) => {
                let end = pending + count;
                let used = escape_text(&input[..end], false, &decode, |bytes| out.put(bytes))?;
                input.copy_within(used..end, 0);
                pending = end - used;
                out.flush()?;
            }
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }
    }
    escape_text(&input[..pending], true, &decode, |bytes| out.put(bytes))?;
    out.flush()?;
    write_all(fd, b"EOT\n")
}

struct Output {
    fd: i32,
    data: [u8; 1024],
    used: usize,
}

impl Output {
    fn flush(&mut self) -> Result<(), u32> {
        write_all(self.fd, &self.data[..self.used])?;
        self.used = 0;
        Ok(())
    }

    fn put(&mut self, data: &[u8]) -> Result<(), u32> {
        if self.used + data.len() > self.data.len() {
            self.flush()?;
        }
        self.data[self.used..self.used + data.len()].copy_from_slice(data);
        self.used += data.len();
        Ok(())
    }

    fn escaped(&mut self, input: &[u8]) -> Result<(), u32> {
        let ascii = |bytes: &[u8]| Some((1, matches!(bytes[0], b' '..=b'~' | 7 | b'\t'..=b'\r')));
        escape_text(input, true, &ascii, |bytes| self.put(bytes)).map(|_| ())
    }
}

impl Write for Output {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        self.put(value.as_bytes()).map_err(|_| fmt::Error)
    }
}

fn error(user: &[u8], message: &[u8]) -> i32 {
    diagnostic(b"write", user, message);
    1
}
