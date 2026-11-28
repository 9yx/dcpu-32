#![no_std]
#![no_main]

use dcpu32_guest::{dev, Args};

dcpu32_guest::entry!(hello);

// These values model writable program settings and counters. Volatile access
// keeps the sample's .data and zero-initialized .bss observable at runtime.
static mut SEPARATOR: u8 = b' ';
static mut ARGUMENTS_WRITTEN: u32 = 0;

fn identity(b: u8) -> u8 {
    b
}
fn uppercase(b: u8) -> u8 {
    b.to_ascii_uppercase()
}

static FORMAT: [fn(u8) -> u8; 2] = [identity, uppercase];

#[inline(never)]
fn emit_chunk(bytes: &[u8]) {
    if dev::write(bytes).is_err() {
        dev::halt();
    }
}

#[inline(never)]
fn emit_argument(arg: &[u8], convert: fn(u8) -> u8) {
    let mut buffer = [0; 16];
    for chunk in arg.chunks(buffer.len()) {
        for (dest, &src) in buffer.iter_mut().zip(chunk) {
            *dest = convert(src);
        }
        emit_chunk(&buffer[..chunk.len()]);
    }
}

fn hello(args: &Args<'_>) {
    let upper = args.get(1) == Some(&b"--upper"[..]);
    let start = if upper { 2 } else { 1 };
    // Reading the selected pointer exercises relocations and indirect calls.
    let convert = unsafe { core::ptr::read_volatile(&FORMAT[upper as usize]) };
    emit_chunk(b"hello");
    for arg in args.iter().skip(start) {
        let count = core::ptr::addr_of_mut!(ARGUMENTS_WRITTEN);
        let sep = core::ptr::addr_of!(SEPARATOR);
        // Single-threaded guest; the first byte depends on a zeroed BSS.
        let seen = unsafe { count.read_volatile() };
        if seen == 0 {
            emit_chunk(b":");
        }
        emit_chunk(&[unsafe { sep.read_volatile() }]);
        emit_argument(arg, convert);
        unsafe {
            count.write_volatile(seen + 1);
        }
    }
    if unsafe { core::ptr::addr_of!(ARGUMENTS_WRITTEN).read_volatile() } == 0 {
        emit_chunk(b":");
    }
    emit_chunk(b"\n");
}
