//! C ABI and POSIX output destinations for formatted diagnostics.
use super::stdio;
use crate::{fmtmsg::{format, selection, valid_label, ALL}, O_CLOEXEC, O_NOCTTY, O_WRONLY};
use core::ffi::{c_char, c_int, c_long, CStr};

const MM_PRINT: c_long = 0x100;
const MM_CONSOLE: c_long = 0x200;
const MM_OK: c_int = 0;
const MM_NOTOK: c_int = -1;
const MM_NOMSG: c_int = 1;
const MM_NOCON: c_int = 4;
const SEVERITIES: [Option<&[u8]>; 5] = [None, Some(b"HALT"), Some(b"ERROR"), Some(b"WARNING"), Some(b"INFO")];

unsafe fn component<'a>(address: *const c_char) -> Option<&'a [u8]> {
    (!address.is_null()).then(|| unsafe { CStr::from_ptr(address) }.to_bytes())
}

fn console_message(mut parts: [&[u8]; 11]) -> bool {
    let path = crate::protocol::terminal_path(crate::terminal::TerminalDevice::SystemConsole);
    let Ok(fd) = crate::client::open_internal(path.to_bytes(), O_WRONLY | O_CLOEXEC | O_NOCTTY) else { return false; };
    let mut first = 0;
    let complete = loop {
        if parts[first..].iter().all(|part| part.is_empty()) {
            break true;
        }
        let Ok(mut written) = crate::uio::writev(fd, &parts[first..]) else { break false; };
        if written == 0 { break false; }
        while first < parts.len() && written >= parts[first].len() {
            written -= parts[first].len();
            first += 1;
        }
        if first < parts.len() {
            parts[first] = &parts[first][written..];
        }
    };
    let closed = crate::close(fd).is_ok();
    complete && closed
}

/// # Safety
/// All non-null components must be readable C strings for the duration of this call.
#[no_mangle]
pub unsafe extern "C" fn fmtmsg(
    classification: c_long, label: *const c_char, severity: c_int, text: *const c_char,
    action: *const c_char, tag: *const c_char,
) -> c_int {
    let Some(&severity) = SEVERITIES.get(severity as usize) else { return MM_NOTOK; };
    let label = unsafe { component(label) };
    if label.is_some_and(|label| !valid_label(label)) { return MM_NOTOK; }
    let components = [label, severity, unsafe { component(text) }, unsafe { component(action) }, unsafe { component(tag) }];

    let print = (classification & MM_PRINT != 0).then(|| {
        let verbosity = unsafe { super::getenv(c"MSGVERB".as_ptr()) };
        let mask = unsafe { component(verbosity) }.map_or(ALL, selection);
        stdio::write_diagnostic(&format(components, mask)).is_ok()
    });
    let console = (classification & MM_CONSOLE != 0).then(|| console_message(format(components, ALL)));
    match (print, console) {
        (Some(false), Some(true)) => MM_NOMSG,
        (Some(true), Some(false)) => MM_NOCON,
        (Some(false), _) | (_, Some(false)) => MM_NOTOK,
        _ => MM_OK,
    }
}
