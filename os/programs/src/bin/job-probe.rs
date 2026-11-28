#![no_std]
#![no_main]

use dcpu32_programs::{io::{number, write_all}, startup::Startup};
use dcpu32_user::{getpgid, getpgrp, getppid, tcgetpgrp};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let group = getpgrp().unwrap();
    assert_ne!(getpgid(getppid().unwrap()), Ok(group));
    assert_eq!(tcgetpgrp(2), Ok(group));
    if let Some(status) = start.operands().next() {
        write_all(2, b"status=").unwrap();
        write_all(2, status).unwrap();
        write_all(2, b"\n").unwrap();
        return 0;
    }

    let mut line = *b"G=      ";
    let mut digits = [0; 20];
    let value = number(group as u64, &mut digits);
    let end = 2 + value.len();
    line[2..end].copy_from_slice(value);
    line[end] = b'\n';
    write_all(2, &line[..=end]).unwrap();
    loop {
        core::hint::spin_loop();
    }
}
