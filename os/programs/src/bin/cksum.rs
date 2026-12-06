#![no_std]
#![no_main]

use dcpu32_programs::{
    io::{diagnostic, input, number, write_all},
    startup::Startup,
};
use dcpu32_user::{EOVERFLOW, read};

dcpu32_programs::entry!(run; allocator);

const TABLE: [u32; 256] = crc_table();

const fn crc_table() -> [u32; 256] {
    let mut table = [0; 256];
    let mut index = 0;
    while index < table.len() {
        let mut crc = (index as u32) << 24;
        let mut bit = 0;
        while bit < 8 {
            let polynomial = if crc & 0x8000_0000 != 0 { 0x04c1_1db7 } else { 0 };
            crc = (crc << 1) ^ polynomial;
            bit += 1;
        }
        table[index] = crc;
        index += 1;
    }
    table
}

fn update(crc: u32, byte: u8) -> u32 {
    (crc << 8) ^ TABLE[((crc >> 24) as u8 ^ byte) as usize]
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    if args.peek() == Some(&b"--".as_slice()) {
        args.next();
    } else if args.peek().is_some_and(|arg| arg.len() > 1 && arg[0] == b'-') {
        diagnostic(b"cksum", b"", b"usage: cksum [file...]");
        return 2;
    }
    if args.peek().is_none() {
        return i32::from(!report(b"-"));
    }
    let mut failed = false;
    for path in args {
        failed |= !report(path);
    }
    i32::from(failed)
}

fn report(path: &[u8]) -> bool {
    let result = input(path, |fd| {
        let mut buffer = [0; 4096];
        let mut crc = 0;
        let mut size = 0u64;
        loop {
            let count = read(fd, &mut buffer)?;
            if count == 0 {
                break;
            }
            size = size.checked_add(count as u64).ok_or(EOVERFLOW)?;
            crc = buffer[..count].iter().copied().fold(crc, update);
        }
        // POSIX appends the shortest little-endian representation of the length.
        let mut remaining = size;
        while remaining != 0 {
            crc = update(crc, remaining as u8);
            remaining >>= 8;
        }
        Ok((!crc, size))
    });
    let (crc, size) = match result {
        Ok(value) => value,
        Err(_) => {
            diagnostic(b"cksum", path, b"cannot read input");
            return false;
        }
    };
    if write_result(crc, size, path).is_err() {
        diagnostic(b"cksum", b"", b"cannot write stdout");
        return false;
    }
    true
}

fn write_result(crc: u32, size: u64, path: &[u8]) -> Result<(), u32> {
    let mut crc_digits = [0; 20];
    let mut size_digits = [0; 20];
    write_all(1, number(u64::from(crc), &mut crc_digits))?;
    write_all(1, b" ")?;
    write_all(1, number(size, &mut size_digits))?;
    if path != b"-" {
        write_all(1, b" ")?;
        write_all(1, path)?;
    }
    write_all(1, b"\n")
}
