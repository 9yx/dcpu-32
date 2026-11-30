//! Access USER files and directories through the guest's POSIX namespace.
mod directory;
mod clipboard;
mod clipboard_bitmap;
mod window_session;
#[cfg(target_arch = "dcpu32")]
mod sent_messages;

use crate::io::read_bounded_file;
use dcpu32_user::{
    close,
    ninep::{clipboard_name_request, FIRST_CLIPBOARD_NAME, MESSAGE_CONTROL_PATH, MESSAGE_NAME_MAX},
    open, read, write, EINVAL, EIO, O_RDWR,
};
use dcpu32_win_user::resources::{InvalidResource, Resources};

pub use directory::PosixDirectory;
pub use clipboard::{
    change_clipboard_chain, count_clipboard_formats, get_clipboard_owner, get_clipboard_viewer,
    open_clipboard, set_clipboard_viewer, set_rendered_clipboard_data, OpenClipboard,
};
pub use clipboard_bitmap::{set_rendered_clipboard_bitmap, CF_BITMAP};
pub use window_session::{post_app_message, post_window_message, receive_session_messages, window_session, SessionMessageSource};
#[cfg(target_arch = "dcpu32")]
pub use sent_messages::{forward_clipboard_message, send_window_message, SentMessageSource};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceFileError {
    Posix(u32),
    BufferTooSmall,
    InvalidFormat(InvalidResource),
}

pub fn load_resources<'a>(
    path: &[u8],
    storage: &'a mut [u8],
) -> Result<Resources<'a>, ResourceFileError> {
    let length = read_bounded_file(path, storage)
        .map_err(ResourceFileError::Posix)?
        .ok_or(ResourceFileError::BufferTooSmall)?;
    Resources::parse(&storage[..length]).map_err(ResourceFileError::InvalidFormat)
}

/// Register an OEM byte string in the graphical session through POSIX.
pub fn register_window_message(name: &[u8]) -> Result<u32, u32> {
    register_atom(name)
}

/// Register a clipboard format in the same session atom table as window messages.
pub fn register_clipboard_format(name: &[u8]) -> Result<u32, u32> {
    register_atom(name)
}

/// Copy the registered name and a terminating NUL when the format has a name.
/// The return count excludes the terminator, including for a truncated name.
pub fn get_clipboard_format_name(format: u32, output: &mut [u8]) -> Result<u32, u32> {
    if output.is_empty() || !(FIRST_CLIPBOARD_NAME..=0xffff).contains(&format) {
        return Ok(0);
    }
    let available = output.len() - 1;
    atom_request(&clipboard_name_request(format), |fd| {
        let length = read_reply(fd, &mut output[..available.min(MESSAGE_NAME_MAX)])?;
        output[length] = 0;
        Ok(length as u32)
    })
}

fn register_atom(name: &[u8]) -> Result<u32, u32> {
    if name.is_empty() || name.len() > MESSAGE_NAME_MAX || name.contains(&0) {
        return Err(EINVAL);
    }
    atom_request(name, |fd| {
        let mut id = [0; 4];
        if read_reply(fd, &mut id)? != id.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(id))
    })
}

fn atom_request<T>(request: &[u8], read_reply: impl FnOnce(i32) -> Result<T, u32>) -> Result<T, u32> {
    let fd = open(MESSAGE_CONTROL_PATH, O_RDWR)?;
    let result = (|| {
        if write(fd, request)? != request.len() {
            return Err(EIO);
        }
        read_reply(fd)
    })();
    let closed = close(fd);
    result.and_then(|value| closed.map(|()| value))
}

fn read_reply(fd: i32, output: &mut [u8]) -> Result<usize, u32> {
    let mut used = 0;
    while used < output.len() {
        let count = read(fd, &mut output[used..])?;
        if count == 0 {
            break;
        }
        used += count;
    }
    Ok(used)
}
