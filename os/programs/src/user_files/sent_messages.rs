use dcpu32_user::{
    close, getpid, open, read, write,
    ninep::{SessionMessage, USER_CALL_BYTES, USER_MESSAGE_BYTES, USER_REPLY_BYTES, USER_RESULT_BYTES, USER_SEND_PATH, USER_VIEWER_SEND_BYTES},
    poll::{poll, PollFd, POLLIN},
    EAGAIN, EINVAL, EIO, ENOENT, EPERM, O_CLOEXEC, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_win_user::{Error, Message, SessionWindow, User, WindowHandle, WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD};

pub struct SentMessageSource {
    file: SendFile,
    process: u32,
}

impl SentMessageSource {
    pub fn open(user: &mut User) -> Result<Self, Error> {
        let process = user.session_window(WindowHandle::DESKTOP)?.process;
        Ok(Self { file: SendFile::open(O_RDONLY)?, process })
    }

    pub fn fd(&self) -> i32 {
        self.file.0
    }

    pub fn dispatch(&self, user: &mut User) -> Result<bool, Error> {
        if getpid().map_err(Error::WindowSession)? != self.process {
            return Err(Error::WindowSession(EPERM));
        }
        let bytes = match self.file.read::<USER_CALL_BYTES>() {
            Err(Error::WindowSession(EAGAIN)) => return Ok(false),
            result => result?,
        };
        let token = u32::from_le_bytes(bytes[..4].try_into().unwrap());
        let message = SessionMessage::from_bytes(bytes[4..].try_into().unwrap());
        if message.process != self.process {
            return Err(Error::WindowSession(EIO));
        }
        let target = SessionWindow { process: self.process, id: message.window };
        user.dispatch_sent_message(target, Message::application(message.id, message.wparam, message.lparam), token, send_reply)?;
        Ok(true)
    }
}

pub fn send_window_message(
    user: &mut User, target: SessionWindow, id: u32, wparam: u32, lparam: i32,
) -> Result<i32, Error> {
    if target.process == getpid().map_err(Error::WindowSession)? {
        return user.send_message(user.session_handle(target)?, id, wparam, lparam);
    }
    let message = SessionMessage { process: target.process, window: target.id, id, wparam, lparam };
    call_session(user, &message.to_bytes())
}

/// Send a clipboard notification from its receiving window to its next viewer.
pub fn forward_clipboard_message(user: &mut User, message: Message, next: SessionWindow) -> Result<i32, Error> {
    if !matches!(message.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN) {
        return Err(Error::InvalidParameter);
    }
    let viewer = user.session_window(message.window.ok_or(Error::InvalidWindow)?)?;
    let forward = SessionMessage {
        process: next.process, window: next.id, id: message.id, wparam: message.wparam, lparam: message.lparam,
    };
    let mut bytes = [0; USER_VIEWER_SEND_BYTES];
    bytes[..USER_MESSAGE_BYTES].copy_from_slice(&forward.to_bytes());
    bytes[USER_MESSAGE_BYTES..].copy_from_slice(&viewer.id.to_le_bytes());
    call_session(user, &bytes)
}

fn call_session(user: &mut User, request: &[u8]) -> Result<i32, Error> {
    let incoming = SentMessageSource::open(user)?;
    let call = SendFile::open(O_RDWR)?;
    call.write(request)?;
    let mut fds = [PollFd::new(call.0, POLLIN), PollFd::new(incoming.fd(), POLLIN)];
    loop {
        poll(&mut fds, -1).map_err(Error::WindowSession)?;
        if fds[0].revents & POLLIN != 0 {
            let reply = call.read::<USER_RESULT_BYTES>()?;
            let errno = u32::from_le_bytes(reply[..4].try_into().unwrap());
            let result = i32::from_le_bytes(reply[4..].try_into().unwrap());
            return if errno == 0 { Ok(result) } else { Err(Error::WindowSession(errno)) };
        }
        if fds[1].revents & POLLIN != 0 {
            incoming.dispatch(user)?;
        } else if fds.iter().any(|fd| fd.revents != 0) {
            return Err(Error::WindowSession(EIO));
        }
    }
}

fn send_reply(token: u32, result: Result<i32, Error>) -> Result<bool, Error> {
    let (errno, result) = match result {
        Ok(value) => (0, value),
        Err(Error::InvalidWindow) => (ENOENT, 0),
        Err(Error::WindowSession(errno)) => (errno, 0),
        Err(_) => (EINVAL, 0),
    };
    let mut bytes = [0; USER_REPLY_BYTES];
    bytes[..4].copy_from_slice(&token.to_le_bytes());
    bytes[4..8].copy_from_slice(&errno.to_le_bytes());
    bytes[8..].copy_from_slice(&result.to_le_bytes());
    match SendFile::open(O_WRONLY)?.write(&bytes) {
        Err(Error::WindowSession(ENOENT)) => Ok(false),
        result => result.map(|()| true),
    }
}

struct SendFile(i32);

impl SendFile {
    fn open(mode: u32) -> Result<Self, Error> {
        open(USER_SEND_PATH, mode | O_CLOEXEC).map(Self).map_err(Error::WindowSession)
    }

    fn read<const N: usize>(&self) -> Result<[u8; N], Error> {
        let mut bytes = [0; N];
        if read(self.0, &mut bytes).map_err(Error::WindowSession)? != N {
            return Err(Error::WindowSession(EIO));
        }
        Ok(bytes)
    }

    fn write(&self, bytes: &[u8]) -> Result<(), Error> {
        if write(self.0, bytes).map_err(Error::WindowSession)? != bytes.len() {
            return Err(Error::WindowSession(EIO));
        }
        Ok(())
    }
}

impl Drop for SendFile {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}
