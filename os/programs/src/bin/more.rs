#![no_std]
#![no_main]

extern crate alloc;

#[cfg(target_arch = "dcpu32")]
#[path = "common/display.rs"]
#[allow(dead_code)]
mod display;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[cfg(target_arch = "dcpu32")]
#[path = "more/page.rs"]
mod page;
#[cfg(target_arch = "dcpu32")]
#[path = "more/editor.rs"]
mod editor;
#[cfg(target_arch = "dcpu32")]
#[path = "more/resize.rs"]
mod resize;
#[cfg(target_arch = "dcpu32")]
#[path = "more/tags.rs"]
mod tags;

use alloc::vec::Vec;
#[cfg(target_arch = "dcpu32")]
use alloc::{ffi::CString, format, vec};
#[cfg(target_arch = "dcpu32")]
use core::ops::Range;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{EINVAL, read};
#[cfg(target_arch = "dcpu32")]
use dcpu32_programs::io::{read_byte, select_pattern_locale};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{
    EBADF, EINTR, EIO, ENOMEM, O_CLOEXEC, O_NONBLOCK, O_RDONLY, O_RDWR, SEEK_CUR, SEEK_SET,
    close, fstat, isatty, lseek, open,
    ffi::{collation_profile, locale_regex_case, locale_regex_class},
    regex::{MatchOptions, Regex, Syntax}, stat::{S_IFMT, S_IFREG},
    tcgetattr, tcsetattr, termios::{ECHO, ICANON, TCSANOW, Termios, VMIN, VTIME},
};
use lines::{BufferedOutput, LineReader};
#[cfg(target_arch = "dcpu32")]
use page::Screen;
#[cfg(target_arch = "dcpu32")]
use resize::{Dimensions, Signals};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"more";
#[cfg(target_arch = "dcpu32")]
const HELP_NAME: &[u8] = b"help";
#[cfg(target_arch = "dcpu32")]
const HELP_TEXT: &[u8] = b"f/Space advance one page   b back one page
j/Enter scroll down   k scroll up   s skip forward
d/u scroll half a page   g/G go to first/last line or numbered line
/ and ? search forward/backward   n/N repeat or reverse search
m mark a line   ' return to a mark   '' return to the previous position
= show position   r/Ctrl-L redraw   R reload   v edit
:e examine another file   :t find tag   :n/:p next or previous file
h show help   q/:q/ZZ quit   advance at the end to exit help";

#[derive(Default)]
struct Options<'a> {
    clear: bool,
    exit: bool,
    insensitive: bool,
    squeeze: bool,
    literal: bool,
    height: Option<usize>,
    tag: Option<&'a [u8]>,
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
                b'n' | b'p' | b't' => {
                    let value = if rest.is_empty() { args.next().ok_or(EINVAL)? } else { rest };
                    match flag {
                        b'n' => opts.height = Some(positive(value).ok_or(EINVAL)?),
                        b't' => opts.tag = Some(value),
                        _ => opts.commands.push(value),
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
        diagnostic(NAME, b"", b"usage: more [-ceisu] [-n number] [-p command] [-t tag] [file...]");
        return 2;
    }
    let mut files: Vec<_> = args.collect();
    // Only the DCPU terminal can receive interactive pager commands.
    #[cfg(target_arch = "dcpu32")]
    if isatty(1) == Ok(true) {
        return page_files(start, files, opts);
    }
    if files.is_empty() {
        files.push(b"-");
    }
    let mut status = 0;
    for file in files {
        if input(file, |fd| copy(fd, opts.squeeze)).is_err() {
            diagnostic(NAME, file, b"cannot copy input");
            status = 1;
        }
    }
    status
}

#[cfg(target_arch = "dcpu32")]
fn page_files(start: &Startup<'_>, files: Vec<&[u8]>, opts: Options<'_>) -> i32 {
    let env = |name: &[u8]| start.environment().find_map(|s| s.strip_prefix(name));
    select_pattern_locale(start);
    let startup_tag = match opts.tag.map(tags::find).transpose() {
        Ok(tag) => tag,
        Err(_) => {
            diagnostic(NAME, opts.tag.unwrap_or_default(), b"cannot find tag");
            return 1;
        }
    };
    let mut files = files;
    if let Some(tag) = &startup_tag {
        files.insert(0, &tag.path);
    } else if files.is_empty() {
        files.push(b"-");
    }

    let dimensions = Dimensions::new(opts.height.or_else(|| env(b"LINES=").and_then(positive)),
                                     env(b"COLUMNS=").and_then(positive));
    let styling = env(b"TERM=") != Some(b"dumb".as_slice());
    let environment: Vec<_> = start.environment().collect();
    match interactive(&files, &opts, dimensions, styling, &environment, startup_tag.as_ref()) {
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

#[cfg(target_arch = "dcpu32")]
struct Commands {
    fd: i32,
    owned: bool,
    original: Termios,
}

#[cfg(target_arch = "dcpu32")]
impl Commands {
    fn open() -> Result<Self, u32> {
        if let Ok(flags) = dcpu32_user::fcntl(2, dcpu32_user::F_GETFL, 0) {
            if flags as u32 & dcpu32_user::O_ACCMODE != dcpu32_user::O_WRONLY {
                if let Ok(commands) = Self::configure(2, false) {
                    return Ok(commands);
                }
            }
        }
        let fd = open(b"/dev/tty", O_RDWR | O_CLOEXEC)?;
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
        let mut commands = Self { fd, owned: false, original };
        commands.enable()?;
        commands.owned = owned;
        Ok(commands)
    }

    fn enable(&self) -> Result<(), u32> {
        let mut mode = self.original;
        mode.c_lflag &= !(ICANON | ECHO);
        mode.c_cc[VMIN] = 1;
        mode.c_cc[VTIME] = 0;
        tcsetattr(self.fd, TCSANOW, &mode)
    }

    fn restore(&self) -> Result<(), u32> {
        tcsetattr(self.fd, TCSANOW, &self.original)
    }

    fn byte(&self, signals: &Signals, update: &mut impl FnMut(bool) -> Result<(), u32>) -> Result<Option<u8>, u32> {
        loop {
            signals.watch(self.fd, update)?;
            match read_byte(self.fd) {
                Err(EINTR) => continue,
                result => return result,
            }
        }
    }

    fn command(&self, signals: &Signals, mut update: impl FnMut(bool) -> Result<(), u32>) -> Result<Vec<u8>, u32> {
        let mut next = || self.byte(signals, &mut update);
        let mut command = Vec::new();
        while let Some(byte) = next()? {
            command.push(byte);
            if byte.is_ascii_digit() {
                if command.len() > 20 {
                    return Err(EINVAL);
                }
                continue;
            }
            match byte {
                b':' | b'm' | b'\'' | b'Z' => {
                    let suffix = next()?.ok_or(EIO)?;
                    command.push(suffix);
                    if byte == b':' && matches!(suffix, b'e' | b't') {
                        Self::line(&mut command, &mut next)?;
                    }
                }
                b'/' | b'?' => Self::line(&mut command, &mut next)?,
                _ => (),
            }
            break;
        }
        Ok(command)
    }

    fn line(command: &mut Vec<u8>, next: &mut impl FnMut() -> Result<Option<u8>, u32>) -> Result<(), u32> {
        while let Some(byte) = next()? {
            if matches!(byte, b'\r' | b'\n') {
                break;
            }
            if command.len() == 4096 {
                return Err(EINVAL);
            }
            command.push(byte);
        }
        Ok(())
    }
}

#[cfg(target_arch = "dcpu32")]
impl Drop for Commands {
    fn drop(&mut self) {
        let _ = self.restore();
        if self.owned {
            let _ = close(self.fd);
        }
    }
}

#[cfg(target_arch = "dcpu32")]
struct Row {
    text: Vec<u8>,
    source: Option<usize>,
    line: usize,
    offset: u64,
}

#[cfg(target_arch = "dcpu32")]
struct Line {
    text: Vec<u8>,
    number: usize,
    offset: u64,
}

#[cfg(target_arch = "dcpu32")]
fn append_rows(
    rows: &mut Vec<Row>, line: &Line, source: usize, columns: usize, literal: bool, styling: bool,
) -> Result<(), u32> {
    let folded = page::fold(&line.text, columns, literal, styling);
    rows.try_reserve(folded.len()).map_err(|_| ENOMEM)?;
    rows.extend(folded.into_iter().enumerate().map(|(index, row)| Row {
        text: row.text, source: (index == 0).then_some(source), line: line.number,
        offset: line.offset + row.offset as u64,
    }));
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
fn row_at_offset(rows: &[Row], line: usize, offset: u64) -> usize {
    let start = rows.partition_point(|row| row.line < line);
    let end = rows.partition_point(|row| row.line <= line);
    let first = rows[start..end].partition_point(|row| row.offset < offset) + start;
    if first < end && rows[first].offset == offset {
        first
    } else {
        first.saturating_sub(1).max(start)
    }
}

#[cfg(target_arch = "dcpu32")]
struct File<'a> {
    fd: i32,
    owned: bool,
    reader: LineReader,
    lines: Vec<Line>,
    rows: Vec<Row>,
    opts: &'a Options<'a>,
    columns: usize,
    styling: bool,
    eof: bool,
    origin: Option<i64>,
    empty: bool,
    line_count: usize,
    next_offset: u64,
}

#[cfg(target_arch = "dcpu32")]
impl<'a> File<'a> {
    fn new(fd: i32, owned: bool, opts: &'a Options<'a>, columns: usize, styling: bool) -> Self {
        let mut file = Self::empty(fd, owned, opts, columns, styling);
        file.origin = if fstat(fd).is_ok_and(|stat| stat.st_mode & S_IFMT == S_IFREG) {
            lseek(fd, 0, SEEK_CUR).ok()
        } else {
            None
        };
        file.next_offset = file.origin.unwrap_or_default() as u64;
        file
    }

    fn empty(fd: i32, owned: bool, opts: &'a Options<'a>, columns: usize, styling: bool) -> Self {
        Self { fd, owned, reader: LineReader::new(), lines: vec![], rows: vec![],
            opts, columns, styling, eof: false, origin: None, empty: false, line_count: 0, next_offset: 0 }
    }

    fn help(&self) -> Result<Self, u32> {
        let mut help = Self::empty(-1, false, self.opts, self.columns, self.styling);
        for (index, text) in HELP_TEXT.split(|&byte| byte == b'\n').enumerate() {
            let line = Line { text: text.to_vec(), number: index + 1, offset: help.next_offset };
            append_rows(&mut help.rows, &line, index, help.columns, false, help.styling)?;
            help.next_offset += text.len() as u64 + 1;
            help.lines.push(line);
        }
        help.eof = true;
        Ok(help)
    }

    fn reload(&mut self, screen: &mut Screen) -> Result<(), u32> {
        let Some(origin) = self.origin else { return Ok(()) };
        let offset = lseek(self.fd, 0, SEEK_CUR)?;
        lseek(self.fd, origin, SEEK_SET)?;
        let mut fresh = Self::new(self.fd, false, self.opts, self.columns, self.styling);
        if let Err(error) = fresh.fill(screen.top.saturating_add(screen.height).saturating_add(1)) {
            lseek(self.fd, offset, SEEK_SET)?;
            return Err(error);
        }
        fresh.owned = core::mem::take(&mut self.owned);
        if fresh.eof {
            screen.top = screen.top.min(fresh.rows.len().saturating_sub(screen.height));
        }
        *self = fresh;
        Ok(())
    }

    fn fill(&mut self, target: usize) -> Result<(), u32> {
        while self.rows.len() < target && !self.eof {
            let Some((line, newline)) = self.reader.next_record(self.fd)? else {
                self.eof = true;
                break;
            };
            let empty = line.is_empty();
            self.line_count += 1;
            if !self.opts.squeeze || !empty || !self.empty {
                self.lines.try_reserve(1).map_err(|_| ENOMEM)?;
                let line = Line { text: line.to_vec(), number: self.line_count, offset: self.next_offset };
                append_rows(&mut self.rows, &line, self.lines.len(), self.columns, self.opts.literal, self.styling)?;
                self.lines.push(line);
            }
            self.next_offset += line.len() as u64 + u64::from(newline);
            self.empty = empty;
        }
        Ok(())
    }

    fn position(&mut self, screen: &Screen, path: &[u8], stdin: bool, index: usize, total: usize) -> Result<(), u32> {
        write_all(2, path)?;
        write_all(2, format!(" ({}/{total})", index + 1).as_bytes())?;
        if !stdin && self.origin.is_some() {
            let end = screen.top.saturating_add(screen.height);
            self.fill(end.saturating_add(1))?;
            if self.rows.len() >= screen.height {
                let (line, offset) = self.rows.get(end).map_or(
                    (self.line_count.saturating_add(1), self.next_offset),
                    |row| (row.line, row.offset),
                );
                let size = fstat(self.fd)?.st_size.max(0) as u64;
                let percent = if size == 0 { 0 } else {
                    u128::from(offset.min(size)) * 100 / u128::from(size)
                };
                write_all(2, format!(" line {line}, byte {offset}/{size} ({percent}%)").as_bytes())?;
            }
        }
        write_all(2, b"\n")
    }

    fn tag_row(&mut self, address: &tags::Address) -> Result<Option<usize>, u32> {
        if let tags::Address::Line(number) = address {
            while self.line_count < *number && !self.eof {
                self.fill(self.rows.len().saturating_add(1))?;
            }
            if self.line_count < *number {
                return Ok(None);
            }
            let end = self.rows.partition_point(|row| row.line <= *number);
            let Some(representative) = end.checked_sub(1).and_then(|row| self.rows.get(row)) else {
                return Ok(None);
            };
            return Ok(Some(self.rows.partition_point(|row| row.line < representative.line)));
        }

        let mut first = 0;
        loop {
            for line in &self.lines[first..] {
                if let Some(match_at) = address.offset(&line.text, line.number, self.opts.insensitive) {
                    return Ok(Some(row_at_offset(&self.rows, line.number, line.offset + match_at as u64)));
                }
            }
            if self.eof {
                return Ok(None);
            }
            first = self.lines.len();
            self.fill(self.rows.len().saturating_add(1))?;
        }
    }

    fn resize(&mut self, screen: &mut Screen, columns: usize) -> Result<(), u32> {
        if self.columns == columns {
            return Ok(());
        }
        let mut rows = Vec::new();
        for (index, line) in self.lines.iter().enumerate() {
            append_rows(&mut rows, line, index, columns, self.opts.literal, self.styling)?;
        }
        screen.remap(|index| {
            self.rows.get(index).map_or(0, |row| row_at_offset(&rows, row.line, row.offset))
        });
        self.rows = rows;
        self.columns = columns;
        Ok(())
    }

    fn show(&mut self, screen: &mut Screen, read_next: bool) -> Result<(), u32> {
        let end = screen.top.saturating_add(screen.height);
        if read_next || self.origin.is_some() {
            self.fill(end.saturating_add(usize::from(self.origin.is_some())))?;
        }
        screen.end = end.min(self.rows.len());
        self.write_rows(screen.top.min(screen.end)..screen.end)
    }

    fn write_scroll_gap(&self, screen: &Screen, next: usize) -> Result<(), u32> {
        if next > screen.end {
            return self.write_rows(screen.end..next);
        }
        let next_end = next.saturating_add(screen.height);
        let mut end = screen.top;
        while end > next_end {
            let start = end.saturating_sub(screen.height).max(next_end);
            self.write_rows(start..end)?;
            end = start;
        }
        Ok(())
    }

    fn write_rows(&self, rows: Range<usize>) -> Result<(), u32> {
        let mut output = BufferedOutput::new(1);
        for row in &self.rows[rows] {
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
                if matcher.is_match(&self.lines[source].text, options)? != search.inverted {
                    remaining -= 1;
                    if remaining == 0 {
                        return Ok(Some(candidate));
                    }
                }
            }
        }
    }
}

#[cfg(target_arch = "dcpu32")]
impl Drop for File<'_> {
    fn drop(&mut self) {
        if self.owned {
            let _ = close(self.fd);
        }
    }
}

#[derive(Clone)]
#[cfg(target_arch = "dcpu32")]
struct Source {
    name: Vec<u8>,
    stdin: bool,
}

#[cfg(target_arch = "dcpu32")]
impl Source {
    fn operand(path: &[u8]) -> Self {
        Self { name: path.to_vec(), stdin: path == b"-" }
    }

    fn examined(&self, previous: Option<&Self>, argument: &[u8], environment: &[&[u8]]) -> Result<Self, u32> {
        match argument {
            b"" => Ok(self.clone()),
            b"#" => previous.cloned().ok_or(EINVAL),
            words => {
                let words = CString::new(words).map_err(|_| EINVAL)?;
                let mut path = [0; dcpu32_user::wordexp::MAX_BYTES];
                let count = dcpu32_user::ffi::expand_single_word(&words, environment, &mut path).map_err(|_| EINVAL)?;
                Ok(Self { name: path[..count].to_vec(), stdin: false })
            }
        }
    }

    fn open<'a>(&self, opts: &'a Options<'a>, columns: usize, styling: bool, examine: bool) -> Result<File<'a>, u32> {
        let flags = O_RDONLY | O_CLOEXEC | if examine { O_NONBLOCK } else { 0 };
        let fd = if self.stdin { 0 } else { open(&self.name, flags)? };
        let file = File::new(fd, !self.stdin, opts, columns, styling);
        if examine && file.origin.is_none() {
            return Err(EINVAL);
        }
        Ok(file)
    }
}

#[cfg(target_arch = "dcpu32")]
fn examine(
    argument: &[u8], source: &mut Source, previous: &mut Option<Source>,
    file: &mut File<'_>, screen: &mut Screen, environment: &[&[u8]],
) -> Result<(), u32> {
    let target = source.examined(previous.as_ref(), argument, environment)?;
    let mut next_screen = Screen::new(screen.height);
    if source.stdin && target.stdin {
        if file.origin.is_none() {
            return Err(EINVAL);
        }
        file.reload(&mut next_screen)?;
    } else {
        let mut next = target.open(file.opts, file.columns, file.styling, true)?;
        next.fill(screen.height.saturating_add(1))?;
        *file = next;
    }
    *screen = next_screen;
    if target.name != source.name || target.stdin != source.stdin {
        *previous = Some(core::mem::replace(source, target));
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
fn go_to_tag(
    tag: tags::Tag, source: &mut Source, previous: &mut Option<Source>, file: &mut File<'_>,
    screen: &mut Screen,
) -> Result<(bool, bool), u32> {
    let target = Source { name: tag.path, stdin: false };
    if source.name == target.name && !source.stdin {
        let row = file.tag_row(&tag.address)?;
        screen.move_to(row.unwrap_or_default());
        return Ok((false, row.is_some()));
    }
    let mut next = target.open(file.opts, file.columns, file.styling, true)?;
    let row = next.tag_row(&tag.address)?;
    let mut next_screen = Screen::new(screen.height);
    next_screen.move_to(row.unwrap_or_default());
    *file = next;
    *screen = next_screen;
    *previous = Some(core::mem::replace(source, target));
    Ok((true, row.is_some()))
}

#[cfg(target_arch = "dcpu32")]
struct Search {
    pattern: Regex,
    inverted: bool,
    backward: bool,
}

#[cfg(target_arch = "dcpu32")]
enum Action {
    Move(usize),
    Scroll(usize),
    Help,
    File(usize),
    Examine(Vec<u8>),
    Tag(Vec<u8>),
    Reload,
    Edit,
    Position,
    Quit,
    SearchMiss,
    Again,
}

#[cfg(target_arch = "dcpu32")]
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
        [b':', b'e', tail @ ..] => Ok(Action::Examine(tail.trim_ascii().to_vec())),
        [b':', b't', tail @ ..] => Ok(Action::Tag(tail.trim_ascii().to_vec())),
        [b'R'] => Ok(Action::Reload),
        [b'v'] => Ok(Action::Edit),
        [b'=' | 7] => Ok(Action::Position),
        [b'h'] => Ok(Action::Help),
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
                let collation = unsafe { collation_profile(core::ptr::null_mut()) }.pattern_record();
                let pattern = Regex::compile_with_ctype(
                    if inverted { &tail[1..] } else { tail }, Syntax::Basic,
                    locale_regex_class, collation, locale_regex_case(), file.opts.insensitive,
                ).map_err(|_| EINVAL)?;
                *search = Some(Search { pattern, inverted, backward: *direction == b'?' });
            } else if let Some(search) = search {
                search.backward = *direction == b'?';
            }
            let search = search.as_ref().ok_or(EINVAL)?;
            Ok(file.search(search, screen.top, default, false)?.map_or(Action::SearchMiss, Action::Move))
        }
        [direction @ (b'n' | b'N')] => {
            let search = search.as_ref().ok_or(EINVAL)?;
            Ok(file.search(search, screen.top, default, *direction == b'N')?.map_or(Action::SearchMiss, Action::Move))
        }
        [key] => {
            let eof = file.eof && screen.end == file.rows.len();
            if eof && matches!(key, b'f' | 6 | b' ' | b'j' | b'\r' | b'\n' | b'd' | 4 | b's') {
                return Ok(if index + 1 < files.len() { Action::File(index + 1) } else { Action::Quit });
            }
            let row = screen.target(*key, count).ok_or(EINVAL)?;
            Ok(match key {
                b's' => {
                    file.fill(row.saturating_add(screen.height))?;
                    Action::Move(row.min(file.rows.len().saturating_sub(screen.height)))
                }
                b' ' | b'j' | b'\r' | b'\n' | b'k' | b'd' | 4 | b'u' | 21 => Action::Scroll(row),
                _ => Action::Move(row),
            })
        }
        _ => Err(EINVAL),
    }
}

#[cfg(target_arch = "dcpu32")]
fn prompt(file: &File<'_>, screen: &Screen, path: &[u8], next: Option<&&[u8]>) -> Result<(), u32> {
    write_all(2, path)?;
    if file.eof && screen.end == file.rows.len() {
        write_all(2, b" (END)")?;
        if let Some(next) = next {
            write_all(2, b" (next: ")?;
            write_all(2, next)?;
            write_all(2, b")")?;
        }
    }
    write_all(2, b": ")
}

#[cfg(target_arch = "dcpu32")]
fn interactive(
    files: &[&[u8]], opts: &Options<'_>, mut dimensions: Dimensions, styling: bool,
    environment: &[&[u8]], startup_tag: Option<&tags::Tag>,
) -> Result<i32, u32> {
    let signals = Signals::install()?;
    let mut commands = None;
    let mut index = 0;
    let mut backwards = false;
    let mut status = 0;
    let mut search = None;
    let mut previous = None;
    while let Some(&path) = files.get(index) {
        let tag = startup_tag.filter(|_| index == 0);
        let mut source = Source::operand(path);
        if tag.is_some() {
            source.stdin = false;
        }
        let result = (|| {
            let mut document = source.open(opts, dimensions.columns, styling, tag.is_some())?;
            let mut document_screen = Screen::new(dimensions.height);
            let mut initial = opts.commands.iter().copied();
            if let Some(tag) = tag {
                if let Some(row) = document.tag_row(&tag.address)? {
                    document_screen.move_to(row);
                } else {
                    diagnostic(NAME, &source.name, b"tag address not found");
                    initial = [].iter().copied();
                }
            }
            let mut help = None;
            let mut redraw = true;
            loop {
                let in_help = help.is_some();
                let (file, screen, current_search, current_path, current_files, current_index) =
                    if let Some((file, screen, search)) = &mut help {
                        (file, screen, search, HELP_NAME, &[HELP_NAME][..], 0)
                    } else {
                        (&mut document, &mut document_screen, &mut search, source.name.as_slice(), files, index)
                    };
                let startup = if in_help { None } else { initial.next() };
                let command;
                let command = if let Some(startup) = startup {
                    let end = screen.top.saturating_add(screen.height);
                    file.fill(end.saturating_add(usize::from(file.origin.is_some())))?;
                    screen.end = end.min(file.rows.len());
                    startup
                } else {
                    if redraw {
                        if opts.clear && styling {
                            write_all(1, b"\x1b[H\x1b[2J")?;
                        }
                        file.show(screen, true)?;
                    }
                    let eof = file.eof && screen.end == file.rows.len();
                    let next = current_files.get(current_index + 1);
                    if !in_help && eof && opts.exit && next.is_none() {
                        return Ok(Action::Quit);
                    }
                    prompt(file, screen, current_path, next)?;
                    if commands.is_none() {
                        commands = Some(Commands::open().map_err(|_| EBADF)?);
                    }
                    command = commands.as_ref().unwrap().command(&signals, |force| {
                        dimensions.update();
                        if force || screen.height != dimensions.height || file.columns != dimensions.columns {
                            file.resize(screen, dimensions.columns)?;
                            screen.height = dimensions.height;
                            if styling {
                                write_all(1, b"\x1b[H\x1b[2J")?;
                            } else {
                                write_all(2, b"\n")?;
                            }
                            file.show(screen, false)?;
                            prompt(file, screen, current_path, next)?;
                        }
                        Ok(())
                    })?;
                    if styling {
                        write_all(2, b"\r\x1b[K")?;
                    } else {
                        write_all(2, b"\n")?;
                    }
                    redraw = false;
                    &command
                };
                let eof = file.eof && screen.end == file.rows.len();
                let result = select(command, file, screen, current_search, current_index, current_files);
                let file_command = matches!(result, Ok(Action::Examine(_) | Action::Reload));
                let scroll = startup.is_none() && matches!(result, Ok(Action::Scroll(_)));
                let error = match result {
                    Ok(Action::Help) => {
                        if in_help {
                            *screen = Screen::new(dimensions.height);
                        } else {
                            help = Some((file.help()?, Screen::new(dimensions.height), None));
                        }
                        redraw = true;
                        continue;
                    }
                    Ok(Action::Quit) if in_help => {
                        help = None;
                        document.resize(&mut document_screen, dimensions.columns)?;
                        document_screen.height = dimensions.height;
                        redraw = true;
                        continue;
                    }
                    Ok(Action::Move(row) | Action::Scroll(row)) => {
                        let needed = row.saturating_add(1);
                        file.fill(needed)?;
                        if row >= file.rows.len() {
                            if startup.is_none() && !eof && file.eof && screen.end == file.rows.len() {
                                if opts.exit && index + 1 == files.len() {
                                    return Ok(Action::Quit);
                                }
                                continue;
                            } else {
                                EINVAL
                            }
                        } else {
                            let row = if file.eof { row.min(file.rows.len().saturating_sub(screen.height)) } else { row };
                            if scroll {
                                file.write_scroll_gap(screen, row)?;
                            }
                            screen.move_to(row);
                            redraw = true;
                            continue;
                        }
                    }
                    Ok(Action::Examine(_) | Action::Tag(_) | Action::Edit) if in_help => EINVAL,
                    Ok(Action::Examine(argument)) => {
                        match examine(&argument, &mut source, &mut previous, file, screen, environment) {
                            Ok(()) => {
                                if startup.is_none() {
                                    initial = opts.commands.iter().copied();
                                }
                                redraw = true;
                                continue;
                            }
                            Err(error) => error,
                        }
                    }
                    Ok(Action::Tag(name)) => {
                        match tags::find(&name).and_then(|tag| {
                            go_to_tag(tag, &mut source, &mut previous, file, screen)
                        }) {
                            Ok((changed, true)) => {
                                if changed && startup.is_none() {
                                    initial = opts.commands.iter().copied();
                                }
                                redraw = true;
                            }
                            Ok((_, false)) => {
                                diagnostic(NAME, &name, b"tag address not found");
                                initial = [].iter().copied();
                                redraw = true;
                            }
                            Err(_) => {
                                diagnostic(NAME, &name, b"cannot find or open tag");
                                if startup.is_some() {
                                    initial = [].iter().copied();
                                }
                            }
                        }
                        continue;
                    }
                    Ok(Action::Reload) => {
                        match file.reload(screen) {
                            Ok(()) => {
                                redraw = true;
                                continue;
                            }
                            Err(error) => error,
                        }
                    }
                    Ok(Action::Edit) if source.stdin => EINVAL,
                    Ok(Action::Position) => {
                        file.position(screen, current_path, in_help || source.stdin, current_index, current_files.len())?;
                        continue;
                    }
                    Ok(Action::Edit) => {
                        if let Some(commands) = &commands {
                            commands.restore()?;
                        }
                        let line = file.rows.get(screen.top).map_or(1, |row| row.line);
                        let result = editor::run(&source.name, line, environment);
                        if let Some(commands) = &commands {
                            commands.enable()?;
                        }
                        redraw = true;
                        if result.is_err() && startup.is_some() {
                            diagnostic(NAME, &source.name, b"cannot execute initial editor command");
                            initial = [].iter().copied();
                        } else if result.is_err() {
                            diagnostic(NAME, &source.name, b"cannot run editor");
                        }
                        continue;
                    }
                    Ok(Action::SearchMiss) => {
                        diagnostic(NAME, current_path, b"pattern not found");
                        if startup.is_some() {
                            initial = [].iter().copied();
                            redraw = true;
                        }
                        continue;
                    }
                    Ok(Action::Again) => continue,
                    Ok(action) => return Ok(action),
                    Err(EINVAL) => EINVAL,
                    Err(error) => return Err(error),
                };
                if startup.is_some() {
                    diagnostic(NAME, &source.name, b"cannot execute initial command");
                    initial = [].iter().copied();
                } else if file_command || error != EINVAL {
                    diagnostic(NAME, &source.name, b"cannot examine or reload file");
                } else {
                    write_all(2, b"\x07")?;
                }
            }
        })();
        match result {
            Ok(Action::File(next)) => {
                previous = Some(source);
                backwards = next < index;
                index = next;
            }
            Ok(Action::Quit) => break,
            Ok(_) => unreachable!(),
            Err(EBADF) => return Err(EBADF),
            Err(_) => {
                diagnostic(NAME, &source.name, b"cannot read or display input");
                status = 1;
                if backwards {
                    let Some(previous_index) = index.checked_sub(1) else { break };
                    index = previous_index;
                } else {
                    index += 1;
                }
            }
        }
    }
    Ok(status)
}
