use dcpu32_user::{
    close,
    ninep::{
        ClipboardCommand, ClipboardOwner, CLIPBOARD_INFO_BYTES, CLIPBOARD_INFO_PATH, CLIPBOARD_PATH,
        CLIPBOARD_VIEWER_BYTES, CLIPBOARD_VIEWER_PATH, CLIPBOARD_VIEWER_SET_REPLY_BYTES, CLIPBOARD_VIEWER_SET_SYNC,
    },
    open, read, write, EINVAL, EIO, EOPNOTSUPP, EOVERFLOW, O_CLOEXEC, O_RDWR,
};
use dcpu32_win_user::{Error, SessionWindow, User, WindowHandle, WM_DRAWCLIPBOARD};

use crate::io::{input, write_all};

pub struct OpenClipboard {
    fd: Option<i32>,
}

pub fn open_clipboard(window: Option<(&mut User, WindowHandle)>) -> Result<OpenClipboard, u32> {
    let window = match window {
        Some((user, window)) => session_window(user, window)?.id,
        None => 0,
    };
    let fd = open(CLIPBOARD_PATH, O_RDWR | O_CLOEXEC)?;
    let clipboard = OpenClipboard { fd: Some(fd) };
    clipboard.command(ClipboardCommand::Open, &[window])?;
    Ok(clipboard)
}

fn session_window(user: &mut User, window: WindowHandle) -> Result<SessionWindow, u32> {
    user.session_window(window).map_err(user_errno)
}

fn user_errno(error: Error) -> u32 {
    match error {
        Error::WindowSession(errno) => errno,
        Error::Unsupported => EOPNOTSUPP,
        _ => EINVAL,
    }
}

/// Register a viewer and return its successor in the session chain.
pub fn set_clipboard_viewer(user: &mut User, window: WindowHandle) -> Result<Option<SessionWindow>, u32> {
    let viewer = session_window(user, window)?;
    let [a, b, c, d] = viewer.id.to_le_bytes();
    let mut reply = [0; CLIPBOARD_VIEWER_SET_REPLY_BYTES];
    viewer_request(&[a, b, c, d, CLIPBOARD_VIEWER_SET_SYNC], |fd| {
        if read(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(())
    })?;
    let next = decode_viewer(reply[..CLIPBOARD_VIEWER_BYTES].try_into().unwrap());
    if u32::from_le_bytes(reply[8..12].try_into().unwrap()) != 0 {
        let owner = u32::from_le_bytes(reply[12..].try_into().unwrap());
        user.send_message(window, WM_DRAWCLIPBOARD, owner, 0).map_err(user_errno)?;
    }
    Ok(next)
}

pub fn get_clipboard_viewer() -> Result<Option<SessionWindow>, u32> {
    input(CLIPBOARD_VIEWER_PATH, read_viewer)
}

pub fn change_clipboard_chain(
    user: &mut User, window: WindowHandle, next: Option<SessionWindow>,
) -> Result<bool, u32> {
    let viewer = session_window(user, window)?;
    let mut request = [0; 8];
    request[..4].copy_from_slice(&viewer.id.to_le_bytes());
    request[4..].copy_from_slice(&next.map_or(0, |window| window.id).to_le_bytes());
    viewer_request(&request, read_viewer).map(|viewer| viewer.is_some())
}

fn viewer_request<T>(request: &[u8], reply: impl FnOnce(i32) -> Result<T, u32>) -> Result<T, u32> {
    let fd = open(CLIPBOARD_VIEWER_PATH, O_RDWR | O_CLOEXEC)?;
    let result = write(fd, request).and_then(|n| {
        if n == request.len() { reply(fd) } else { Err(EIO) }
    });
    let closed = close(fd);
    result.and_then(|reply| closed.map(|()| reply))
}

fn read_viewer(fd: i32) -> Result<Option<SessionWindow>, u32> {
    let mut bytes = [0; CLIPBOARD_VIEWER_BYTES];
    if read(fd, &mut bytes)? != bytes.len() {
        return Err(EIO);
    }
    Ok(decode_viewer(bytes))
}

fn decode_viewer(bytes: [u8; CLIPBOARD_VIEWER_BYTES]) -> Option<SessionWindow> {
    let process = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    let id = u32::from_le_bytes(bytes[4..].try_into().unwrap());
    (id != 0).then_some(SessionWindow { process, id })
}

pub fn get_clipboard_owner() -> Result<Option<ClipboardOwner>, u32> {
    let [process, window, _] = clipboard_info()?;
    Ok((window != 0).then_some(ClipboardOwner { process, window }))
}

pub fn count_clipboard_formats() -> Result<u32, u32> {
    clipboard_info().map(|[_, _, count]| count)
}

fn clipboard_info() -> Result<[u32; 3], u32> {
    input(CLIPBOARD_INFO_PATH, |fd| {
        let mut bytes = [0; CLIPBOARD_INFO_BYTES];
        if read(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(core::array::from_fn(|index| {
            u32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap())
        }))
    })
}

impl OpenClipboard {
    pub fn close_clipboard(mut self) -> Result<(), u32> {
        close(self.fd.take().unwrap())
    }

    pub fn empty_clipboard(&mut self) -> Result<(), u32> {
        self.command(ClipboardCommand::Empty, &[])
    }

    pub fn set_clipboard_data(&mut self, format: u32, data: &[u8]) -> Result<(), u32> {
        let size = u32::try_from(data.len()).map_err(|_| EOVERFLOW)?;
        self.command(ClipboardCommand::Set, &[format, size])?;
        write_all(self.fd.unwrap(), data)
    }

    /// Return the data size. If the buffer is too small, leave it unchanged.
    pub fn get_clipboard_data(&mut self, format: u32, output: &mut [u8]) -> Result<usize, u32> {
        self.command(ClipboardCommand::Get, &[format])?;
        let size = self.read_number()? as usize;
        if let Some(output) = output.get_mut(..size) {
            if super::read_reply(self.fd.unwrap(), output)? != size {
                return Err(EIO);
            }
        }
        Ok(size)
    }

    pub fn enum_clipboard_formats(&mut self, previous: u32) -> Result<u32, u32> {
        self.command(ClipboardCommand::Next, &[previous])?;
        self.read_number()
    }

    fn read_number(&self) -> Result<u32, u32> {
        let mut bytes = [0; 4];
        if super::read_reply(self.fd.unwrap(), &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(bytes))
    }

    fn command(&self, verb: ClipboardCommand, fields: &[u32]) -> Result<(), u32> {
        let mut bytes = [0; 9];
        bytes[0] = verb as u8;
        for (field, slot) in fields.iter().zip(bytes[1..].chunks_exact_mut(4)) {
            slot.copy_from_slice(&field.to_le_bytes());
        }
        let input = &bytes[..1 + 4 * fields.len()];
        if write(self.fd.unwrap(), input)? != input.len() {
            return Err(EIO);
        }
        Ok(())
    }
}

impl Drop for OpenClipboard {
    fn drop(&mut self) {
        if let Some(fd) = self.fd {
            let _ = close(fd);
        }
    }
}
