#![no_std]
#![no_main]

use dcpu32_guest::{dev, entry, Args};

entry!(run);

fn run(_: &Args<'_>) {
    // Request the cursor position. The reply travels back through the UART
    // and the supervisor, exactly like a physical keypress.
    dev::write(b"\x1b[2J\x1b[H\x1b[6n").unwrap();
    for expected in b"\x1b[1;1R" {
        if dev::read_byte().unwrap() != *expected {
            dev::write(b"Unexpected cursor report\r\n").unwrap();
            return;
        }
    }

    dev::write(b"\x1b[1mDCPU-32 serial console\x1b[0m\r\n\x1b(0qqqqqqqqqqqqqqqqqqqqqq\x1b(B\r\n")
        .unwrap();
    dev::write(b"Type a line. Ctrl-D ends the session.\r\n\r\n> \x1b[?7h").unwrap();
    let mut length: usize = 0;
    loop {
        let byte = dev::read_byte().unwrap();
        match byte {
            4 => {
                dev::write(b"\r\n").unwrap();
                return;
            }
            13 => {
                dev::write(b"\r\n> ").unwrap();
                length = 0;
            }
            8 | 127 if length > 0 => {
                dev::write(b"\x08 \x08").unwrap();
                length -= 1;
            }
            32..=126 | 160..=255 => {
                dev::write(&[byte]).unwrap();
                length += 1;
            }
            _ => {}
        }
    }
}
