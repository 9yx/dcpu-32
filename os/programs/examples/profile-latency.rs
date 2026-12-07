#![no_std]
#![no_main]

use dcpu32_programs::startup::Startup;
use dcpu32_user::{close, exit, fork, pipe, read, time::{nanosleep, Timespec}, waitpid, write};

dcpu32_programs::entry!(run);

#[no_mangle]
#[inline(never)]
pub extern "C" fn profile_latency_read(fd: i32) -> i32 {
    let mut byte = [0];
    i32::from(read(fd, &mut byte) != Ok(1) || byte != *b"!")
}

fn run(start: &Startup<'_>) -> i32 {
    if let Some(mode) = start.operands().next() {
        let delay = match mode { b"linger" => 850_000_000, b"delay" => 100_000_000, _ => return 2 };
        return i32::from(nanosleep(Timespec::new(0, delay), None).is_err());
    }
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(reader).unwrap();
        nanosleep(Timespec::new(0, 125_000_000), None).unwrap();
        exit(i32::from(write(writer, b"!") != Ok(1)));
    }
    close(writer).unwrap();
    let failed = profile_latency_read(reader);
    close(reader).unwrap();
    if waitpid(child, 0) != Ok((child, 0)) { return 1; }
    // A native sleep exercises the non-IPC blocked time independently.
    nanosleep(Timespec::new(0, 75_000_000), None).unwrap();
    failed
}
