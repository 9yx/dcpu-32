#![no_std]
#![no_main]

extern crate alloc;

#[path = "dd/characters.rs"]
mod characters;
#[path = "dd/encoding.rs"]
mod encoding;
#[path = "dd/options.rs"]
mod options;
#[path = "dd/records.rs"]
mod records;
#[path = "dd/statistics.rs"]
mod statistics;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{
    close, fstat, ftruncate, lseek, open_mode, read, write, stat::{S_IFMT, S_IFREG},
    EBADF, EINTR, EIO, ENOMEM, ESPIPE, O_CREAT, O_RDONLY, O_TRUNC, O_WRONLY,
    SEEK_CUR, SEEK_SET,
};
use options::{Options, Skip};
use records::Records;
use statistics::Statistics;

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"dd";
type Failure<'a> = (&'a [u8], &'static [u8]);

fn run(start: &Startup<'_>) -> i32 {
    let options = match Options::parse(start.operands()) {
        Ok(options) => options,
        Err(arg) => {
            diagnostic(NAME, arg, b"invalid operand");
            return 1;
        }
    };
    if statistics::install_interrupt_handler().is_err() {
        diagnostic(NAME, b"", b"cannot handle SIGINT");
        return 1;
    }
    let mut stats = Statistics::default();
    let result = transfer(&options, &mut stats);
    if let Err((object, message)) = result {
        diagnostic(NAME, object, message);
    }
    stats.report();
    i32::from(result.is_err())
}

fn transfer<'a>(options: &Options<'a>, stats: &mut Statistics) -> Result<(), Failure<'a>> {
    let mut input = buffer(options.ibs).map_err(|_| (b"ibs".as_slice(), b"cannot allocate input block".as_slice()))?;
    let mut output = Output::new(options.obs, options.direct)
        .map_err(|_| (b"obs".as_slice(), b"cannot allocate output block".as_slice()))?;
    let source = options.input.unwrap_or(b"stdin");
    let destination = options.output.unwrap_or(b"stdout");
    let input_fd = Descriptor::open(options.input, 0, O_RDONLY).map_err(|_| failure(source, b"cannot open input"))?;
    let truncate = options.output.is_some() && !options.notrunc;
    let flags = O_WRONLY | O_CREAT | if truncate && options.seek.is_none() { O_TRUNC } else { 0 };
    let output_fd = Descriptor::open(options.output, 1, flags)
        .map_err(|_| failure(destination, b"cannot open output"))?;
    output.fd = output_fd.fd;
    if let Some(position) = options.seek {
        position_output(output.fd, position, truncate)
            .map_err(|_| failure(destination, b"cannot position output"))?;
    }
    skip_input(input_fd.fd, &mut input, &options.skip, options.fullblock)
        .map_err(|_| failure(source, b"cannot skip input blocks"))?;
    copy(input_fd.fd, &mut input, &mut output, options, stats)?;
    output_fd.finish().map_err(|_| failure(destination, b"cannot close output"))?;
    input_fd.finish().map_err(|_| failure(source, b"cannot close input"))
}

fn copy<'a>(
    fd: i32, input: &mut [u8], output: &mut Output, options: &Options<'a>, stats: &mut Statistics,
) -> Result<(), Failure<'a>> {
    let source = options.input.unwrap_or(b"stdin");
    let destination = options.output.unwrap_or(b"stdout");
    let write_error = failure(destination, b"cannot write output");
    let mut input_error = None;
    let mut records = Records::new(options);
    let fixed_text = options.record == Some(options::RecordMode::Block) && options.encoding.is_none();
    let mut characters = characters::Conversion::new(options.case, fixed_text);
    let mut remaining = options.count;
    while remaining != Some(0) {
        let (mut length, error) = read_block(fd, input, options.fullblock);
        if length == 0 && error.is_none() {
            break;
        }
        if let Some(remaining) = &mut remaining {
            *remaining -= 1;
        }
        if let Some(errno) = error {
            if !options.noerror || errno == EBADF {
                input_error = Some(failure(source, b"cannot read input"));
                break;
            }
            diagnostic(NAME, source, b"cannot read input");
            stats.report();
            let missing = input.len() - length;
            if lseek(fd, missing as i64, SEEK_CUR).is_err() {
                input_error = Some(failure(source, b"cannot skip unreadable block"));
                break;
            }
            if !options.sync {
                continue;
            }
        }
        stats.input(length == input.len());
        if options.sync {
            input[length..].fill(records.padding());
            length = input.len();
        }
        let bytes = &mut input[..length];
        if options.swab {
            for pair in bytes.chunks_exact_mut(2) {
                pair.swap(0, 1);
            }
        }
        if options.direct {
            output.write(bytes, stats).map_err(|_| write_error)?;
        } else {
            records.push(bytes, characters.as_mut(), &mut |part| output.append(part, stats))
                .map_err(|_| write_error)?;
            stats.truncated(records.truncated);
        }
    }
    records.finish(characters.as_mut(), &mut |part| output.append(part, stats)).map_err(|_| write_error)?;
    stats.truncated(records.truncated);
    output.flush(stats).map_err(|_| write_error)?;
    input_error.map_or(Ok(()), Err)
}

fn failure<'a>(object: &'a [u8], message: &'static [u8]) -> Failure<'a> {
    (object, message)
}

fn skip_input(fd: i32, buffer: &mut [u8], skip: &Skip, fullblock: bool) -> Result<(), u32> {
    if skip.blocks == 0 {
        return Ok(());
    }
    match lseek(fd, skip.offset, SEEK_CUR) {
        Ok(_) => return Ok(()),
        Err(ESPIPE) => (),
        Err(error) => return Err(error),
    }
    for _ in 0..skip.blocks {
        match read_block(fd, buffer, fullblock) {
            (_, Some(error)) => return Err(error),
            (0, None) => break,
            (_, None) => (),
        }
    }
    Ok(())
}

fn position_output(fd: i32, position: i64, truncate: bool) -> Result<(), u32> {
    match lseek(fd, position, SEEK_SET) {
        Ok(_) => {
            if truncate && fstat(fd)?.st_mode & S_IFMT == S_IFREG {
                ftruncate(fd, position)?;
            }
        }
        Err(ESPIPE) => {
            // Read from a bidirectional descriptor when possible, then fill the gap.
            let mut left = position as u64;
            let mut buffer = [0; 512];
            while left != 0 {
                let size = left.min(buffer.len() as u64) as usize;
                match read(fd, &mut buffer[..size]) {
                    Ok(0) | Err(EBADF) => break,
                    Ok(count) => left -= count as u64,
                    Err(EINTR) => (),
                    Err(error) => return Err(error),
                }
            }
            buffer.fill(0);
            while left != 0 {
                let size = left.min(buffer.len() as u64) as usize;
                write_all(fd, &buffer[..size])?;
                left -= size as u64;
            }
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

fn read_block(fd: i32, block: &mut [u8], fullblock: bool) -> (usize, Option<u32>) {
    let mut used = 0;
    while used < block.len() {
        match read(fd, &mut block[used..]) {
            Ok(0) => break,
            Ok(count) => {
                used += count;
                if !fullblock {
                    break;
                }
            }
            Err(EINTR) => (),
            Err(error) => return (used, Some(error)),
        }
    }
    (used, None)
}

fn buffer(length: usize) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(length).map_err(|_| ENOMEM)?;
    bytes.resize(length, 0);
    Ok(bytes)
}

struct Descriptor {
    fd: i32,
    owned: bool,
}

impl Descriptor {
    fn open(path: Option<&[u8]>, inherited: i32, flags: u32) -> Result<Self, u32> {
        let fd = match path {
            Some(path) => open_mode(path, flags, 0o666)?,
            None => inherited,
        };
        Ok(Self { fd, owned: path.is_some() })
    }

    fn finish(mut self) -> Result<(), u32> {
        if core::mem::take(&mut self.owned) { close(self.fd) } else { Ok(()) }
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        if self.owned {
            let _ = close(self.fd);
        }
    }
}

struct Output {
    fd: i32,
    size: usize,
    block: Vec<u8>,
    used: usize,
}

impl Output {
    fn new(size: usize, direct: bool) -> Result<Self, u32> {
        Ok(Self { fd: 1, size, block: buffer(if direct { 0 } else { size })?, used: 0 })
    }

    fn append(&mut self, mut bytes: &[u8], stats: &mut Statistics) -> Result<(), u32> {
        while !bytes.is_empty() {
            if self.used == 0 && bytes.len() >= self.size {
                let (block, rest) = bytes.split_at(self.size);
                self.write(block, stats)?;
                bytes = rest;
            } else {
                let size = bytes.len().min(self.size - self.used);
                self.block[self.used..self.used + size].copy_from_slice(&bytes[..size]);
                self.used += size;
                bytes = &bytes[size..];
                if self.used == self.size {
                    self.flush(stats)?;
                }
            }
        }
        Ok(())
    }

    fn write(&self, bytes: &[u8], stats: &mut Statistics) -> Result<(), u32> {
        let mut remaining = bytes;
        while !remaining.is_empty() {
            let error = match write(self.fd, remaining) {
                Ok(0) => EIO,
                Ok(count) => {
                    remaining = &remaining[count..];
                    continue;
                }
                Err(EINTR) => continue,
                Err(error) => error,
            };
            if remaining.len() < bytes.len() {
                stats.output(false);
            }
            return Err(error);
        }
        stats.output(bytes.len() == self.size);
        Ok(())
    }

    fn flush(&mut self, stats: &mut Statistics) -> Result<(), u32> {
        if self.used != 0 {
            self.write(&self.block[..self.used], stats)?;
            self.used = 0;
        }
        Ok(())
    }
}
