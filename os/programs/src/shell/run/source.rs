//! Load shell scripts through the guest's POSIX file interface.
use dcpu32_user::{
    close, fcntl, fstat, getegid, geteuid, getgid, getuid, open, read, EACCES, ENAMETOOLONG, ENOENT, ENOTDIR,
    F_DUPFD_CLOEXEC, O_CLOEXEC, O_RDONLY, PATH_MAX,
};
use dcpu32_user::stat::{S_IFDIR, S_IFMT};
use super::{diagnostic, exit_status, syntax, CommandInput, Flow, Shell, Terminal, DEFAULT_PATH, MAX_LINE, NAME, REDIRECT_FDS};
use super::MAX_NESTED_EXECUTION_DEPTH;

const MAX_SOURCE_DEPTH: u8 = 4;

pub(super) struct FileInput {
    fd: i32,
    block: [u8; 256],
    at: usize,
    len: usize,
}

impl FileInput {
    pub(super) fn byte(&mut self) -> Result<Option<u8>, u32> {
        if self.at == self.len {
            self.len = read(self.fd, &mut self.block)?;
            self.at = 0;
            if self.len == 0 {
                return Ok(None);
            }
        }
        let byte = self.block[self.at];
        self.at += 1;
        Ok(Some(byte))
    }
}

impl Drop for FileInput {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

pub(super) fn open_script(path: &[u8]) -> Result<FileInput, u32> {
    let opened = open(path, O_RDONLY | O_CLOEXEC)?;
    let reserved = fstat(opened).and_then(|stat| {
        if stat.st_mode & S_IFMT == S_IFDIR {
            Err(ENOENT)
        } else if opened < REDIRECT_FDS as i32 {
            // Stay outside the descriptor numbers accepted by shell redirections.
            fcntl(opened, F_DUPFD_CLOEXEC, REDIRECT_FDS as u32)
        } else {
            Ok(opened)
        }
    });
    if reserved != Ok(opened) {
        let _ = close(opened);
    }
    Ok(FileInput { fd: reserved?, block: [0; 256], at: 0, len: 0 })
}

#[inline(never)]
fn find_script(file: &[u8], path: &[u8]) -> Result<FileInput, u32> {
    if file.is_empty() || file.contains(&0) {
        return Err(ENOENT);
    }
    if file.contains(&b'/') {
        return open_script(file);
    }
    let mut name = [0; PATH_MAX];
    for directory in path.split(|&byte| byte == b':') {
        let slash = usize::from(!directory.is_empty() && !directory.ends_with(b"/"));
        let start = directory.len() + slash;
        let end = start + file.len();
        if end >= name.len() {
            continue;
        }
        name[..directory.len()].copy_from_slice(directory);
        if slash != 0 {
            name[start - 1] = b'/';
        }
        name[start..end].copy_from_slice(file);
        match open_script(&name[..end]) {
            Err(ENOENT | ENOTDIR | EACCES | ENAMETOOLONG) => (),
            result => return result,
        }
    }
    Err(ENOENT)
}

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn startup_file(&mut self) -> Flow {
        let Some(value) = self.variables.view().value(b"ENV").filter(|value| !value.is_empty()) else {
            return Flow::Continue;
        };
        // Check before expansion, which can run substitutions or change variables.
        if !matches!((getuid(), geteuid(), getgid(), getegid()),
            (Ok(uid), Ok(euid), Ok(gid), Ok(egid)) if uid == euid && gid == egid)
        {
            return Flow::Continue;
        }
        let mut template = [0; MAX_LINE];
        let Some(template) = template.get_mut(..value.len()) else {
            diagnostic(NAME, b"ENV", b"startup pathname exceeds shell limits");
            return Flow::Continue;
        };
        template.copy_from_slice(value);
        let mut path = [0; PATH_MAX - 1];
        let len = match syntax::expand_here(template, &mut self.expansion(true, None, None), &mut syntax::Output::Fixed(&mut path)) {
            Ok(len) => len,
            Err(_) => {
                diagnostic(NAME, b"ENV", b"cannot expand startup pathname");
                return Flow::Continue;
            }
        };
        let path = &path[..len];
        if !path.starts_with(b"/") {
            return Flow::Continue;
        }
        match open_script(path) {
            Ok(input) => self.run_source(CommandInput::File(input), self.terminal, true),
            Err(ENOENT | ENOTDIR) => Flow::Continue,
            Err(_) => {
                diagnostic(NAME, path, b"cannot open ENV startup file");
                Flow::Continue
            }
        }
    }

    #[inline(never)]
    pub(super) fn dot<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, terminal: Option<Terminal>, interactive: bool, fatal: bool,
    ) -> Flow {
        let mut args = args.peekable();
        args.next_if_eq(&b"--".as_slice());
        let Some(file) = args.next().filter(|_| args.next().is_none()) else {
            diagnostic(b".", b"", b"expected one file operand");
            self.status = 2;
            return if fatal { Flow::Exit } else { Flow::Continue };
        };
        if self.source_depth >= MAX_SOURCE_DEPTH || self.execution_depth >= MAX_NESTED_EXECUTION_DEPTH {
            diagnostic(b".", file, b"source nesting limit exceeded");
            self.status = 2;
            return if fatal { Flow::Exit } else { Flow::Continue };
        }
        let path = self.variables.view().value(b"PATH").unwrap_or(&DEFAULT_PATH[5..]);
        let input = match find_script(file, path) {
            Ok(input) => input,
            Err(_) => {
                diagnostic(b".", file, b"cannot open source file");
                self.status = 1;
                return if fatal { Flow::Exit } else { Flow::Continue };
            }
        };
        self.run_source(CommandInput::Dot { file: input, fatal }, terminal, interactive)
    }

    fn run_source(&mut self, input: CommandInput<'_>, terminal: Option<Terminal>, interactive: bool) -> Flow {
        let original_terminal = core::mem::replace(&mut self.terminal, terminal);
        self.source_depth += 1;
        self.execution_depth += 1;
        let flow = self.read_commands(input, false, interactive);
        self.execution_depth -= 1;
        self.source_depth -= 1;
        self.terminal = original_terminal;
        match flow {
            Flow::Empty => {
                self.status = 0;
                Flow::Continue
            }
            Flow::Return => Flow::Continue,
            other => other,
        }
    }

    pub(super) fn return_from_call<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, interactive: bool,
    ) -> Flow {
        if self.source_depth == 0 && self.function_depth == 0 {
            diagnostic(b"return", b"", b"outside a function or sourced file");
            self.status = 2;
            return if interactive { Flow::Continue } else { Flow::Exit };
        }
        self.status = exit_status(b"return", args, self.status);
        Flow::Return
    }
}
