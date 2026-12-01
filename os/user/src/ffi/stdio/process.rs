//! Shell command streams backed by guest pipes and the normal process API.

use core::{ffi::{c_char, c_int}, ptr};

use super::{c_string, finish, free_slot, report, slot, with_file, Backing, Buffering, File, EOF, READ, STREAM_MAX, WRITE};
use crate::{close, pipe2, spawn::{spawn, FileActions}, waitpid, EINTR, EINVAL, O_CLOEXEC};

use crate::ffi::{environment::inherited_environment, exec::encode_c_arguments};

/// # Safety
/// Both arguments must be readable NUL-terminated strings. The C environment
/// must remain readable for this call.
#[no_mangle]
pub unsafe extern "C" fn popen(command: *const c_char, mode: *const c_char) -> *mut File {
    report((|| {
        let mode = unsafe { c_string(mode) }?;
        let (access, target) = match mode {
            b"r" | b"re" => (READ, 1),
            b"w" | b"we" => (WRITE, 0),
            _ => return Err(EINVAL),
        };
        let index = free_slot()?;
        let argv = [c"sh".as_ptr(), c"-c".as_ptr(), c"--".as_ptr(), command, ptr::null()];
        if command.is_null() {
            return Err(EINVAL);
        }
        let mut args = unsafe { encode_c_arguments(argv.as_ptr(), inherited_environment()) }?;
        let flags = if mode.len() == 2 { O_CLOEXEC } else { 0 };
        let (reader, writer) = pipe2(flags)?;
        let (parent, child) = if access == READ { (reader, writer) } else { (writer, reader) };

        let spawned = (|| {
            let mut actions = FileActions::new();
            for index in 3..STREAM_MAX {
                let file = unsafe { &*slot(index) };
                if let Backing::Descriptor(fd) = file.backing {
                    if file.child != 0 {
                        actions.add_close(fd)?;
                    }
                }
            }
            actions.add_close(parent)?;
            // The same-fd case clears FD_CLOEXEC via the spawn action.
            actions.add_dup2(child, target)?;
            if child != target {
                actions.add_close(child)?;
            }
            spawn(b"/bin/sh", None, Some(&actions), None, &mut args)
        })();
        let _ = close(child);
        let pid = spawned.inspect_err(|_| { let _ = close(parent); })?;
        let file = slot(index);
        unsafe {
            file.write(File::new(parent, access, Buffering::Full));
            (*file).child = pid;
        }
        Ok(file)
    })(), ptr::null_mut())
}

pub(super) fn wait(pid: c_int) -> Result<c_int, u32> {
    loop {
        match waitpid(pid, 0) {
            Err(EINTR) => continue,
            result => return result.map(|(_, status)| status),
        }
    }
}

/// # Safety
/// The stream must be open and must have been created by popen.
#[no_mangle]
pub unsafe extern "C" fn pclose(stream: *mut File) -> c_int {
    report(with_file(stream, |file, index| {
        if file.child == 0 {
            return Err(EINVAL);
        }
        finish(file, index)
    }), EOF)
}
