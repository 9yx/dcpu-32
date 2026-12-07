//! Working-directory builtins and the environment exported to commands.
use crate::{io::{diagnostic, write_all}, path::logical_path, pwd::valid_logical};
use dcpu32_user::stat::{S_IFDIR, S_IFMT};
use dcpu32_user::{chdir, faccessat, getcwd, stat, AT_EACCESS, AT_FDCWD, X_OK, CWD_MAX, ENAMETOOLONG, ENOENT, ENOTDIR, ERANGE, PATH_MAX};

use super::variables::{Edits, Variables};

pub(super) fn cd<'a>(
    args: impl Iterator<Item = &'a [u8]>, variables: &mut Variables<'_>, temporary: Option<&Edits>,
) -> u8 {
    let Ok((logical, require_pwd, operand)) = operand(args) else {
        diagnostic(b"cd", b"", b"usage: cd [-e] [-L|-P] [directory]");
        return 2;
    };
    let physical_checked = require_pwd && !logical;
    let failure = if physical_checked { 2 } else { 1 };
    if !variables.reserve_directory_space(CWD_MAX) {
        diagnostic(b"cd", b"", b"no space for directory variables");
        return failure;
    }
    let view = variables.view();
    let view = if let Some(edits) = temporary { view.with(edits) } else { view };
    let path = match operand {
        Some(b"-") => view.value(b"OLDPWD"),
        Some(path) => Some(path),
        None => view.value(b"HOME"),
    };
    let Some(path) = path.filter(|path| !path.is_empty()) else {
        diagnostic(b"cd", b"", b"directory is unset or empty");
        return failure;
    };
    if let Some(name) = [b"PWD".as_slice(), b"OLDPWD"].into_iter().find(|name| view.is_readonly(name)) {
        diagnostic(b"cd", name, b"readonly variable");
        return failure;
    }
    let mut old = [0; CWD_MAX];
    let old = match view.value(b"PWD").filter(|p| p.len() < CWD_MAX && valid_logical(p)) {
        Some(pwd) => {
            old[..pwd.len()].copy_from_slice(pwd);
            Ok(&old[..pwd.len()])
        }
        None => getcwd(&mut old),
    };
    let old = match old {
        Ok(path) => path,
        Err(ENOENT | ENAMETOOLONG | ERANGE) => &[],
        Err(_) => {
            diagnostic(b"cd", b"", b"cannot read working directory");
            return failure;
        }
    };
    let cdpath = if operand == Some(b"-") { None } else { view.value(b"CDPATH") };
    let mut current = [0; CWD_MAX];
    let mut logical_len = None;
    let print = match change(path, cdpath, |candidate| {
        if logical && (candidate.starts_with(b"/") || !old.is_empty()) {
            let has_parent = candidate.split(|&b| b == b'/').any(|part| part == b"..");
            match logical_path(old, candidate, &mut current, searchable) {
                Ok(len) => {
                    chdir(if has_parent { &current[..len] } else { candidate })?;
                    logical_len = Some(len);
                    return Ok(());
                }
                Err(ENAMETOOLONG) if !has_parent => (),
                Err(error) => return Err(error),
            }
        }
        chdir(candidate)
    }) {
        Ok(print) => print || operand == Some(b"-"),
        Err(_) => {
            diagnostic(b"cd", path, b"cannot change directory");
            return failure;
        }
    };
    // Capacity for both writes was reserved before changing directories.
    let current = match logical_len {
        Some(len) => Some(&current[..len]),
        None => getcwd(&mut current).ok(),
    };
    variables.update_directories(old, current);
    if physical_checked && current.is_none() {
        diagnostic(b"cd", b"", b"cannot determine working directory");
        return 1;
    }
    if print && current.is_some_and(|p| write_all(1, p).and_then(|_| write_all(1, b"\n")).is_err()) {
        diagnostic(b"cd", b"", b"cannot print working directory");
        return failure;
    }
    0
}

fn operand<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> Result<(bool, bool, Option<&'a [u8]>), ()> {
    let mut logical = true;
    let mut require_pwd = false;
    while let Some(arg) = args.next() {
        let path = if arg == b"--" {
            args.next()
        } else if arg != b"-" && arg.starts_with(b"-") {
            for option in &arg[1..] {
                match option {
                    b'L' => logical = true,
                    b'P' => logical = false,
                    b'e' => require_pwd = true,
                    _ => return Err(()),
                }
            }
            continue;
        } else {
            Some(arg)
        };
        return if args.next().is_none() { Ok((logical, require_pwd, path)) } else { Err(()) };
    }
    Ok((logical, require_pwd, None))
}

fn searchable(directory: &[u8]) -> Result<(), u32> {
    if stat(directory)?.st_mode & S_IFMT != S_IFDIR {
        return Err(ENOTDIR);
    }
    faccessat(AT_FDCWD, directory, X_OK, AT_EACCESS)
}

fn change(path: &[u8], cdpath: Option<&[u8]>, mut enter: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<bool, u32> {
    let first = path.split(|&byte| byte == b'/').next().unwrap_or(b"");
    if let Some(search) = cdpath.filter(|_| !matches!(first, b"" | b"." | b"..")) {
        let mut candidate = [0; PATH_MAX - 1];
        for component in search.split(|&byte| byte == b':') {
            let print = !component.is_empty();
            let dir = if print { component } else { b"." };
            let start = dir.len() + usize::from(!dir.ends_with(b"/"));
            let Some(bytes) = candidate.get_mut(..start + path.len()) else {
                continue;
            };
            bytes[..dir.len()].copy_from_slice(dir);
            if start != dir.len() {
                bytes[dir.len()] = b'/';
            }
            bytes[start..].copy_from_slice(path);
            if stat(bytes).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR) {
                return enter(bytes).map(|()| print);
            }
        }
    }
    enter(path).map(|()| false)
}
