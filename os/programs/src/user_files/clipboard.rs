use dcpu32_user::{
    close,
    ninep::{
        ClipboardCommand, ClipboardOwner, CLIPBOARD_INFO_BYTES, CLIPBOARD_INFO_PATH, CLIPBOARD_NATIVE_PATH,
        CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
        CLIPBOARD_VIEWER_BYTES, CLIPBOARD_VIEWER_PATH, CLIPBOARD_VIEWER_SET_REPLY_BYTES, CLIPBOARD_VIEWER_SET_SYNC,
        USER_VIEWER_REMOVE_BYTES,
    },
    open, read, write, EAGAIN, EINVAL, EIO, ENOENT, EOPNOTSUPP, EOVERFLOW, ESRCH, O_CLOEXEC, O_RDWR,
};
use dcpu32_win_user::{Error, Message, SessionWindow, User, WindowHandle, WM_DRAWCLIPBOARD, WM_RENDERFORMAT};

use crate::io::{input, write_all};

pub struct OpenClipboard {
    fd: Option<i32>,
    lease: u32,
}

pub fn open_clipboard(window: Option<(&mut User, WindowHandle)>) -> Result<OpenClipboard, u32> {
    let window = match window {
        Some((user, window)) => session_window(user, window)?.id,
        None => 0,
    };
    let fd = open(CLIPBOARD_NATIVE_PATH, O_RDWR | O_CLOEXEC)?;
    let mut clipboard = OpenClipboard { fd: Some(fd), lease: 0 };
    clipboard.command(ClipboardCommand::OpenNative, &[window])?;
    clipboard.lease = clipboard.read_number()?;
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
    let mut request = [0; USER_VIEWER_REMOVE_BYTES];
    request[..4].copy_from_slice(&viewer.id.to_le_bytes());
    request[4..].copy_from_slice(&next.map_or(0, |window| window.id).to_le_bytes());
    super::sent_messages::call_session(user, &request).map(|result| result != 0).map_err(user_errno)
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

/// Publish the requested format from its owner's WM_RENDERFORMAT procedure.
pub fn set_rendered_clipboard_data(user: &mut User, message: Message, data: &[u8]) -> Result<(), u32> {
    if message.id != WM_RENDERFORMAT {
        return Err(EINVAL);
    }
    let owner = session_window(user, message.window.ok_or(EINVAL)?)?;
    let length = u32::try_from(data.len()).map_err(|_| EOVERFLOW)?;
    let mut request = [0; 13];
    request[0] = ClipboardCommand::Render as u8;
    request[1..5].copy_from_slice(&owner.id.to_le_bytes());
    request[5..9].copy_from_slice(&message.wparam.to_le_bytes());
    request[9..].copy_from_slice(&length.to_le_bytes());
    let fd = open(CLIPBOARD_NATIVE_PATH, O_RDWR | O_CLOEXEC)?;
    let result = write_all(fd, &request).and_then(|()| write_all(fd, data));
    result.and(close(fd))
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
    pub fn close_clipboard(mut self, user: &mut User) -> Result<(), u32> {
        super::sent_messages::close_clipboard_session(user, self.lease, || close(self.fd.take().unwrap()))
            .map_err(user_errno)
    }

    pub fn empty_clipboard(&mut self, user: &mut User) -> Result<(), u32> {
        super::sent_messages::empty_clipboard_session(user, self.lease).map_err(user_errno)
    }

    pub fn set_clipboard_data(&mut self, format: u32, data: &[u8]) -> Result<(), u32> {
        let size = u32::try_from(data.len()).map_err(|_| EOVERFLOW)?;
        self.command(ClipboardCommand::Set, &[format, size])?;
        write_all(self.fd.unwrap(), data)
    }

    pub fn defer_clipboard_data(&mut self, format: u32) -> Result<(), u32> {
        self.command(ClipboardCommand::Defer, &[format])
    }

    /// Return the data size. If the buffer is too small, leave it unchanged.
    pub fn get_clipboard_data(&mut self, user: &mut User, format: u32, output: &mut [u8]) -> Result<usize, u32> {
        match self.command(ClipboardCommand::Get, &[format]) {
            Err(EAGAIN) => {
                let mut request = [0; CLIPBOARD_RENDER_BYTES];
                request[..4].copy_from_slice(&self.lease.to_le_bytes());
                request[4..8].copy_from_slice(&format.to_le_bytes());
                request[8] = CLIPBOARD_RENDER_REQUEST;
                match super::sent_messages::call_session(user, &request) {
                    Err(Error::InvalidWindow | Error::WindowSession(ESRCH)) => return Err(ENOENT),
                    result => result.map_err(user_errno)?,
                };
                self.command(ClipboardCommand::Get, &[format])
                    .map_err(|errno| if errno == EAGAIN { ENOENT } else { errno })?;
            }
            result => result?,
        }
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
