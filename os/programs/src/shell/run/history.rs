//! Interactive command history and the fc intrinsic.
use super::{Flow, Shell, Vec, Work};
use crate::io::{diagnostic, number, write_all};
use dcpu32_user::{
    close, fcntl, fstat, open, open_mode, read, unlink, EINTR, EINVAL, EIO, ENOMEM,
    F_DUPFD_CLOEXEC, O_APPEND, O_CLOEXEC, O_CREAT, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_RDWR,
    stat::{S_IFMT, S_IFREG}, temporary::mkostemp,
};

const MAGIC: &[u8; 8] = b"DCPUSH1\n";
const DEFAULT_SIZE: usize = 128;
const MAX_SIZE: usize = 1024;
const MAX_RECORD: usize = 1024 * 1024;

pub(in crate::shell) struct History {
    entries: Vec<Entry>,
    file: Option<Fd>,
    limit: Option<usize>,
    serial: u64,
}

struct Entry {
    serial: u64,
    command: Vec<u8>,
}

struct Fd(i32);

impl Drop for Fd {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

impl History {
    pub(super) const fn new() -> Self {
        Self { entries: Vec::new(), file: None, limit: None, serial: 0 }
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn command(&self, index: usize) -> Option<&[u8]> {
        self.entries.get(index).map(|entry| entry.command.as_slice())
    }

    pub(super) fn command_index(&self, serial: usize) -> Option<usize> {
        self.entries.iter().position(|entry| entry.serial == serial as u64)
    }

    pub(super) fn initialize(&mut self, size: Option<&[u8]>, path: Option<&[u8]>) {
        if self.limit.is_some() {
            return;
        }
        let limit = size.and_then(decimal).map_or(DEFAULT_SIZE, |size| size.min(MAX_SIZE as u64) as usize);
        self.limit = Some(limit);
        if let Some(path) = path.filter(|path| !path.is_empty() && limit != 0) {
            self.file = self.load(path).ok();
        }
    }

    pub(super) fn detach(&mut self) {
        self.file = None;
    }

    fn load(&mut self, path: &[u8]) -> Result<Fd, u32> {
        let fd = Fd(open_mode(path, O_RDWR | O_APPEND | O_CREAT | O_NONBLOCK | O_CLOEXEC, 0o600)?);
        let info = fstat(fd.0)?;
        if info.st_mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        let file = Fd(fcntl(fd.0, F_DUPFD_CLOEXEC, super::REDIRECT_FDS as u32)? as i32);
        if info.st_size == 0 {
            write_all(file.0, MAGIC)?;
            return Ok(file);
        }
        let mut header = [0; 8];
        if !exact(file.0, &mut header)? || &header != MAGIC {
            return Err(EINVAL);
        }
        while exact(file.0, &mut header[..4])? {
            let len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
            if len == 0 || len > MAX_RECORD {
                return Err(EINVAL);
            }
            let mut command = Vec::new();
            command.try_reserve_exact(len).map_err(|_| ENOMEM)?;
            command.resize(len, 0);
            if !exact(file.0, &mut command)? || command.contains(&0) {
                return Err(EINVAL);
            }
            self.push(command)?;
        }
        Ok(file)
    }

    fn push(&mut self, command: Vec<u8>) -> Result<(), u32> {
        let limit = self.limit.unwrap_or(DEFAULT_SIZE);
        if limit == 0 {
            return Ok(());
        }
        let serial = self.serial.checked_add(1).ok_or(EINVAL)?;
        if self.entries.len() == limit {
            self.entries.remove(0);
        }
        self.entries.try_reserve(1).map_err(|_| ENOMEM)?;
        self.entries.push(Entry { serial, command });
        self.serial = serial;
        Ok(())
    }

    pub(super) fn record(&mut self, command: &[u8]) {
        let command = command.strip_suffix(b"\n").unwrap_or(command);
        if command.is_empty() || command.len() > MAX_RECORD || command.contains(&0) {
            return;
        }
        if copy(command).and_then(|command| self.push(command)).is_err() {
            return;
        }
        if let Some(file) = &self.file {
            if write_all(file.0, &(command.len() as u32).to_le_bytes())
                .and_then(|()| write_all(file.0, command)).is_err()
            {
                self.detach();
            }
        }
    }

    fn find(&self, operand: &[u8], range: bool) -> Option<usize> {
        let end = self.entries.len().checked_sub(1)?;
        if let Some(relative) = operand.strip_prefix(b"-").and_then(decimal) {
            let relative = usize::try_from(relative).unwrap_or(usize::MAX);
            return match relative {
                0 => range.then_some(end),
                n if n <= self.entries.len() => Some(self.entries.len() - n),
                _ => range.then_some(0),
            };
        }
        if let Some(serial) = decimal(operand.strip_prefix(b"+").unwrap_or(operand)) {
            let first = self.entries[0].serial;
            return if serial > self.entries[end].serial {
                range.then_some(end)
            } else if serial < first {
                range.then_some(0)
            } else {
                Some((serial - first) as usize)
            };
        }
        self.entries.iter().rposition(|entry| entry.command.starts_with(operand))
    }
}

fn exact(fd: i32, mut output: &mut [u8]) -> Result<bool, u32> {
    let length = output.len();
    while !output.is_empty() {
        match read(fd, output) {
            Ok(0) if output.len() == length => return Ok(false),
            Ok(0) => return Err(EIO),
            Ok(count) => output = &mut output[count..],
            Err(EINTR) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(true)
}

fn copy(bytes: &[u8]) -> Result<Vec<u8>, u32> {
    let mut result = Vec::new();
    result.try_reserve_exact(bytes.len()).map_err(|_| ENOMEM)?;
    result.extend_from_slice(bytes);
    Ok(result)
}

fn decimal(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    bytes.iter().try_fold(0u64, |value, &byte| {
        byte.is_ascii_digit().then(|| value.saturating_mul(10).saturating_add(u64::from(byte - b'0')))
    })
}

#[derive(Default)]
struct Options<'a> {
    editor: Option<&'a [u8]>,
    list: bool,
    unnumbered: bool,
    reverse: bool,
    repeat: bool,
    replace: Option<(&'a [u8], &'a [u8])>,
    first: Option<&'a [u8]>,
    last: Option<&'a [u8]>,
}

impl<'a> Options<'a> {
    fn parse(args: impl Iterator<Item = &'a [u8]>) -> Option<Self> {
        let mut options = Self::default();
        let mut args = args.peekable();
        while let Some(arg) = args.next_if(|arg| {
            arg.starts_with(b"-") && arg.get(1).is_some_and(|byte| !byte.is_ascii_digit())
        }) {
            if arg == b"--" {
                break;
            }
            let mut flags = &arg[1..];
            while let Some((&flag, rest)) = flags.split_first() {
                flags = rest;
                match flag {
                    b'e' => {
                        options.editor = Some(if rest.is_empty() { args.next()? } else { rest });
                        break;
                    }
                    b'l' => options.list = true,
                    b'n' => options.unnumbered = true,
                    b'r' => options.reverse = true,
                    b's' => options.repeat = true,
                    _ => return None,
                }
            }
        }
        if options.repeat {
            if options.list || options.editor.is_some() || options.unnumbered || options.reverse {
                return None;
            }
            if let Some(pair) = args.next_if(|operand| operand.contains(&b'=')) {
                let at = pair.iter().position(|&byte| byte == b'=')?;
                options.replace = Some((&pair[..at], &pair[at + 1..]));
            }
        }
        options.first = args.next();
        options.last = args.next();
        if args.next().is_some() || (options.repeat && options.last.is_some())
            || (options.unnumbered && !options.list) || (options.list && options.editor.is_some())
        {
            return None;
        }
        Some(options)
    }

    fn range(&self, history: &History) -> Option<(usize, usize)> {
        let newest = history.entries.len().checked_sub(1)?;
        let multiple = self.list || self.last.is_some();
        let first = match self.first {
            Some(first) => history.find(first, multiple)?,
            None if self.list => newest.saturating_sub(15),
            None => newest,
        };
        let last = match self.last {
            Some(last) => history.find(last, true)?,
            None if self.list => newest,
            None => first,
        };
        Some(if self.reverse { (last, first) } else { (first, last) })
    }
}

impl Shell<'_> {
    pub(super) fn initialize_history(&mut self) {
        let view = self.variables.view();
        self.history.initialize(view.value(b"HISTSIZE"), view.value(b"HISTFILE"));
    }

    pub(super) fn fc_builtin<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool,
    ) -> Flow {
        let Some(options) = Options::parse(args) else {
            return self.fc_error(b"usage: fc [-r] [-e editor] [first [last]], fc -l [-nr] [first [last]], or fc -s [old=new] [first]", 2);
        };
        if !options.list {
            self.skip_history = true;
        }
        if self.interactive {
            self.initialize_history();
        }
        let Some((first, last)) = options.range(&self.history) else {
            // Listing an empty history without explicit selectors succeeds.
            if options.list && options.first.is_none() && options.last.is_none() && self.history.entries.is_empty() {
                return self.builtin_result(0, false);
            }
            return self.fc_error(b"history entry not found", 1);
        };
        let mut source = Vec::new();
        let start = first.min(last);
        let end = first.max(last);
        for offset in 0..=end - start {
            let index = if first > last { end - offset } else { start + offset };
            let entry = &self.history.entries[index];
            if options.list {
                if list_entry(entry, options.unnumbered).is_err() {
                    return self.fc_error(b"cannot write history", 1);
                }
            } else if append(&mut source, &entry.command).and_then(|()| append(&mut source, b"\n")).is_err() {
                return self.fc_error(b"cannot allocate command", 1);
            }
        }
        if options.list {
            return self.builtin_result(0, false);
        }
        if let Some((old, new)) = options.replace {
            if replace(&mut source, old, new).is_err() {
                return self.fc_error(b"cannot substitute history text", 1);
            }
        }
        if options.repeat {
            self.run_history_source(&source, interactive)
        } else {
            let editor = options.editor.or_else(|| self.variables.view().value(b"FCEDIT"))
                .filter(|editor| !editor.is_empty()).unwrap_or(b"ed");
            let editor = copy(editor);
            self.edit_history_source(&source, editor, interactive, b"fc")
        }
    }

    pub(super) fn edit_vi_command(&mut self, source: &[u8], interactive: bool) -> Flow {
        let view = self.variables.view();
        let editor = [b"VISUAL".as_slice(), b"EDITOR"].into_iter()
            .find_map(|name| view.value(name).filter(|value| !value.is_empty()))
            .unwrap_or(b"vi");
        let editor = copy(editor);
        self.edit_history_source(source, editor, interactive, super::NAME)
    }

    fn edit_history_source(
        &mut self, source: &[u8], editor: Result<Vec<u8>, u32>, interactive: bool, caller: &[u8],
    ) -> Flow {
        let file = match EditFile::create(source) {
            Ok(file) => file,
            Err(_) => return self.editor_error(caller, b"cannot create editor file"),
        };
        let Ok(editor) = editor else { return self.editor_error(caller, b"cannot allocate editor name") };
        let arguments = [file.0.as_slice()];
        let work = Work::Utility { name: &editor, args: &arguments, standard_path: false, temporary: None };
        let flow = self.launch_pipeline(work, &editor, false, interactive, None);
        if flow != Flow::Continue || self.status != 0 {
            return flow;
        }
        let edited = file.read();
        drop(file);
        match edited {
            Ok(source) => self.run_history_source(&source, interactive),
            Err(_) => self.editor_error(caller, b"cannot read editor file"),
        }
    }

    fn run_history_source(&mut self, source: &[u8], interactive: bool) -> Flow {
        self.history.record(source);
        self.eval_source(source, interactive, false)
    }

    fn editor_error(&mut self, caller: &[u8], message: &[u8]) -> Flow {
        diagnostic(caller, b"", message);
        self.builtin_result(1, false)
    }

    fn fc_error(&mut self, message: &[u8], status: u8) -> Flow {
        diagnostic(b"fc", b"", message);
        self.builtin_result(status, false)
    }
}

fn list_entry(entry: &Entry, unnumbered: bool) -> Result<(), u32> {
    if !unnumbered {
        let mut digits = [0; 20];
        write_all(1, number(entry.serial, &mut digits))?;
    }
    for line in entry.command.split(|&byte| byte == b'\n') {
        write_all(1, b"\t")?;
        write_all(1, line)?;
        write_all(1, b"\n")?;
    }
    Ok(())
}

fn append(buffer: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    buffer.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    buffer.extend_from_slice(bytes);
    Ok(())
}

fn replace(source: &mut Vec<u8>, old: &[u8], new: &[u8]) -> Result<(), u32> {
    let at = if old.is_empty() { Some(0) } else { source.windows(old.len()).position(|word| word == old) };
    let Some(at) = at else { return Err(EINVAL) };
    let mut result = Vec::new();
    append(&mut result, &source[..at])?;
    append(&mut result, new)?;
    append(&mut result, &source[at + old.len()..])?;
    *source = result;
    Ok(())
}

struct EditFile([u8; 14]);

impl EditFile {
    fn create(source: &[u8]) -> Result<Self, u32> {
        let mut path = *b"/tmp/fc.XXXXXX";
        let fd = Fd(mkostemp(&mut path, O_CLOEXEC)?);
        let file = Self(path);
        write_all(fd.0, source)?;
        Ok(file)
    }

    fn read(&self) -> Result<Vec<u8>, u32> {
        let fd = Fd(open(&self.0, O_RDONLY | O_NONBLOCK | O_NOFOLLOW)?);
        let info = fstat(fd.0)?;
        if info.st_mode & S_IFMT != S_IFREG {
            return Err(EINVAL);
        }
        let mut source = Vec::new();
        let mut bytes = [0; 1024];
        loop {
            match read(fd.0, &mut bytes) {
                Ok(0) => return Ok(source),
                Ok(count) if !bytes[..count].contains(&0) => append(&mut source, &bytes[..count])?,
                Ok(_) => return Err(EINVAL),
                Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for EditFile {
    fn drop(&mut self) {
        let _ = unlink(&self.0);
    }
}
