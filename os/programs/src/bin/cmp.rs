#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, input_pair, number, write_all},
    startup::Startup,
};
use dcpu32_user::{EOVERFLOW, ESPIPE, SEEK_CUR, lseek, read};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"cmp";
const BUFFER: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    First,
    List,
    Silent,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut mode = Mode::First;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            mode = match option {
                b'l' if mode != Mode::Silent => Mode::List,
                b's' if mode != Mode::List => Mode::Silent,
                _ => return usage(),
            };
        }
    }
    let (Some(left), Some(right), None) = (args.next(), args.next(), args.next()) else {
        return usage();
    };
    match input_pair(left, right, |l, r| compare([l, r], [left, right], mode)) {
        Ok(different) => i32::from(different),
        Err(_) => {
            if mode != Mode::Silent {
                diagnostic(NAME, b"", b"cannot compare inputs");
            }
            2
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: cmp [-l|-s] file1 file2");
    2
}

struct Block {
    bytes: [u8; BUFFER],
    from: usize,
    end: usize,
}

impl Block {
    const fn new() -> Self {
        Self { bytes: [0; BUFFER], from: 0, end: 0 }
    }

    fn available(&mut self, fd: i32) -> Result<&[u8], u32> {
        if self.from == self.end {
            self.end = read(fd, &mut self.bytes)?;
            self.from = 0;
        }
        Ok(&self.bytes[self.from..self.end])
    }

    fn rewind_uncompared(&self, fd: i32, consumed: usize) -> Result<(), u32> {
        let unread = self.end - self.from - consumed;
        if unread != 0 {
            match lseek(fd, -(unread as i64), SEEK_CUR) {
                Ok(_) | Err(ESPIPE) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

fn compare(fds: [i32; 2], names: [&[u8]; 2], mode: Mode) -> Result<bool, u32> {
    let [mut left, mut right] = [Block::new(), Block::new()];
    let mut offset = 0u64;
    let mut line = 1u64;
    let mut different = false;
    loop {
        let a = left.available(fds[0])?;
        let b = right.available(fds[1])?;
        let length = a.len().min(b.len());
        if length == 0 {
            if a.is_empty() == b.is_empty() {
                return Ok(different);
            }
            let shorter = usize::from(!a.is_empty());
            left.rewind_uncompared(fds[0], 0)?;
            right.rewind_uncompared(fds[1], 0)?;
            if mode != Mode::Silent {
                write_all(2, b"cmp: EOF on ")?;
                write_all(2, names[shorter])?;
                write_all(2, b"\n")?;
            }
            return Ok(true);
        }

        let end = offset.checked_add(length as u64).ok_or(EOVERFLOW)?;
        let (a, b) = (&a[..length], &b[..length]);
        if a != b {
            match mode {
                Mode::First | Mode::Silent => {
                    if let Some(index) = a.iter().zip(b).position(|(a, b)| a != b) {
                        if mode == Mode::First {
                            line = add_lines(line, &a[..index])?;
                        }
                        left.rewind_uncompared(fds[0], index + 1)?;
                        right.rewind_uncompared(fds[1], index + 1)?;
                        if mode == Mode::First {
                            first_difference(names, offset + index as u64 + 1, line)?;
                        }
                        return Ok(true);
                    }
                }
                Mode::List => {
                    for (index, (&a, &b)) in a.iter().zip(b).enumerate() {
                        if a != b {
                            list_difference(offset + index as u64 + 1, a, b)?;
                        }
                    }
                    different = true;
                }
            }
        }
        if mode == Mode::First {
            line = add_lines(line, a)?;
        }
        offset = end;
        left.from += length;
        right.from += length;
    }
}

fn add_lines(line: u64, bytes: &[u8]) -> Result<u64, u32> {
    let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count();
    line.checked_add(newlines as u64).ok_or(EOVERFLOW)
}

fn first_difference(names: [&[u8]; 2], offset: u64, line: u64) -> Result<(), u32> {
    let mut digits = [0; 20];
    write_all(1, names[0])?;
    write_all(1, b" ")?;
    write_all(1, names[1])?;
    write_all(1, b" differ: char ")?;
    write_all(1, number(offset, &mut digits))?;
    write_all(1, b", line ")?;
    write_all(1, number(line, &mut digits))?;
    write_all(1, b"\n")
}

fn list_difference(offset: u64, a: u8, b: u8) -> Result<(), u32> {
    let mut digits = [0; 20];
    let mut row = [0; 29];
    let number = number(offset, &mut digits);
    row[..number.len()].copy_from_slice(number);
    let mut length = number.len();
    for byte in [a, b] {
        row[length] = b' ';
        length += 1;
        if byte >= 64 {
            row[length] = b'0' + (byte >> 6);
            length += 1;
        }
        if byte >= 8 {
            row[length] = b'0' + ((byte >> 3) & 7);
            length += 1;
        }
        row[length] = b'0' + (byte & 7);
        length += 1;
    }
    row[length] = b'\n';
    write_all(1, &row[..length + 1])
}
