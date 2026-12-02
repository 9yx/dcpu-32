//! Shell command streams backed by guest pipes and the normal process API.

use core::{ffi::{c_char, c_int}, ptr, sync::atomic::{AtomicI32, Ordering}};

use super::{c_string, finish, free_slot, report, with_closing_file, Buffering, File, EOF, READ, STREAM_MAX, WRITE};
use crate::{close, ffi::command::spawn_shell, pipe2, spawn::FileActions, EINVAL, O_CLOEXEC};

// Spawn actions need only descriptors. Reading a FILE here could block
// behind a pclose waiting for the very pipe that the child would inherit.
static PIPE_FDS: [AtomicI32; STREAM_MAX] = [const { AtomicI32::new(-1) }; STREAM_MAX];

pub(super) fn remove_pipe(index: usize) {
    PIPE_FDS[index].store(-1, Ordering::Release);
}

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
        let reservation = free_slot()?;
        if command.is_null() {
            return Err(EINVAL);
        }
        let flags = if mode.len() == 2 { O_CLOEXEC } else { 0 };
        let (reader, writer) = pipe2(flags)?;
        let (parent, child) = if access == READ { (reader, writer) } else { (writer, reader) };

        let spawned = (|| {
            let mut actions = FileActions::new();
            for entry in &PIPE_FDS[3..] {
                let fd = entry.load(Ordering::Acquire);
                if fd >= 0 { actions.add_close(fd)?; }
            }
            actions.add_close(parent)?;
            // The same-fd case clears FD_CLOEXEC via the spawn action.
            actions.add_dup2(child, target)?;
            if child != target {
                actions.add_close(child)?;
            }
            unsafe { spawn_shell(command, Some(&actions), None) }
        })();
        let _ = close(child);
        let pid = spawned.inspect_err(|_| { let _ = close(parent); })?;
        let mut file = File::new(parent, access, Buffering::Full);
        file.child = pid;
        PIPE_FDS[reservation.0].store(parent, Ordering::Release);
        Ok(reservation.install(file))
    })(), ptr::null_mut())
}

/// # Safety
/// The stream must be open and must have been created by popen.
#[no_mangle]
pub unsafe extern "C" fn pclose(stream: *mut File) -> c_int {
    report(with_closing_file(stream, |file, index| {
        if file.child == 0 {
            return Err(EINVAL);
        }
        finish(file, index)
    }), EOF)
}
