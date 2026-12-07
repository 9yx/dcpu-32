//! Terminal alerts and delays over the existing terminfo output and POSIX clock.

use core::ffi::c_int;

use super::{status, termattrs::terminal, Delay, Output, Terminal, OK};

unsafe fn alert(preferred: &[u8], fallback: &[u8]) -> c_int {
    if let Some(terminal) = unsafe { terminal() } {
        let capability = |code| terminal.capability(code).filter(|bytes| !bytes.is_empty());
        if let Some(sequence) = capability(preferred).or_else(|| capability(fallback)) {
            let mut output = Output::new(terminal);
            let _ = output.capability(sequence, 1).and_then(|_| output.flush());
        }
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn beep() -> c_int {
    unsafe { alert(b"bel", b"flash") }
}

#[no_mangle]
pub unsafe extern "C" fn flash() -> c_int {
    unsafe { alert(b"flash", b"bel") }
}

#[no_mangle]
pub extern "C" fn napms(ms: c_int) -> c_int {
    if ms > 0 {
        let _ = Delay::sleep(ms as u64 * 1000);
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn delay_output(ms: c_int) -> c_int {
    if ms <= 0 {
        return OK;
    }
    let fd = unsafe { terminal() }.map_or(1, Terminal::output_fd);
    status(crate::tcdrain(fd).and_then(|_| Delay::sleep(ms as u64 * 1000)).is_ok())
}
