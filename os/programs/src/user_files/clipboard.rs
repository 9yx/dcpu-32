use dcpu32_user::{
    close,
    ninep::{
        ClipboardCommand, ClipboardOwner, CLIPBOARD_INFO_BYTES, CLIPBOARD_INFO_PATH, CLIPBOARD_NATIVE_PATH,
        CLIPBOARD_RENDER_BYTES, CLIPBOARD_RENDER_REQUEST,
        CLIPBOARD_VIEWER_BYTES, CLIPBOARD_VIEWER_PATH, CLIPBOARD_VIEWER_SET_REPLY_BYTES, CLIPBOARD_VIEWER_SET_SYNC,
        CLIPBOARD_VIEWER_SUCCESSOR,
        CF_OWNERDISPLAY, USER_CLIPBOARD_NAME_MAX, USER_CLIPBOARD_SCROLL_BYTES, USER_CLIPBOARD_SIZE_BYTES,
        USER_VIEWER_REMOVE_BYTES,
    },
    open, read, write, EAGAIN, EBADF, EBUSY, EINVAL, EIO, ENOENT, ENOSPC, EOPNOTSUPP, EOVERFLOW,
    ESRCH, O_CLOEXEC, O_RDWR,
};
use dcpu32_win_user::{
    Error, Message, Rect, ScrollOrientation, SessionWindow, User, WindowHandle, WM_ASKCBFORMATNAME, WM_DRAWCLIPBOARD,
    WM_HSCROLLCLIPBOARD, WM_RENDERFORMAT, WM_SIZECLIPBOARD, WM_VSCROLLCLIPBOARD,
};

use crate::io::{input, write_all};

pub(super) fn gdi_errno(error: dcpu32_gdi::Error) -> u32 {
    use dcpu32_gdi::Error;
    match error {
        Error::InvalidHandle => EBADF,
        Error::InvalidParameter => EINVAL,
        Error::InUse => EBUSY,
        Error::Capacity | Error::ScratchTooSmall => ENOSPC,
        Error::Overflow => EOVERFLOW,
        Error::Aborted => EIO,
    }
}

pub struct OpenClipboard {
    fd: Option<i32>,
    lease: u32,
}

const CF_TEXT: u32 = 1;

pub const fn edit_clipboard() -> dcpu32_win_user::EditClipboard {
    dcpu32_win_user::EditClipboard {
        read: |user, window, bytes| {
            let mut clipboard = open_clipboard(Some((user, window))).map_err(Error::WindowSession)?;
            let result = clipboard.get_clipboard_data(user, CF_TEXT, bytes);
            let close = clipboard.close_clipboard(user);
            result.and_then(|size| close.map(|()| size)).map_err(Error::WindowSession)
        },
        write: |user, window, bytes| {
            let mut clipboard = open_clipboard(Some((user, window))).map_err(Error::WindowSession)?;
            let result = clipboard.empty_clipboard(user)
                .and_then(|()| clipboard.set_clipboard_data(CF_TEXT, bytes));
            result.and(clipboard.close_clipboard(user)).map_err(Error::WindowSession)
        },
    }
}

pub fn open_clipboard(window: Option<(&mut User, WindowHandle)>) -> Result<OpenClipboard, u32> {
    let window = match window {
        Some((user, window)) => session_window(user, window)?.id,
        None => 0,
    };
    let fd = open(CLIPBOARD_NATIVE_PATH, O_RDWR | O_CLOEXEC)?;
    let mut clipboard = OpenClipboard { fd: Some(fd), lease: 0 };
    if let Err(errno) = clipboard.command(ClipboardCommand::OpenNative, &[window]) {
        if errno != EAGAIN {
            return Err(errno);
        }
        dcpu32_user::process::sched_yield()?;
        clipboard.command(ClipboardCommand::OpenNative, &[window])
            .map_err(|errno| if errno == EAGAIN { EBUSY } else { errno })?;
    }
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

/// Make a window the first viewer, or clear the chain with `None`.
/// Return the previous first viewer after notifying the new window.
pub fn set_clipboard_viewer(
    user: &mut User, window: impl Into<Option<WindowHandle>>,
) -> Result<Option<SessionWindow>, u32> {
    let window = window.into();
    let identity = session_window(user, window.unwrap_or(WindowHandle::DESKTOP))?;
    let [a, b, c, d] = window.map_or(0, |_| identity.id).to_le_bytes();
    let mut reply = [0; CLIPBOARD_VIEWER_SET_REPLY_BYTES];
    viewer_request(&[a, b, c, d, CLIPBOARD_VIEWER_SET_SYNC], |fd| {
        if read(fd, &mut reply)? != reply.len() {
            return Err(EIO);
        }
        Ok(())
    })?;
    let previous = decode_viewer(reply[..CLIPBOARD_VIEWER_BYTES].try_into().unwrap());
    if let Some(window) = window.filter(|_| u32::from_le_bytes(reply[8..12].try_into().unwrap()) != 0) {
        let owner = u32::from_le_bytes(reply[12..].try_into().unwrap());
        user.send_message(window, WM_DRAWCLIPBOARD, owner, 0).map_err(user_errno)?;
    }
    Ok(previous)
}

pub fn get_clipboard_viewer() -> Result<Option<SessionWindow>, u32> {
    input(CLIPBOARD_VIEWER_PATH, read_viewer)
}

/// Read a viewer's current successor without changing the chain.
pub fn get_clipboard_viewer_successor(user: &mut User, window: WindowHandle) -> Result<Option<SessionWindow>, u32> {
    let [a, b, c, d] = session_window(user, window)?.id.to_le_bytes();
    viewer_request(&[a, b, c, d, CLIPBOARD_VIEWER_SUCCESSOR], read_viewer)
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

/// Send an owner-display scroll event from the viewer window.
pub fn scroll_clipboard_display(
    user: &mut User, viewer: WindowHandle, orientation: ScrollOrientation, code: u32, position: u16,
) -> Result<i32, Error> {
    let viewer = user.session_window(viewer)?;
    let code = u16::try_from(code).map_err(|_| Error::InvalidParameter)?;
    let id = match orientation {
        ScrollOrientation::Horizontal => WM_HSCROLLCLIPBOARD,
        ScrollOrientation::Vertical => WM_VSCROLLCLIPBOARD,
    };
    let parameter = u32::from(code) | (u32::from(position) << 16);
    super::sent_messages::call_session(user, &clipboard_display_header(viewer.id, id, parameter))
}

/// Send a viewer's client bounds to the owner. Pass a zero rectangle when closing or minimizing it.
pub fn resize_clipboard_display(user: &mut User, viewer: WindowHandle, bounds: Rect) -> Result<i32, Error> {
    let viewer = user.session_window(viewer)?;
    let mut request = [0; USER_CLIPBOARD_SIZE_BYTES];
    let (header, rectangle) = request.split_at_mut(USER_CLIPBOARD_SCROLL_BYTES);
    header.copy_from_slice(&clipboard_display_header(viewer.id, WM_SIZECLIPBOARD, 0));
    for (field, value) in rectangle.chunks_exact_mut(4).zip([bounds.left, bounds.top, bounds.right, bounds.bottom]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    super::sent_messages::call_session(user, &request)
}

/// Request the owner's OEM name. The copied length excludes the terminating NUL.
pub fn clipboard_display_name(user: &mut User, viewer: WindowHandle, output: &mut [u8]) -> Result<usize, Error> {
    let viewer = user.session_window(viewer)?;
    let capacity = output.len().min(USER_CLIPBOARD_NAME_MAX);
    let request = clipboard_display_header(viewer.id, WM_ASKCBFORMATNAME, capacity as u32);
    super::sent_messages::call_text(user, &request, &mut output[..capacity])
}

/// Write the name for the active WM_ASKCBFORMATNAME before returning or replying.
pub fn set_clipboard_display_name(user: &User, name: &[u8]) -> Result<usize, Error> {
    let (token, capacity) = user.clipboard_name_request().ok_or(Error::InvalidParameter)?;
    super::sent_messages::write_text(token, capacity as usize, name)
}

pub(super) fn clipboard_display_header(viewer: u32, id: u32, parameter: u32) -> [u8; USER_CLIPBOARD_SCROLL_BYTES] {
    let mut request = [0; USER_CLIPBOARD_SCROLL_BYTES];
    for (field, value) in request.chunks_exact_mut(4).zip([viewer, id, parameter]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    request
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
    /// Advertise that the clipboard owner provides the display.
    pub fn set_clipboard_owner_display(&mut self) -> Result<(), u32> {
        self.set_clipboard_data(CF_OWNERDISPLAY, &[])
    }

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
        if format == CF_OWNERDISPLAY {
            self.request_render(user, format)?;
        }
        match self.command(ClipboardCommand::Get, &[format]) {
            Err(EAGAIN) => {
                self.request_render(user, format)?;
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

    fn request_render(&self, user: &mut User, format: u32) -> Result<(), u32> {
        let mut request = [0; CLIPBOARD_RENDER_BYTES];
        request[..4].copy_from_slice(&self.lease.to_le_bytes());
        request[4..8].copy_from_slice(&format.to_le_bytes());
        request[8] = CLIPBOARD_RENDER_REQUEST;
        match super::sent_messages::call_session(user, &request) {
            Err(Error::InvalidWindow | Error::WindowSession(ESRCH)) => Err(ENOENT),
            result => result.map(|_| ()).map_err(user_errno),
        }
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
