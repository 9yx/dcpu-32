use dcpu32_user::{
    close, getpid, ninep::{PostedSessionMessage, SessionMessage, POSTED_USER_MESSAGE_BYTES, USER_EVENT_PATH, USER_WINDOW_PATH},
    open, read, write, EAGAIN, EIO, EINVAL, ENOENT, EPERM, O_CLOEXEC, O_RDONLY, O_WRONLY,
};
use dcpu32_win_user::{Error, SessionWindow, User, WindowHandle, WindowSession, WM_RENDERALLFORMATS};

pub const fn window_session() -> WindowSession {
    WindowSession { acquire, prepare_release, release }
}

pub fn post_app_message(process: u32, id: u32, wparam: u32, lparam: i32) -> Result<(), u32> {
    post(SessionMessage { process, window: 0, id, wparam, lparam })
}

pub fn post_window_message(window: SessionWindow, id: u32, wparam: u32, lparam: i32) -> Result<(), u32> {
    if window.id == 0 {
        return Err(EINVAL);
    }
    post(SessionMessage { process: window.process, window: window.id, id, wparam, lparam })
}

fn post(message: SessionMessage) -> Result<(), u32> {
    let fd = open(USER_EVENT_PATH, O_WRONLY)?;
    let bytes = message.to_bytes();
    let result = write(fd, &bytes).and_then(|count| {
        if count == bytes.len() { Ok(()) } else { Err(EIO) }
    });
    result.and(close(fd))
}

/// Import pending session posts into the application's normal USER queue.
pub fn receive_session_messages(user: &mut User) -> Result<(), Error> {
    SessionMessageSource::open(user)?.receive(user)
}

pub struct SessionMessageSource {
    fd: i32,
    process: u32,
}

impl SessionMessageSource {
    pub fn open(user: &mut User) -> Result<Self, Error> {
        let process = user.session_window(WindowHandle::DESKTOP)?.process;
        let fd = open(USER_EVENT_PATH, O_RDONLY | O_CLOEXEC).map_err(Error::WindowSession)?;
        Ok(Self { fd, process })
    }

    pub fn fd(&self) -> i32 {
        self.fd
    }

    /// Consume complete records while the application has room to import them.
    pub fn receive(&self, user: &mut User) -> Result<(), Error> {
        if getpid().map_err(Error::WindowSession)? != self.process {
            return Err(Error::WindowSession(EPERM));
        }
        while user.can_receive_posted_message() {
            let mut bytes = [0; POSTED_USER_MESSAGE_BYTES];
            match read(self.fd, &mut bytes) {
                Ok(count) if count == bytes.len() => (),
                Err(EAGAIN) => break,
                Err(errno) => return Err(Error::WindowSession(errno)),
                _ => return Err(Error::WindowSession(EIO)),
            }
            let PostedSessionMessage { message, time } = PostedSessionMessage::from_bytes(bytes);
            if message.process != self.process {
                return Err(Error::WindowSession(EIO));
            }
            let target = (message.window != 0).then_some(SessionWindow { process: self.process, id: message.window });
            match user.receive_posted_message(target, message.id, message.wparam, message.lparam, time) {
                Ok(()) | Err(Error::InvalidWindow) => (),
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl Drop for SessionMessageSource {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

fn acquire(previous: Option<SessionWindow>) -> Result<SessionWindow, Error> {
    let process = getpid().map_err(Error::WindowSession)?;
    if let Some(window) = previous.filter(|window| window.process == process) {
        return Ok(window);
    }
    let id = crate::io::input(USER_WINDOW_PATH, |fd| {
        let mut bytes = [0; 4];
        if read(fd, &mut bytes)? != bytes.len() {
            return Err(EIO);
        }
        Ok(u32::from_le_bytes(bytes))
    }).map_err(Error::WindowSession)?;
    Ok(SessionWindow { process, id })
}

fn release(user: Option<&mut User>, window: SessionWindow) -> Result<(), Error> {
    if getpid().map_err(Error::WindowSession)? != window.process {
        return Ok(());
    }
    if let Some(user) = user {
        return super::sent_messages::release_window_session(user, window.id);
    }
    let fd = open(USER_WINDOW_PATH, O_WRONLY).map_err(Error::WindowSession)?;
    let bytes = window.id.to_le_bytes();
    let result = write(fd, &bytes).and_then(|count| {
        if count == bytes.len() { Ok(()) } else { Err(EIO) }
    });
    result.and(close(fd)).map_err(Error::WindowSession)
}

fn prepare_release(user: &mut User, handle: WindowHandle, window: SessionWindow) -> Result<(), Error> {
    if getpid().map_err(Error::WindowSession)? != window.process {
        return Ok(());
    }
    match super::clipboard::get_clipboard_owner() {
        Ok(Some(owner)) if (owner.process, owner.window) == (window.process, window.id) => {
            user.send_message(handle, WM_RENDERALLFORMATS, 0, 0).map(|_| ())
        }
        Ok(_) | Err(ENOENT) => Ok(()),
        Err(errno) => Err(Error::WindowSession(errno)),
    }
}
