#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/escaped_line.rs"]
mod escaped_line;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "sed/execute.rs"]
mod execute;
#[path = "sed/script.rs"]
mod script;

use alloc::vec::Vec;
use core::mem;
use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};
use dcpu32_user::{
    EINTR, EINVAL, O_CLOEXEC, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, close, open, open_mode, read,
    ffi::{LC_COLLATE, ctype_codeset, locale_name_from_environment, locale_regex_case,
        named_collation, select_environment_ctype},
};
use execute::Io;
use lines::{BufferedOutput, LineReader};
use script::{extend, push};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"sed";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut silent = false;
    let mut extended = false;
    let mut source = Vec::new();
    let mut provided = false;
    let mut previous_expression = false;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => silent = true,
                b'E' => extended = true,
                b'e' | b'f' => {
                    let expression = if rest.is_empty() { args.next() } else { Some(rest) };
                    let Some(expression) = expression else { return usage() };
                    if previous_expression && push(&mut source, b'\n').is_err() {
                        return report(b"", b"cannot allocate script");
                    }
                    let result = if flag == b'e' {
                        extend(&mut source, expression)
                    } else {
                        input(expression, |fd| read_script(fd, &mut source))
                    };
                    if result.is_err() {
                        return report(if flag == b'f' { expression } else { b"" }, b"cannot load script");
                    }
                    provided = true;
                    previous_expression = flag == b'e';
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if !provided {
        let Some(expression) = args.next() else { return usage() };
        if extend(&mut source, expression).is_err() {
            return report(b"", b"cannot allocate script");
        }
    }
    let _ = unsafe { select_environment_ctype() };
    let collation = locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
        .and_then(|name| named_collation(name).ok())
        .and_then(|profile| profile.pattern_record());
    let codeset = ctype_codeset();
    let program = match script::compile(&source, extended, locale_regex_case(), collation, codeset) {
        Ok(program) => program,
        Err(EINVAL) => return report(b"", b"invalid editing script"),
        Err(_) => return report(b"", b"cannot compile editing script"),
    };
    let first = args.next().unwrap_or(b"-");
    let mut io = GuestIo::new(core::iter::once(first).chain(args));
    for path in &program.outputs {
        if io.add_output(path).is_err() {
            return report(path, b"cannot open script output file");
        }
    }
    let result = execute::run(&program, silent || source.starts_with(b"#n"), codeset, &mut io);
    if result.and(io.finish(result.is_ok())).is_err() {
        let message = if result == Err(EINVAL) { b"invalid editing operation".as_slice() }
            else { b"cannot read input or write output" };
        return report(b"", message);
    }
    0
}

fn read_script(fd: i32, script: &mut Vec<u8>) -> Result<(), u32> {
    let mut block = [0; 4096];
    loop {
        match read(fd, &mut block) {
            Ok(0) => return Ok(()),
            Ok(count) => extend(script, &block[..count])?,
            Err(EINTR) => continue,
            Err(error) => return Err(error),
        }
    }
}

fn usage() -> i32 {
    report(b"", b"usage: sed [-En] [-e script] [-f script_file] [script] [file...]")
}

fn report(object: &[u8], message: &[u8]) -> i32 {
    diagnostic(NAME, object, message);
    1
}

struct GuestIo<I> {
    paths: I,
    input: Option<(i32, bool)>,
    reader: LineReader,
    lookahead_bytes: Option<usize>,
    exhausted: bool,
    lookahead: Vec<u8>,
    stdout: BufferedOutput,
    outputs: Vec<i32>,
}

impl<I> GuestIo<I> {
    fn new(paths: I) -> Self {
        Self {
            paths, input: None, reader: LineReader::new(), lookahead: Vec::new(),
            lookahead_bytes: None, exhausted: false, stdout: BufferedOutput::new(1),
            outputs: Vec::new(),
        }
    }

    fn add_output(&mut self, path: &[u8]) -> Result<(), u32> {
        let fd = open_mode(path, O_WRONLY | O_CLOEXEC | O_CREAT | O_TRUNC, 0o666)?;
        let result = push(&mut self.outputs, fd);
        if result.is_err() {
            let _ = close(fd);
        }
        result
    }

    fn finish(&mut self, preserve_input: bool) -> Result<(), u32> {
        let mut result = self.stdout.flush();
        if let Some((fd, owned)) = self.input.take() {
            if owned {
                result = result.and(close(fd));
            } else if preserve_input {
                result = result.and(self.reader.rewind_unread(fd, self.lookahead_bytes.unwrap_or(0)));
            }
        }
        for fd in self.outputs.drain(..) {
            result = result.and(close(fd));
        }
        result
    }
}

impl<'a, I: Iterator<Item = &'a [u8]>> GuestIo<I> {
    /// Return the number of input bytes consumed, including a terminating newline.
    fn read_line(&mut self, line: &mut Vec<u8>) -> Result<Option<usize>, u32> {
        line.clear();
        loop {
            let (fd, owned) = match self.input {
                Some(input) => input,
                None => {
                    let Some(path) = self.paths.next() else { return Ok(None) };
                    let owned = path != b"-";
                    let fd = if owned { open(path, O_RDONLY | O_CLOEXEC)? } else { 0 };
                    self.input = Some((fd, owned));
                    self.reader = LineReader::new();
                    (fd, owned)
                }
            };
            if let Some((bytes, terminated)) = self.reader.next_record(fd)? {
                extend(line, bytes)?;
                return Ok(Some(bytes.len() + usize::from(terminated)));
            }
            self.input = None;
            if owned {
                close(fd)?;
            }
        }
    }
}

impl<'a, I: Iterator<Item = &'a [u8]>> Io for GuestIo<I> {
    fn next(&mut self, line: &mut Vec<u8>) -> Result<bool, u32> {
        if self.lookahead_bytes.take().is_some() {
            mem::swap(line, &mut self.lookahead);
            Ok(true)
        } else if self.exhausted {
            Ok(false)
        } else {
            self.read_line(line).map(|record| record.is_some())
        }
    }

    fn last(&mut self) -> Result<bool, u32> {
        if self.lookahead_bytes.is_none() && !self.exhausted {
            let mut line = mem::take(&mut self.lookahead);
            let result = self.read_line(&mut line);
            self.lookahead = line;
            self.lookahead_bytes = result?;
            self.exhausted = self.lookahead_bytes.is_none();
        }
        Ok(self.exhausted)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), u32> {
        self.stdout.append(bytes)
    }

    fn write_file(&mut self, index: usize, bytes: &[u8]) -> Result<(), u32> {
        let fd = self.outputs[index];
        write_all(fd, bytes)?;
        write_all(fd, b"\n")
    }

    fn read_file(&mut self, path: &[u8]) -> Result<(), u32> {
        let Ok(fd) = open(path, O_RDONLY | O_CLOEXEC) else { return Ok(()) };
        let mut block = [0; 4096];
        let result = loop {
            match read(fd, &mut block) {
                Ok(0) => break Ok(()),
                Ok(count) => {
                    if let Err(error) = self.write(&block[..count]) {
                        break Err(error);
                    }
                }
                Err(EINTR) => continue,
                Err(_) => break Ok(()),
            }
        };
        let _ = close(fd);
        result
    }
}
