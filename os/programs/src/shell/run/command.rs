//! Resolve a command name without invoking a shell function.
use super::{Edits, Flow, Shell, Terminal, Vec, Work, diagnostic, functions,
            is_builtin, is_special_builtin, write_all};
use dcpu32_user::{AT_EACCESS, AT_FDCWD, EACCES, ENOENT, ENOTDIR, PATH_MAX, X_OK, faccessat, getcwd, stat,
                   stat::{S_IFMT, S_IFREG}};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Query {
    Name,
    Verbose,
}

impl Shell<'_> {
    #[inline(never)]
    pub(super) fn command_builtin<'a>(
        &mut self, arguments: impl Iterator<Item = &'a [u8]>, terminal: Option<Terminal>,
        temporary: Option<&Edits>, interactive: bool, replace: bool,
    ) -> Flow {
        let mut args = arguments.peekable();
        let mut standard_path = false;
        let (utility, query) = loop {
            let Some((use_default_path, query)) = options(&mut args) else {
                diagnostic(b"command", b"", b"usage: command [-p] utility [argument...] or command [-p] [-v|-V] name");
                return self.builtin_result(127, false);
            };
            standard_path |= use_default_path;
            if query.is_some() || args.peek() != Some(&b"command".as_slice()) {
                break (args.next(), query);
            }
            args.next();
        };
        if let Some(query) = query {
            let status = self.describe_commands(b"command", utility.into_iter().chain(args),
                                                standard_path, query, temporary);
            return self.builtin_result(status, false);
        }
        let Some(utility) = utility else { return self.builtin_result(0, false) };
        if is_builtin(utility) {
            // These utilities must keep their normal effects in this shell,
            // with utility errors handled as for regular builtins.
            return match utility {
                b"exec" => self.exec_builtin(args, interactive, false, temporary),
                b"." | b"eval" => self.with_script_assignments(utility, temporary, |shell| {
                    if utility == b"." {
                        shell.dot(args, terminal, interactive, false)
                    } else {
                        shell.eval(args, interactive, false)
                    }
                }),
                b"export" | b"readonly" => self.declare(utility, args, true),
                b"unset" => self.unset(args, true),
                b"return" => self.return_from_call(args, true),
                _ => self.builtin(utility, &mut args as &mut dyn Iterator<Item = &'a [u8]>,
                                  terminal, temporary, interactive),
            };
        }
        if replace {
            let status = self.replace_with_path(utility, args, standard_path, temporary);
            super::exec::report_failure(utility, status);
            return self.builtin_result(status, false);
        }
        let mut operands = Vec::new();
        for arg in args {
            if operands.try_reserve(1).is_err() {
                diagnostic(b"command", utility, b"cannot allocate argument list");
                return self.builtin_result(126, false);
            }
            operands.push(arg);
        }
        let work = Work::Utility { name: utility, args: &operands, standard_path, temporary };
        self.launch_pipeline(work, utility, false, interactive, None)
    }

    #[inline(never)]
    pub(super) fn with_script_assignments(
        &mut self, utility: &[u8], temporary: Option<&Edits>, execute: impl FnOnce(&mut Self) -> Flow,
    ) -> Flow {
        let Some(overlay) = temporary else { return execute(self) };
        let mut saved = Edits::new();
        if self.variables.enter_temporary(overlay, &mut saved).is_err() {
            diagnostic(b"command", utility, b"temporary variable limit exceeded");
            return self.builtin_result(1, false);
        }
        let flow = execute(self);
        self.variables.leave_temporary(overlay, &saved);
        flow
    }

    pub(super) fn type_builtin<'a>(
        &self, args: impl Iterator<Item = &'a [u8]>, temporary: Option<&Edits>,
    ) -> u8 {
        let mut args = args.peekable();
        args.next_if_eq(&b"--".as_slice());
        self.describe_commands(b"type", args, false, Query::Verbose, temporary)
    }

    fn describe_commands<'a>(
        &self, utility: &[u8], args: impl Iterator<Item = &'a [u8]>, standard_path: bool,
        query: Query, temporary: Option<&Edits>,
    ) -> u8 {
        let view = self.variables.view();
        let view = if let Some(edits) = temporary { view.with(edits) } else { view };
        let path = super::exec::command_path(view.value(b"PATH"), standard_path);
        let mut args = args.peekable();
        let mut failed = args.peek().is_none();
        for name in args {
            if !reserved(name) {
                if let Some(value) = self.aliases.value(name) {
                    failed |= super::write_declaration(b"alias ", name, Some(value)).is_err();
                    continue;
                }
            }
            let remembered = (!standard_path).then(|| self.remembered_command(name, temporary)).flatten();
            failed |= describe(utility, name, path, remembered.as_deref(), query).is_err();
        }
        u8::from(failed)
    }
}

fn options<'a>(args: &mut core::iter::Peekable<impl Iterator<Item = &'a [u8]>>) -> Option<(bool, Option<Query>)> {
    let mut standard_path = false;
    let mut query = None;
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" {
            break;
        }
        for &flag in &option[1..] {
            match flag {
                b'p' => standard_path = true,
                b'v' if query != Some(Query::Verbose) => query = Some(Query::Name),
                b'V' if query != Some(Query::Name) => query = Some(Query::Verbose),
                _ => return None,
            }
        }
    }
    Some((standard_path, query))
}

pub(super) fn keeps_redirects<'a>(arguments: impl Iterator<Item = &'a [u8]>) -> bool {
    let mut args = arguments.peekable();
    loop {
        if !matches!(options(&mut args), Some((_, None))) {
            return false;
        }
        match args.next() {
            Some(b"command") => {}
            Some(b"exec") => {
                args.next_if_eq(&b"--".as_slice());
                return args.next().is_none();
            }
            _ => return false,
        }
    }
}

fn describe(utility: &[u8], name: &[u8], path: &[u8], remembered: Option<&[u8]>, query: Query) -> Result<(), ()> {
    let kind: &[u8] = if reserved(name) {
        b" is a reserved word"
    } else if is_special_builtin(name) {
        b" is a special shell builtin"
    } else if functions::defined(name) {
        b" is a shell function"
    } else if is_builtin(name) {
        b" is a shell builtin"
    } else {
        let mut buffer = [0; PATH_MAX];
        let length = remembered.and_then(|candidate| executable(candidate, path, &mut buffer, Lookup::Describe))
            .or_else(|| executable(name, path, &mut buffer, Lookup::Describe));
        let Some(length) = length else {
            if query == Query::Verbose {
                diagnostic(utility, name, b"not found");
            }
            return Err(());
        };
        if query == Query::Verbose {
            write_all(1, name).and_then(|()| write_all(1, b" is an executable at ")).map_err(|_| ())?;
        }
        return write_all(1, &buffer[..length]).and_then(|()| write_all(1, b"\n")).map_err(|_| ());
    };
    write_all(1, name)
        .and_then(|()| if query == Query::Verbose { write_all(1, kind) } else { Ok(()) })
        .and_then(|()| write_all(1, b"\n")).map_err(|_| ())
}

pub(super) fn reserved(name: &[u8]) -> bool {
    matches!(name, b"if" | b"then" | b"else" | b"elif" | b"fi" | b"do" | b"done" |
        b"case" | b"esac" | b"while" | b"until" | b"for" | b"in" | b"{" | b"}" | b"!")
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Lookup {
    Describe,
    ExplicitHash,
    AutomaticHash,
}

pub(super) fn executable(name: &[u8], path: &[u8], output: &mut [u8; PATH_MAX], lookup: Lookup) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let has_slash = name.contains(&b'/');
    let candidates = if has_slash { b"".as_slice() } else { path };
    let absolute_output = lookup == Lookup::Describe;
    let mut cwd = [0; PATH_MAX];
    for directory in candidates.split(|&byte| byte == b':') {
        let directory = if !absolute_output && !has_slash && directory.is_empty() { b"." } else { directory };
        let absolute = name.starts_with(b"/") || directory.starts_with(b"/");
        let cwd = if absolute || !absolute_output {
            b"".as_slice()
        } else {
            let Ok(path) = getcwd(&mut cwd) else { continue };
            path
        };
        let mut used = 0;
        for item in [cwd, directory, name] {
            if item.is_empty() {
                continue;
            }
            if used != 0 && output[used - 1] != b'/' {
                let Some(separator) = output.get_mut(used) else { break };
                *separator = b'/';
                used += 1;
            }
            let Some(destination) = output.get_mut(used..used + item.len()) else {
                used = 0;
                break;
            };
            destination.copy_from_slice(item);
            used += item.len();
        }
        if used != 0 && used < PATH_MAX {
            let candidate = &output[..used];
            let access = match stat(candidate) {
                Ok(info) if info.st_mode & S_IFMT == S_IFREG => faccessat(AT_FDCWD, candidate, X_OK, AT_EACCESS),
                Ok(_) => continue,
                Err(error) => Err(error),
            };
            match access {
                Ok(()) => return Some(used),
                Err(ENOENT | ENOTDIR | EACCES) => continue,
                // execvp stops on these errors, so a later entry cannot be cached.
                Err(_) if lookup == Lookup::AutomaticHash => return None,
                Err(_) => (),
            }
        }
    }
    None
}
