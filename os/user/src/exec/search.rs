//! Search executable paths in the calling process's namespace.
use super::Arguments;
use crate::{
    client::{encode_arguments, exec_encoded},
    EACCES, EINVAL, ENAMETOOLONG, ENOENT, ENOEXEC, ENOTDIR, PATH_MAX,
};
use core::convert::Infallible;

pub(crate) const DEFAULT_PATH: &[u8] = b"/bin:/usr/bin";
type ExecResult = Result<Infallible, u32>;

/// Replace the program using the supplied PATH and environment.
/// An unrecognized executable is passed to `/bin/sh`.
pub fn execvp(file: &[u8], path: Option<&[u8]>, argv: &[&[u8]], envp: &[&[u8]]) -> ExecResult {
    execvp_iter(file, path, argv.iter().copied(), envp.iter().copied())
}

/// Search PATH using argument and environment strings from the caller's vectors.
pub fn execvp_iter<'a>(
    file: &[u8], path: Option<&[u8]>,
    argv: impl IntoIterator<Item = &'a [u8]>,
    envp: impl IntoIterator<Item = &'a [u8]>,
) -> ExecResult {
    let mut args = Arguments::new();
    encode_arguments(&mut args, argv, envp)?;
    execvp_with_args(file, path, &mut args)
}

pub(crate) fn execvp_with_args(file: &[u8], path: Option<&[u8]>, args: &mut Arguments) -> ExecResult {
    exec_path(file, Some(path.unwrap_or(DEFAULT_PATH)), args, |script, args| {
        args.set_shell_arguments(script)?;
        exec_encoded(b"/bin/sh", args.encoded())
    })
}

pub(crate) fn exec_path(
    file: &[u8],
    search: Option<&[u8]>,
    args: &mut Arguments,
    on_format_error: impl FnOnce(&[u8], &mut Arguments) -> ExecResult,
) -> ExecResult {
    if file.is_empty() {
        return Err(ENOENT);
    }
    if file.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    if file.contains(&0) {
        return Err(EINVAL);
    }
    let Some(path) = search.filter(|_| !file.contains(&b'/')) else {
        return match exec_encoded(file, args.encoded()) {
            Err(ENOEXEC) => on_format_error(file, args),
            result => result,
        };
    };

    let mut candidate = [0; PATH_MAX];
    let mut error = ENOENT;
    for directory in path.split(|&byte| byte == b':') {
        let slash = usize::from(!directory.is_empty() && !directory.ends_with(b"/"));
        if directory.len() >= PATH_MAX - file.len() - slash {
            if error == ENOENT {
                error = ENAMETOOLONG;
            }
            continue;
        }
        let start = directory.len() + slash;
        candidate[..directory.len()].copy_from_slice(directory);
        if slash == 1 {
            candidate[start - 1] = b'/';
        }
        candidate[start..start + file.len()].copy_from_slice(file);
        let candidate = &candidate[..start + file.len()];
        match exec_encoded(candidate, args.encoded()) {
            Err(ENOENT | ENOTDIR) => {}
            Err(EACCES) => error = EACCES,
            Err(ENOEXEC) => return on_format_error(candidate, args),
            result => return result,
        }
    }
    Err(error)
}
