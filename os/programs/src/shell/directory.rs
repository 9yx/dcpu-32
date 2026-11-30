//! Working-directory builtins and the environment exported to commands.
use crate::io::{diagnostic, write_all};
use dcpu32_user::{chdir, getcwd, CWD_MAX, ENAMETOOLONG, ENOENT, ENOTDIR, PATH_MAX};

use super::variables::{Edits, Variables};

pub(super) fn cd<'a>(
    args: impl Iterator<Item = &'a [u8]>, variables: &mut Variables<'_>, temporary: Option<&Edits>,
) -> u8 {
    let Ok(operand) = operand(args) else {
        diagnostic(b"cd", b"", b"usage: cd [-L|-P] [directory]");
        return 2;
    };
    let view = variables.view();
    let view = if let Some(edits) = temporary { view.with(edits) } else { view };
    let path = match operand {
        Some(b"-") => view.value(b"OLDPWD"),
        Some(path) => Some(path),
        None => view.value(b"HOME"),
    };
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        diagnostic(b"cd", b"", b"directory is unset or empty");
        return 1;
    };
    if let Some(name) = [b"PWD".as_slice(), b"OLDPWD"].into_iter().find(|name| view.is_readonly(name)) {
        diagnostic(b"cd", name, b"readonly variable");
        return 1;
    }
    if !variables.directory_space(CWD_MAX) {
        diagnostic(b"cd", b"", b"no space for directory variables");
        return 1;
    }
    let mut old = [0; CWD_MAX];
    let old = match getcwd(&mut old) {
        Ok(path) => path,
        Err(ENOENT | ENAMETOOLONG) => &[],
        Err(_) => {
            diagnostic(b"cd", b"", b"cannot read working directory");
            return 1;
        }
    };
    let cdpath = if operand == Some(b"-") { None } else { view.value(b"CDPATH") };
    let print = match change(path, cdpath) {
        Ok(print) => print || operand == Some(b"-"),
        Err(_) => {
            diagnostic(b"cd", path, b"cannot change directory");
            return 1;
        }
    };
    // Capacity for both writes was checked before changing directories.
    // Store a shrinking update first so it frees any space the other needs.
    let mut current = [0; CWD_MAX];
    let current = getcwd(&mut current).ok();
    variables.update_directories(old, current);
    if print { print_directory(b"cd") } else { 0 }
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
