#![no_std]
#![no_main]

extern crate alloc;

#[path = "xargs/input.rs"]
mod input;

use alloc::vec::Vec;
use dcpu32_programs::{
    io::{LocalizedConfirmation, diagnostic, input as open_input, read_byte, write_all},
    startup::Startup,
};
use dcpu32_user::{
    EINTR, ENOENT, ENOTDIR, O_CLOEXEC, O_RDONLY,
    allocator::Allocator, close, config::{SC_ARG_MAX, sysconf}, dup2, execvp_iter,
    exit, ffi::{__dcpu_mb_cur_max, locale_regex_case, select_environment_ctype},
    fork, open, pipe2, signal::{SIGCHLD, SigAction, sigaction}, waitpid,
};
use input::{Input, Mode};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

const NAME: &[u8] = b"xargs";
const HEADROOM: usize = 2048;
const POINTER: usize = size_of::<u32>();

#[derive(Clone, Copy, Default)]
enum Group<'a> {
    #[default]
    Fit,
    Arguments(usize),
    Lines(usize),
    Insert(&'a [u8]),
}

#[derive(Default)]
struct Options<'a> {
    group: Group<'a>,
    eof: Option<&'a [u8]>,
    size: Option<usize>,
    nul: bool,
    skip_empty: bool,
    prompt: bool,
    trace: bool,
    exact: bool,
}

fn options<'a>(args: &mut core::iter::Peekable<impl Iterator<Item = &'a [u8]>>) -> Option<Options<'a>> {
    let mut result = Options::default();
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = option[1..].iter();
        while let Some(&flag) = flags.next() {
            match flag {
                b'0' => result.nul = true,
                b'r' => result.skip_empty = true,
                b'p' => result.prompt = true,
                b't' => result.trace = true,
                b'x' => result.exact = true,
                b'E' | b'I' | b'L' | b'n' | b's' => {
                    let value = if flags.as_slice().is_empty() { args.next()? } else { flags.as_slice() };
                    match flag {
                        b'E' => result.eof = (!value.is_empty()).then_some(value),
                        b'I' if !value.is_empty() => result.group = Group::Insert(value),
                        b'L' => result.group = Group::Lines(positive(value)?),
                        b'n' => result.group = Group::Arguments(positive(value)?),
                        b's' => result.size = Some(positive(value)?),
                        _ => return None,
                    }
                    break;
                }
                _ => return None,
            }
        }
    }
    Some(result)
}

fn positive(bytes: &[u8]) -> Option<usize> {
    bytes.iter().try_fold(0usize, |value, &byte| {
        if !byte.is_ascii_digit() {
            return None;
        }
        value.checked_mul(10)?.checked_add((byte - b'0') as usize)
    }).filter(|&value| value != 0)
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let Some(options) = options(&mut args) else {
        diagnostic(NAME, b"", b"usage: xargs [-0prtx] [-E eof] [-I repl|-L lines|-n args] [-s size] [utility [argument...]]");
        return 2;
    };
    let command = args.next().unwrap_or(b"echo");
    let prefix: Vec<_> = core::iter::once(command).chain(args).collect();
    if sigaction(SIGCHLD, Some(SigAction::DEFAULT)).is_err() {
        return i32::from(failure(command, b"cannot prepare child status"));
    }
    let environment: Vec<_> = start.environment().collect();
    let environment_bytes = environment.iter().map(|arg| arg.len() + 1 + POINTER).sum::<usize>();
    let max = sysconf(SC_ARG_MAX).ok().flatten().unwrap_or(0) as usize;
    let limits = Limits {
        // POSIX requires the command line to be strictly smaller than -s.
        command: options.size.map_or(max, |size| size - 1),
        combined: max.saturating_sub(HEADROOM + environment_bytes + 2 * POINTER),
    };
    let confirmation = if options.prompt {
        match LocalizedConfirmation::from_environment(start) {
            Ok(confirmation) => Some(confirmation),
            Err(_) => return i32::from(failure(b"", b"cannot compile affirmative response pattern")),
        }
    } else {
        if !options.nul {
            let _ = unsafe { select_environment_ctype() };
        }
        None
    };
    let mut context = Context { options, limits, environment: &environment, confirmation };
    match context.run(&prefix) {
        Ok(different) => i32::from(different),
        Err(status) => i32::from(status),
    }
}

#[derive(Clone, Copy)]
struct Limits {
    command: usize,
    combined: usize,
}

impl Limits {
    fn fits(self, bytes: usize, arguments: usize) -> bool {
        bytes <= self.command && bytes + arguments * POINTER <= self.combined
    }
}

struct Context<'a> {
    options: Options<'a>,
    limits: Limits,
    environment: &'a [&'a [u8]],
    confirmation: Option<LocalizedConfirmation>,
}

impl Context<'_> {
    fn run(&mut self, prefix: &[&[u8]]) -> Result<bool, u8> {
        let mut reader = Input::new(locale_regex_case(), __dcpu_mb_cur_max() > 1);
        let mut argument = Vec::new();
        let mut batch = Vec::<Vec<u8>>::new();
        let mut failed = false;
        let mut consumed = false;
        let fixed: usize = prefix.iter().map(|arg| arg.len() + 1).sum();
        let prefix_fits = self.limits.fits(fixed, prefix.len());
        let mut bytes = fixed;
        let insert = matches!(self.options.group, Group::Insert(_));
        let mode = if self.options.nul {
            Mode::Null
        } else {
            match self.options.group {
                Group::Insert(_) => Mode::Insert,
                Group::Lines(_) => Mode::Lines,
                _ => Mode::Words,
            }
        };
        if !insert && !prefix_fits {
            return Err(failure(prefix[0], b"initial command line is too large"));
        }
        let token_limit = if insert { self.limits.combined } else { self.limits.combined.min(self.limits.command) };
        while reader.argument(&mut argument, token_limit, mode).map_err(|message| failure(b"", message))? {
            if !self.options.nul && self.options.eof.is_some_and(|eof| eof == argument) {
                reader.rewind_unread().map_err(|message| failure(b"", message))?;
                break;
            }
            consumed = true;
            if let Group::Insert(marker) = self.options.group {
                failed |= self.substitute(prefix, marker, &argument)?;
                continue;
            }
            let cost = argument.len() + 1;
            if !self.limits.fits(bytes + cost, prefix.len() + batch.len() + 1) {
                if self.options.exact || !self.limits.fits(fixed + cost, prefix.len() + 1) {
                    return Err(failure(prefix[0], b"command line is too large"));
                }
                failed |= self.flush(prefix, &mut batch)?;
                bytes = fixed;
            }
            batch.push(core::mem::take(&mut argument));
            bytes += cost;
            if matches!(self.options.group, Group::Arguments(max) | Group::Lines(max) if batch.len() == max) {
                failed |= self.flush(prefix, &mut batch)?;
                bytes = fixed;
            }
        }
        failed |= self.flush(prefix, &mut batch)?;
        if !consumed && !self.options.skip_empty {
            if !prefix_fits {
                return Err(failure(prefix[0], b"initial command line is too large"));
            }
            failed |= self.invoke(prefix)?;
        }
        Ok(failed)
    }

    fn flush(&mut self, prefix: &[&[u8]], batch: &mut Vec<Vec<u8>>) -> Result<bool, u8> {
        if batch.is_empty() {
            return Ok(false);
        }
        let args: Vec<_> = prefix.iter().copied().chain(batch.iter().map(Vec::as_slice)).collect();
        let result = self.invoke(&args);
        batch.clear();
        result
    }

    fn substitute(&mut self, prefix: &[&[u8]], marker: &[u8], argument: &[u8]) -> Result<bool, u8> {
        let mut expanded = Vec::new();
        let mut total = prefix[0].len() + 1;
        for &fixed in &prefix[1..] {
            let mut word = Vec::new();
            let mut rest = fixed;
            while let Some(index) = rest.windows(marker.len()).position(|part| part == marker) {
                word.extend_from_slice(&rest[..index]);
                word.extend_from_slice(argument);
                rest = &rest[index + marker.len()..];
                if !self.limits.fits(total + word.len() + 1, prefix.len()) {
                    return Err(failure(prefix[0], b"replacement is too large"));
                }
            }
            word.extend_from_slice(rest);
            total += word.len() + 1;
            if !self.limits.fits(total, prefix.len()) {
                return Err(failure(prefix[0], b"replacement is too large"));
            }
            expanded.push(word);
        }
        if !self.limits.fits(total, prefix.len()) {
            return Err(failure(prefix[0], b"replacement is too large"));
        }
        let args: Vec<_> = core::iter::once(prefix[0]).chain(expanded.iter().map(Vec::as_slice)).collect();
        self.invoke(&args)
    }

    fn invoke(&mut self, args: &[&[u8]]) -> Result<bool, u8> {
        let prompt = self.confirmation.is_some();
        if self.options.trace || prompt {
            trace(args, prompt).map_err(|_| failure(b"", b"cannot write trace"))?;
        }
        if let Some(confirmation) = &mut self.confirmation {
            let approved = open_input(b"/dev/tty", |fd| confirmation.read_from(fd))
                .map_err(|_| failure(b"/dev/tty", b"cannot read confirmation"))?;
            if !approved {
                return Ok(false);
            }
        }
        let path = self.environment.iter().find_map(|arg| arg.strip_prefix(b"PATH="));
        invoke(args, path, self.environment)
    }
}

fn trace(args: &[&[u8]], prompt: bool) -> Result<(), u32> {
    for (index, arg) in args.iter().enumerate() {
        if index != 0 {
            write_all(2, b" ")?;
        }
        if !arg.is_empty() && arg.iter().all(|byte| byte.is_ascii_alphanumeric() || b"/_.-".contains(byte)) {
            write_all(2, arg)?;
        } else {
            write_all(2, b"'")?;
            for (index, part) in arg.split(|&byte| byte == b'\'').enumerate() {
                if index != 0 {
                    write_all(2, b"'\\''")?;
                }
                write_all(2, part)?;
            }
            write_all(2, b"'")?;
        }
    }
    write_all(2, if prompt { b"?..." } else { b"\n" })
}

fn invoke(args: &[&[u8]], path: Option<&[u8]>, environment: &[&[u8]]) -> Result<bool, u8> {
    let command = args[0];
    let (reader, writer) = pipe2(O_CLOEXEC).map_err(|_| failure(command, b"cannot create status pipe"))?;
    let child = match fork() {
        Ok(0) => {
            let _ = close(reader);
            let result = open(b"/dev/null", O_RDONLY).and_then(|fd| {
                if fd != 0 {
                    dup2(fd, 0).and(close(fd))?;
                }
                execvp_iter(command, path, args.iter().copied(), environment.iter().copied())
            });
            let code = match result {
                Ok(never) => match never {},
                Err(ENOENT | ENOTDIR) => 127,
                Err(_) => 126,
            };
            let _ = write_all(writer, &[code]);
            exit(i32::from(code));
        }
        Ok(child) => child,
        Err(_) => {
            let _ = close(reader);
            let _ = close(writer);
            return Err(failure(command, b"cannot create process"));
        }
    };
    let _ = close(writer);
    let reported = loop {
        match read_byte(reader) {
            Err(EINTR) => continue,
            result => break result,
        }
    };
    let _ = close(reader);
    let status = loop {
        match waitpid(child, 0) {
            Ok((_, status)) => break status,
            Err(EINTR) => continue,
            Err(_) => return Err(failure(command, b"cannot wait for process")),
        }
    };
    match reported.map_err(|_| failure(command, b"cannot read exec status"))? {
        Some(code) => {
            diagnostic(NAME, command, if code == 127 { b"not found" } else { b"cannot execute" });
            return Err(code);
        }
        None => (),
    }
    if status & 0x7f != 0 {
        return Err(failure(command, b"terminated by a signal"));
    }
    if status >> 8 == 255 {
        return Err(failure(command, b"exited with status 255"));
    }
    Ok(status != 0)
}

fn failure(path: &[u8], message: &[u8]) -> u8 {
    diagnostic(NAME, path, message);
    1
}
