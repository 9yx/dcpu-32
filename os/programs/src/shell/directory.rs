//! Working-directory builtins and the environment exported to commands.
extern crate alloc;

use alloc::vec::Vec;
use crate::{
    io::{diagnostic, write_all},
    path::{directory_stat, enter_directory, logical_path, search_directory},
    pwd::{physical_path, valid_logical},
};
use dcpu32_user::stat::{S_IFDIR, S_IFMT};
use dcpu32_user::{faccessat, AT_EACCESS, AT_FDCWD, CWD_MAX, ENAMETOOLONG, ENOENT, ENOMEM, ENOTDIR, PATH_MAX, X_OK};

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
    let old = match view.value(b"PWD").filter(|p| valid_logical(p)) {
        Some(pwd) => copy_path(pwd),
        None => physical_path(),
    };
    let old = match old {
        Ok(path) => path,
        Err(ENOENT | ENAMETOOLONG) => Vec::new(),
        Err(_) => {
            diagnostic(b"cd", b"", b"cannot read working directory");
            return failure;
        }
    };
    let cdpath = if operand == Some(b"-") { None } else { view.value(b"CDPATH") };
    let plan = (|| {
        let path = copy_path(path)?;
        let selected = select(&path, cdpath)?;
        let candidate = selected.as_ref().map_or(path.as_slice(), |(name, _)| name);
        let current = if logical && (candidate.starts_with(b"/") || !old.is_empty()) {
            Some(canonical(&old, candidate)?)
        } else {
            None
        };
        Ok::<_, u32>((path, selected, current))
    })();
    let (path, selected, current) = match plan {
        Ok(plan) => plan,
        Err(_) => {
            diagnostic(b"cd", path, b"cannot change directory");
            return failure;
        }
    };
    let (candidate, print) = selected.as_ref().map_or((path.as_slice(), false), |(name, print)| (name, *print));
    let print = print || operand == Some(b"-");
    let reserved = current.as_ref().map_or(CWD_MAX, Vec::len);
    if !variables.reserve_directory_space(old.len(), reserved) {
        diagnostic(b"cd", b"", b"no space for directory variables");
        return failure;
    }

    let has_parent = candidate.split(|&byte| byte == b'/').any(|part| part == b"..");
    let enter = match current.as_deref() {
        Some(canonical) if has_parent => relative_to(&old, canonical),
        _ => candidate,
    };
    if enter_directory(enter).is_err() {
        diagnostic(b"cd", &path, b"cannot change directory");
        return failure;
    }
    let current = current.or_else(|| physical_path().ok());
    if let Some(path) = current.as_ref() {
        if path.len() > reserved && !variables.reserve_directory_space(old.len(), path.len()) {
            variables.update_directories(&old, None);
            diagnostic(b"cd", b"", b"no space for directory variables");
            return if physical_checked { 1 } else { failure };
        }
    }
    let current = current.as_deref();
    variables.update_directories(&old, current);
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

fn copy_path(path: &[u8]) -> Result<Vec<u8>, u32> {
    let mut buffer = Vec::new();
    buffer.try_reserve_exact(path.len()).map_err(|_| ENOMEM)?;
    buffer.extend_from_slice(path);
    Ok(buffer)
}

fn canonical(old: &[u8], candidate: &[u8]) -> Result<Vec<u8>, u32> {
    let size = old.len().checked_add(candidate.len()).and_then(|n| n.checked_add(2)).ok_or(ENAMETOOLONG)?;
    let mut path = Vec::new();
    path.try_reserve_exact(size).map_err(|_| ENOMEM)?;
    path.resize(size, 0);
    let len = logical_path(old, candidate, &mut path, searchable)?;
    path.truncate(len);
    Ok(path)
}

fn relative_to<'a>(old: &[u8], canonical: &'a [u8]) -> &'a [u8] {
    if canonical.len() < PATH_MAX || old.is_empty() {
        return canonical;
    }
    let Some(suffix) = canonical.strip_prefix(old) else { return canonical; };
    if suffix.is_empty() {
        return b".";
    }
    if old.ends_with(b"/") {
        suffix
    } else {
        suffix.strip_prefix(b"/").unwrap_or(canonical)
    }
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
    if directory.len() >= PATH_MAX {
        return search_directory(directory);
    }
    if directory_stat(directory)?.st_mode & S_IFMT != S_IFDIR {
        return Err(ENOTDIR);
    }
    faccessat(AT_FDCWD, directory, X_OK, AT_EACCESS)
}

fn select(path: &[u8], cdpath: Option<&[u8]>) -> Result<Option<(Vec<u8>, bool)>, u32> {
    let first = path.split(|&byte| byte == b'/').next().unwrap_or(b"");
    if let Some(search) = cdpath.filter(|_| !matches!(first, b"" | b"." | b"..")) {
        let mut candidate = Vec::new();
        for component in search.split(|&byte| byte == b':') {
            let print = !component.is_empty();
            let dir = if print { component } else { b"." };
            candidate.clear();
            candidate.try_reserve(dir.len() + 1 + path.len()).map_err(|_| ENOMEM)?;
            candidate.extend_from_slice(dir);
            if !dir.ends_with(b"/") {
                candidate.push(b'/');
            }
            candidate.extend_from_slice(path);
            if directory_stat(&candidate).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR) {
                return Ok(Some((candidate, print)));
            }
        }
    }
    Ok(None)
}
