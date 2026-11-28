#![no_std]
#![no_main]

use dcpu32_user::write;

dcpu32_user::entry!(run);

fn run() -> i32 {
    let ready = b"probe: ready\n";
    if write(1, ready) != Ok(ready.len()) {
        return 1;
    }
    // Only the console server has this mapping. It must fault here in U.
    unsafe { (0xffff_2004 as *mut u32).write_volatile(u32::from(b'!')) };
    let _ = write(2, b"UART accessible\n");
    2
}
