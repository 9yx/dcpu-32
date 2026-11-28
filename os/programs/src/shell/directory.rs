//! Working-directory builtins and the environment exported to commands.
use crate::io::{diagnostic, write_all};
use dcpu32_user::{chdir, getcwd, CWD_MAX, ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX};

const PWD: &[u8] = b"PWD=";
const OLDPWD: &[u8] = b"OLDPWD=";

pub(super) struct Directories {
    previous: [u8; CWD_MAX + OLDPWD.len()],
    previous_len: usize,
}

impl Directories {
    pub(super) const fn new() -> Self {
        Self { previous: [0; CWD_MAX + OLDPWD.len()], previous_len: 0 }
    }

    pub(super) fn cd<'a>(
        &mut self, args: impl Iterator<Item = &'a [u8]>, env: &[&[u8]],
    ) -> u8 {
        let Ok(operand) = operand(args) else {
            diagnostic(b"cd", b"", b"usage: cd [-L|-P] [directory]");
            return 2;
        };
        let previous = self.previous().and_then(|entry| entry.strip_prefix(OLDPWD));
        let path = match operand {
            Some(b"-") => previous.or_else(|| value(env, OLDPWD)),
            Some(path) => Some(path),
            None => value(env, b"HOME="),
        };
        let Some(path) = path.filter(|path| !path.is_empty()) else {
            diagnostic(b"cd", b"", b"directory is unset or empty");
            return 1;
        };
        let mut old = [0; CWD_MAX];
        let old = match getcwd(&mut old) {
            Ok(path) => path,
            Err(ENOENT) => &[],
            Err(_) => {
                diagnostic(b"cd", b"", b"cannot read working directory");
                return 1;
            }
        };
        let cdpath = if operand == Some(b"-") { None } else { value(env, b"CDPATH=") };
        let print = match change(path, cdpath) {
            Ok(print) => print || operand == Some(b"-"),
            Err(_) => {
                diagnostic(b"cd", path, b"cannot change directory");
                return 1;
            }
        };
        self.previous_len = OLDPWD.len() + old.len();
        self.previous[..OLDPWD.len()].copy_from_slice(OLDPWD);
        self.previous[OLDPWD.len()..self.previous_len].copy_from_slice(old);
        if print { print_directory(b"cd") } else { 0 }
    }

    fn previous(&self) -> Option<&[u8]> {
        (self.previous_len != 0).then(|| &self.previous[..self.previous_len])
    }

    pub(super) fn environment<'a>(
        &'a self, original: &[&'a [u8]], pwd: &'a mut [u8; CWD_MAX + PWD.len()],
        output: &'a mut [&'a [u8]; 128],
    ) -> &'a [&'a [u8]] {
        pwd[..PWD.len()].copy_from_slice(PWD);
        let len = getcwd(&mut pwd[PWD.len()..]).ok().map(<[u8]>::len);
        let mut current = len.map(|len| &pwd[..PWD.len() + len]);
        let mut previous = self.previous();
        let mut used = 0;
        for &entry in original {
            output[used] = if entry.starts_with(PWD) {
                current.take().unwrap_or(entry)
            } else if entry.starts_with(OLDPWD) {
                previous.take().unwrap_or(entry)
            } else {
                entry
            };
            used += 1;
        }
        for entry in [current, previous].into_iter().flatten() {
            if let Some(slot) = output.get_mut(used) {
                *slot = entry;
                used += 1;
            }
        }
        &output[..used]
    }
}

pub(super) fn pwd<'a>(args: impl Iterator<Item = &'a [u8]>) -> u8 {
    if !matches!(operand(args), Ok(None)) {
        diagnostic(b"pwd", b"", b"usage: pwd [-L|-P]");
        return 2;
    }
    print_directory(b"pwd")
}

fn operand<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> Result<Option<&'a [u8]>, ()> {
    while let Some(arg) = args.next() {
        match arg {
            b"-L" | b"-P" => (), // Both walk the same directory tree on a volume without links.
            b"--" => {
                let path = args.next();
                return if args.next().is_none() { Ok(path) } else { Err(()) };
            }
            b"-" => return if args.next().is_none() { Ok(Some(arg)) } else { Err(()) },
            other if other.starts_with(b"-") => return Err(()),
            path => return if args.next().is_none() { Ok(Some(path)) } else { Err(()) },
        }
    }
    Ok(None)
}

fn value<'a>(env: &[&'a [u8]], prefix: &[u8]) -> Option<&'a [u8]> {
    env.iter().find_map(|entry| entry.strip_prefix(prefix))
}

fn change(path: &[u8], cdpath: Option<&[u8]>) -> Result<bool, u32> {
    let first = path.split(|&byte| byte == b'/').next().unwrap_or(b"");
    if let Some(search) = cdpath.filter(|_| !matches!(first, b"" | b"." | b"..")) {
        let mut candidate = [0; PATH_MAX - 1];
        for dir in search.split(|&byte| byte == b':') {
            let separator = usize::from(!dir.is_empty() && !dir.ends_with(b"/"));
            let start = dir.len() + separator;
            let Some(bytes) = candidate.get_mut(..start + path.len()) else {
                continue;
            };
            bytes[..dir.len()].copy_from_slice(dir);
            if separator != 0 {
                bytes[dir.len()] = b'/';
            }
            bytes[start..].copy_from_slice(path);
            match chdir(bytes) {
                Ok(()) => return Ok(!dir.is_empty()),
                Err(ENOENT | ENOTDIR | ENAMETOOLONG) => (),
                Err(errno) => return Err(errno),
            }
        }
    }
    chdir(path).map(|()| false)
}

fn print_directory(command: &[u8]) -> u8 {
    let mut buffer = [0; CWD_MAX];
    let result = getcwd(&mut buffer).map(<[u8]>::len).and_then(|len| {
        buffer[len] = b'\n';
        write_all(1, &buffer[..=len])
    });
    match result {
        Ok(()) => 0,
        Err(_) => {
            diagnostic(command, b"", b"cannot print working directory");
            1
        }
    }
}
