#![no_std]
#![no_main]

extern crate alloc;

#[path = "ed/editor.rs"]
mod editor;
#[path = "ed/shell.rs"]
mod shell;

use alloc::vec::Vec;
use dcpu32_programs::{
    io::{diagnostic, read_byte, write_all},
    startup::Startup,
};
use dcpu32_user::{ENOENT, EINTR, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY, close, isatty, open, open_mode, read, tcflush, termios::TCIFLUSH};
use editor::{Editor, Io, Result, ShellIo};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

struct GuestIo<'a> {
    environment: Vec<&'a [u8]>,
}

impl Io for GuestIo<'_> {
    fn line(&mut self) -> Result<Option<Vec<u8>>> {
        let mut line = Vec::new();
        loop {
            match read_byte(0) {
                Ok(Some(b'\n')) => return Ok(Some(line)),
                Ok(Some(byte)) => line.push(byte),
                Ok(None) => return Ok((!line.is_empty()).then_some(line)),
                Err(EINTR) => continue,
                Err(_) => return Err("cannot read command"),
            }
        }
    }

    fn output(&mut self, bytes: &[u8]) -> Result<()> {
        write_all(1, bytes).map_err(|_| "cannot write standard output")
    }

    fn load(&mut self, path: &[u8]) -> Result<Option<Vec<u8>>> {
        let fd = match open(path, O_RDONLY) {
            Ok(fd) => fd,
            Err(ENOENT) => return Ok(None),
            Err(_) => return Err("cannot open file"),
        };
        let result = read_contents(fd).map(Some);
        let closed = close(fd).map_err(|_| "cannot close file");
        result.and_then(|data| closed.map(|()| data))
    }

    fn shell(&mut self, command: &[u8], mode: ShellIo<'_>) -> Result<Vec<u8>> {
        shell::run(command, mode, &self.environment)
    }

    fn recover_input(&mut self) -> bool {
        if isatty(0) == Ok(true) {
            let _ = tcflush(0, TCIFLUSH);
            true
        } else {
            false
        }
    }

    fn save(&mut self, path: &[u8], bytes: &[u8]) -> Result<()> {
        let fd = open_mode(path, O_WRONLY | O_CREAT | O_TRUNC, 0o666)
            .map_err(|_| "cannot open output file")?;
        let result = write_all(fd, bytes).map_err(|_| "cannot write file");
        let closed = close(fd).map_err(|_| "cannot close file");
        result.and(closed)
    }
}

fn read_contents(fd: i32) -> Result<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(data),
            Ok(count) => {
                data.try_reserve(count).map_err(|_| "cannot allocate input buffer")?;
                data.extend_from_slice(&buffer[..count]);
            }
            Err(EINTR) => continue,
            Err(_) => return Err("cannot read file"),
        }
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut silent = false;
    let mut prompt = None;
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" {
            break;
        }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b's' => silent = true,
                b'p' => {
                    prompt = if rest.is_empty() { args.next() } else { Some(rest) };
                    if prompt.is_none() {
                        return usage();
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let file = args.next();
    if args.next().is_some() {
        return usage();
    }
    let mut io = GuestIo { environment: start.environment().collect() };
    Editor::new(silent, prompt).run(&mut io, file)
}

fn usage() -> i32 {
    diagnostic(b"ed", b"", b"usage: ed [-p prompt] [-s] [file]");
    2
}
