#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "more/page.rs"]
mod page;

use alloc::{format, vec, vec::Vec};
use dcpu32_programs::{io::{diagnostic, input, read_byte, write_all}, startup::Startup};
use dcpu32_user::{
    EBADF, EINTR, EINVAL, EIO, ENOMEM, O_RDWR, close, fstat, isatty, open, read,
    regex::{MatchOptions, Regex, Syntax}, stat::{S_IFMT, S_IFREG},
    tcgetattr, tcgetwinsize, tcsetattr, termios::{ECHO, ICANON, TCSANOW, Termios, VMIN, VTIME},
};
use lines::{BufferedOutput, LineReader};
use page::Screen;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"more";

#[derive(Default)]
struct Options<'a> {
    clear: bool,
    exit: bool,
    insensitive: bool,
    squeeze: bool,
    literal: bool,
    height: Option<usize>,
    commands: Vec<&'a [u8]>,
}

fn options<'a>(args: &mut core::iter::Peekable<impl Iterator<Item = &'a [u8]>>, opts: &mut Options<'a>) -> Result<(), u32> {
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if arg == b"--" {
            break;
        }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'c' => opts.clear = true,
                b'e' => opts.exit = true,
                b'i' => opts.insensitive = true,
                b's' => opts.squeeze = true,
                b'u' => opts.literal = true,
                b'n' | b'p' => {
                    let value = if rest.is_empty() { args.next().ok_or(EINVAL)? } else { rest };
                    if flag == b'n' {
                        opts.height = Some(positive(value).ok_or(EINVAL)?);
                    } else {
                        opts.commands.push(value);
                    }
                    break;
                }
                _ => return Err(EINVAL),
            }
        }
    }
    Ok(())
}

fn positive(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let value = bytes.iter().try_fold(0usize, |n, &b| n.checked_mul(10)?.checked_add(usize::from(b - b'0')))?;
    (value > 0).then_some(value)
}

fn run(start: &Startup<'_>) -> i32 {
    let env = |name| start.environment().find_map(|s| s.strip_prefix(name));
    let mut args = start.operands().peekable();
    let mut opts = Options::default();
    let mut defaults = env(b"MORE=".as_slice()).unwrap_or_default().split(u8::is_ascii_whitespace)
        .filter(|value| !value.is_empty()).peekable();
    if options(&mut defaults, &mut opts).is_err() || defaults.next().is_some() || options(&mut args, &mut opts).is_err() {
        diagnostic(NAME, b"", b"usage: more [-ceisu] [-n number] [-p command] [file...]");
        return 2;
    }
    let mut files: Vec<_> = args.collect();
    if files.is_empty() {
        files.push(b"-");
    }
    if isatty(1) != Ok(true) {
        let mut status = 0;
        for file in files {
            if input(file, |fd| copy(fd, opts.squeeze)).is_err() {
                diagnostic(NAME, file, b"cannot copy input");
                status = 1;
            }
        }
        return status;
    }

    let size = tcgetwinsize(1).ok();
    let rows = opts.height.or_else(|| env(b"LINES=").and_then(positive))
        .or_else(|| size.map(|size| usize::from(size.ws_row)).filter(|&n| n != 0)).unwrap_or(24);
    let columns = env(b"COLUMNS=").and_then(positive)
        .or_else(|| size.map(|size| usize::from(size.ws_col)).filter(|&n| n != 0)).unwrap_or(80);
    let styling = env(b"TERM=") != Some(b"dumb".as_slice());
    match interactive(&files, &opts, rows.saturating_sub(1).max(1), columns, styling) {
        Ok(status) => status,
        Err(_) => {
            diagnostic(NAME, b"", b"cannot use terminal");
            1
        }
    }
}

fn copy(fd: i32, squeeze: bool) -> Result<(), u32> {
    if !squeeze {
        let mut buffer = [0; 4096];
        loop {
            let count = read(fd, &mut buffer)?;
            if count == 0 {
                return Ok(());
            }
            write_all(1, &buffer[..count])?;
        }
    }
    let mut reader = LineReader::new();
    let mut output = BufferedOutput::new(1);
    let mut empty = false;
    while let Some((line, newline)) = reader.next_record(fd)? {
        if !line.is_empty() || !empty {
            output.append(line)?;
            if newline {
                output.append(b"\n")?;
            }
        }
        empty = line.is_empty();
    }
    output.flush()
}

struct Commands {
    fd: i32,
    owned: bool,
    original: Termios,
}

impl Commands {
    fn open() -> Result<Self, u32> {
        if let Ok(flags) = dcpu32_user::fcntl(2, dcpu32_user::F_GETFL, 0) {
            if flags as u32 & dcpu32_user::O_ACCMODE != dcpu32_user::O_WRONLY {
                if let Ok(commands) = Self::configure(2, false) {
                    return Ok(commands);
                }
            }
        }
        let fd = open(b"/dev/tty", O_RDWR)?;
        match Self::configure(fd, true) {
            Ok(commands) => Ok(commands),
            Err(error) => {
                let _ = close(fd);
                Err(error)
            }
        }
    }

    fn configure(fd: i32, owned: bool) -> Result<Self, u32> {
        let original = tcgetattr(fd)?;
        let mut mode = original;
        mode.c_lflag &= !(ICANON | ECHO);
        mode.c_cc[VMIN] = 1;
        mode.c_cc[VTIME] = 0;
        tcsetattr(fd, TCSANOW, &mode)?;
        Ok(Self { fd, owned, original })
    }

    fn byte(&self) -> Result<Option<u8>, u32> {
        loop {
            match read_byte(self.fd) {
                Err(EINTR) => continue,
                result => return result,
            }
        }
    }

    fn command(&self) -> Result<Vec<u8>, u32> {
        let mut command = Vec::new();
        while let Some(byte) = self.byte()? {
            command.push(byte);
            if byte.is_ascii_digit() {
                if command.len() > 20 {
                    return Err(EINVAL);
                }
                continue;
            }
            match byte {
                b':' | b'm' | b'\'' | b'Z' => command.push(self.byte()?.ok_or(EIO)?),
                b'/' | b'?' => {
                    while let Some(byte) = self.byte()? {
                        if matches!(byte, b'\r' | b'\n') {
                            break;
                        }
                        if command.len() == 4096 {
                            return Err(EINVAL);
                        }
                        command.push(byte);
                    }
                }
                _ => (),
            }
            break;
        }
        Ok(command)
    }
}

impl Drop for Commands {
    fn drop(&mut self) {
        let _ = tcsetattr(self.fd, TCSANOW, &self.original);
        if self.owned {
            let _ = close(self.fd);
        }
    }
}

struct Row {
    text: Vec<u8>,
    source: Option<usize>,
}

struct File<'a> {
    fd: i32,
    reader: LineReader,
    lines: Vec<Vec<u8>>,
    rows: Vec<Row>,
    opts: &'a Options<'a>,
    columns: usize,
    styling: bool,
    eof: bool,
    seekable: bool,
    empty: bool,
}

impl File<'_> {
    fn fill(&mut self, target: usize) -> Result<(), u32> {
        while self.rows.len() < target && !self.eof {
            let Some(line) = self.reader.next(self.fd)? else {
                self.eof = true;
                break;
            };
            let empty = line.is_empty();
            if !self.opts.squeeze || !empty || !self.empty {
                let folded = page::fold(line, self.columns, self.opts.literal, self.styling);
                self.rows.try_reserve(folded.len()).map_err(|_| ENOMEM)?;
                self.lines.try_reserve(1).map_err(|_| ENOMEM)?;
                let source = self.lines.len();
                self.lines.push(line.to_vec());
                self.rows.extend(folded.into_iter().enumerate().map(|(index, text)| Row {
                    text, source: (index == 0).then_some(source),
                }));
            }
            self.empty = empty;
        }
        Ok(())
    }

    fn show(&mut self, screen: &mut Screen) -> Result<(), u32> {
        let end = screen.top.saturating_add(screen.height);
        self.fill(end.saturating_add(usize::from(self.seekable)))?;
        screen.end = end.min(self.rows.len());
        let mut output = BufferedOutput::new(1);
        for row in &self.rows[screen.top.min(screen.end)..screen.end] {
            output.append(&row.text)?;
            output.append(b"\n")?;
        }
        output.flush()
    }

    fn search(&mut self, search: &Search, start: usize, count: usize, reverse: bool) -> Result<Option<usize>, u32> {
        let mut matcher = search.pattern.matcher()?;
        let mut remaining = count;
        let mut candidate = start;
        loop {
            candidate = if search.backward != reverse {
                let Some(row) = candidate.checked_sub(1) else { return Ok(None) };
                row
            } else {
                candidate.saturating_add(1)
            };
            self.fill(candidate.saturating_add(1))?;
            let Some(row) = self.rows.get(candidate) else { return Ok(None) };
            if let Some(source) = row.source {
                let options = MatchOptions { ignore_case: self.opts.insensitive, ..MatchOptions::default() };
                if matcher.is_match(&self.lines[source], options)? != search.inverted {
                    remaining -= 1;
                    if remaining == 0 {
                        return Ok(Some(candidate));
                    }
                }
            }
        }
    }
}

struct Search {
    pattern: Regex,
    inverted: bool,
    backward: bool,
}

enum Action {
    Move(usize),
    File(usize),
    Quit,
    Again,
}

fn select(
    command: &[u8], file: &mut File<'_>, screen: &mut Screen,
    search: &mut Option<Search>, index: usize, files: &[&[u8]],
) -> Result<Action, u32> {
    let digits = command.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let count = if digits == 0 { None } else { Some(positive(&command[..digits]).ok_or(EINVAL)?) };
    let default = count.unwrap_or(1);
    let command = &command[digits..];
    match command {
        [] | [b'q'] | b":q" | b"ZZ" => Ok(Action::Quit),
        b":n" => {
            let next = index.saturating_add(default);
            if next < files.len() { Ok(Action::File(next)) } else { Err(EINVAL) }
        }
        b":p" => Ok(Action::File(index.checked_sub(default).ok_or(EINVAL)?)),
        [b'=', ..] | [7, ..] => {
            write_all(2, format!("{} ({}/{})\n", alloc::string::String::from_utf8_lossy(files[index]), index + 1, files.len()).as_bytes())?;
            Ok(Action::Again)
        }
        [b'h'] => {
            write_all(2, b"f/Space next page   b previous page   j/k line   d/u half page\ng/G first/last   /? search   n/N repeat   m mark   ' jump\n:n/:p next/previous file   r redraw   q quit\n")?;
            Ok(Action::Again)
        }
        [b'm', key] => {
            screen.mark(*key);
            Ok(Action::Again)
        }
        [b'\'', key] => screen.marked(*key).map(Action::Move).ok_or(EINVAL),
        [b'G'] if count.is_none() => {
            file.fill(usize::MAX)?;
            Ok(Action::Move(file.rows.len().saturating_sub(screen.height)))
        }
        [direction @ (b'/' | b'?'), tail @ ..] => {
            if !tail.is_empty() {
                let inverted = tail.starts_with(b"!");
                let pattern = Regex::compile(if inverted { &tail[1..] } else { tail }, Syntax::Basic).map_err(|_| EINVAL)?;
                *search = Some(Search { pattern, inverted, backward: *direction == b'?' });
            } else if let Some(search) = search {
                search.backward = *direction == b'?';
            }
            let search = search.as_ref().ok_or(EINVAL)?;
            file.search(search, screen.top, default, false)?.map(Action::Move).ok_or(EINVAL)
        }
        [direction @ (b'n' | b'N')] => {
            let search = search.as_ref().ok_or(EINVAL)?;
            file.search(search, screen.top, default, *direction == b'N')?.map(Action::Move).ok_or(EINVAL)
        }
        [key] => {
            let eof = file.eof && screen.end == file.rows.len();
            if eof && matches!(key, b'f' | 6 | b' ' | b'j' | b'\r' | b'\n' | b'd' | 4 | b's') {
                return Ok(if index + 1 < files.len() { Action::File(index + 1) } else { Action::Quit });
            }
            screen.target(*key, count).map(Action::Move).ok_or(EINVAL)
        }
        _ => Err(EINVAL),
    }
}

fn interactive(files: &[&[u8]], opts: &Options<'_>, height: usize, columns: usize, styling: bool) -> Result<i32, u32> {
    let mut commands = None;
    let mut index = 0;
    let mut status = 0;
    let mut search = None;
    while let Some(&path) = files.get(index) {
        let result = input(path, |fd| {
            let seekable = fstat(fd).is_ok_and(|stat| stat.st_mode & S_IFMT == S_IFREG);
            let mut file = File { fd, reader: LineReader::new(), lines: vec![], rows: vec![], opts, columns, styling, eof: false, seekable, empty: false };
            let mut screen = Screen::new(height);
            for command in &opts.commands {
                match select(command, &mut file, &mut screen, &mut search, index, files) {
                    Ok(Action::Move(row)) => screen.move_to(row),
                    Ok(Action::Again) => (),
                    Ok(action) => return Ok(action),
                    Err(EINVAL) => {
                        diagnostic(NAME, path, b"cannot execute initial command");
                        break;
                    }
                    Err(error) => return Err(error),
                }
            }
            let mut redraw = true;
            loop {
                if redraw {
                    if opts.clear && styling {
                        write_all(1, b"\x1b[H\x1b[2J")?;
                    }
                    file.show(&mut screen)?;
                }
                let eof = file.eof && screen.end == file.rows.len();
                let next = files.get(index + 1);
                if eof && opts.exit && next.is_none() {
                    return Ok(Action::Quit);
                }
                write_all(2, path)?;
                if eof {
                    write_all(2, b" (END)")?;
                    if let Some(next) = next {
                        write_all(2, b" (next: ")?;
                        write_all(2, next)?;
                        write_all(2, b")")?;
                    }
                }
                write_all(2, b": ")?;
                if commands.is_none() {
                    commands = Some(Commands::open().map_err(|_| EBADF)?);
                }
                let command = commands.as_ref().unwrap().command()?;
                if styling {
                    write_all(2, b"\r\x1b[K")?;
                } else {
                    write_all(2, b"\n")?;
                }
                redraw = false;
                match select(&command, &mut file, &mut screen, &mut search, index, files) {
                    Ok(Action::Move(row)) => {
                        let needed = row.saturating_add(1);
                        file.fill(needed)?;
                        if row >= file.rows.len() {
                            if !eof && file.eof && screen.end == file.rows.len() {
                                if opts.exit && next.is_none() {
                                    return Ok(Action::Quit);
                                }
                            } else {
                                write_all(2, b"\x07")?;
                            }
                        } else {
                            let row = if file.eof { row.min(file.rows.len().saturating_sub(height)) } else { row };
                            screen.move_to(row);
                            redraw = true;
                        }
                    }
                    Ok(Action::Again) => (),
                    Ok(action) => return Ok(action),
                    Err(EINVAL) => write_all(2, b"\x07")?,
                    Err(error) => return Err(error),
                }
            }
        });
        match result {
            Ok(Action::File(next)) => index = next,
            Ok(Action::Quit) => break,
            Ok(_) => unreachable!(),
            Err(EBADF) => return Err(EBADF),
            Err(_) => {
                diagnostic(NAME, path, b"cannot read or display input");
                status = 1;
                index += 1;
            }
        }
    }
    Ok(status)
}
