use crate::{clipboard::{ClipboardOwner, WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD}, session_windows::MAX_WINDOWS, EAGAIN};

pub const USER_MESSAGE_BYTES: usize = 20;
pub const POSTED_USER_MESSAGE_BYTES: usize = USER_MESSAGE_BYTES + 4;
pub(crate) const USER_EVENT_RDEV: u32 = 3;

/// A posted message for a session window, or for the application when window is zero.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionMessage {
    pub process: u32,
    pub window: u32,
    pub id: u32,
    pub wparam: u32,
    pub lparam: i32,
}

impl SessionMessage {
    pub(crate) const EMPTY: Self = Self { process: 0, window: 0, id: 0, wparam: 0, lparam: 0 };

    pub fn from_bytes(bytes: [u8; USER_MESSAGE_BYTES]) -> Self {
        let [process, window, id, wparam, lparam] =
            core::array::from_fn(|i| u32::from_le_bytes(bytes[i * 4..i * 4 + 4].try_into().unwrap()));
        Self { process, window, id, wparam, lparam: lparam as i32 }
    }

    pub fn to_bytes(self) -> [u8; USER_MESSAGE_BYTES] {
        let mut bytes = [0; USER_MESSAGE_BYTES];
        for (field, value) in bytes.chunks_exact_mut(4)
            .zip([self.process, self.window, self.id, self.wparam, self.lparam as u32])
        {
            field.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostedSessionMessage {
    pub message: SessionMessage,
    pub time: u32,
}

impl PostedSessionMessage {
    const EMPTY: Self = Self { message: SessionMessage::EMPTY, time: 0 };

    pub fn from_bytes(bytes: [u8; POSTED_USER_MESSAGE_BYTES]) -> Self {
        let (message, time) = bytes.split_at(USER_MESSAGE_BYTES);
        Self {
            message: SessionMessage::from_bytes(message.try_into().unwrap()),
            time: u32::from_le_bytes(time.try_into().unwrap()),
        }
    }

    pub fn to_bytes(self) -> [u8; POSTED_USER_MESSAGE_BYTES] {
        let mut bytes = [0; POSTED_USER_MESSAGE_BYTES];
        let (message, time) = bytes.split_at_mut(USER_MESSAGE_BYTES);
        message.copy_from_slice(&self.message.to_bytes());
        time.copy_from_slice(&self.time.to_le_bytes());
        bytes
    }
}

const SESSION_CAPACITY: usize = 128;
const PROCESS_CAPACITY: usize = 64;

#[derive(Clone, Copy)]
struct QueuedMessage {
    posted: PostedSessionMessage,
    reserved: bool,
}

impl QueuedMessage {
    const EMPTY: Self = Self { posted: PostedSessionMessage::EMPTY, reserved: false };
}

pub(crate) struct SessionMessages {
    // At most one reserved redraw and one forced link change per live window.
    messages: [QueuedMessage; SESSION_CAPACITY + 2 * MAX_WINDOWS],
    len: usize,
}

impl SessionMessages {
    pub(crate) const fn new() -> Self {
        Self { messages: [QueuedMessage::EMPTY; SESSION_CAPACITY + 2 * MAX_WINDOWS], len: 0 }
    }

    pub(crate) fn post(&mut self, message: SessionMessage, time: u32) -> Result<(), u32> {
        let ordinary = || self.messages[..self.len].iter().filter(|queued| !queued.reserved);
        if ordinary().count() == SESSION_CAPACITY || ordinary()
            .filter(|queued| queued.posted.message.process == message.process).count() == PROCESS_CAPACITY
        {
            return Err(EAGAIN);
        }
        self.append(message, time, false);
        Ok(())
    }

    /// Reserve one pending redraw per live window even when ordinary posts are full.
    pub(crate) fn draw_clipboard(&mut self, viewer: ClipboardOwner, owner: u32, time: u32) {
        let message = SessionMessage { process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: owner, lparam: 0 };
        if let Some(queued) = self.reserved(viewer.window, WM_DRAWCLIPBOARD) {
            queued.wparam = owner;
        } else {
            self.append(message, time, true);
        }
    }

    pub(crate) fn change_viewer_link(&mut self, viewer: ClipboardOwner, removed: u32, next: u32, time: u32) {
        if let Some(queued) = self.reserved(viewer.window, WM_CHANGECBCHAIN) {
            // The observer still needs to replace its earliest cached successor.
            queued.lparam = next as i32;
        } else {
            let message = SessionMessage {
                process: viewer.process, window: viewer.window, id: WM_CHANGECBCHAIN,
                wparam: removed, lparam: next as i32,
            };
            self.append(message, time, true);
        }
    }

    fn reserved(&mut self, window: u32, id: u32) -> Option<&mut SessionMessage> {
        self.messages[..self.len].iter_mut().find(|queued| {
            queued.reserved && queued.posted.message.window == window && queued.posted.message.id == id
        }).map(|queued| &mut queued.posted.message)
    }

    fn append(&mut self, message: SessionMessage, time: u32, reserved: bool) {
        self.messages[self.len] = QueuedMessage { posted: PostedSessionMessage { message, time }, reserved };
        self.len += 1;
    }

    pub(crate) fn take(&mut self, process: u32) -> Result<PostedSessionMessage, u32> {
        let index = self.messages[..self.len].iter().position(|queued| queued.posted.message.process == process)
            .ok_or(EAGAIN)?;
        let message = self.messages[index].posted;
        self.messages.copy_within(index + 1..self.len, index);
        self.len -= 1;
        Ok(message)
    }

    pub(crate) fn pending_bytes(&self, process: u32) -> usize {
        self.messages[..self.len].iter().filter(|queued| queued.posted.message.process == process).count()
            * POSTED_USER_MESSAGE_BYTES
    }

    pub(crate) fn remove_window(&mut self, window: u32) {
        self.retain(|message| message.window != window);
    }

    pub(crate) fn cancel_viewer_notifications(&mut self, window: u32) {
        self.retain(|message| message.window != window || !matches!(message.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN));
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        self.retain(|message| message.process != process);
    }

    fn retain(&mut self, keep: impl Fn(SessionMessage) -> bool) {
        let mut len = 0;
        for index in 0..self.len {
            let message = self.messages[index];
            if keep(message.posted.message) {
                self.messages[len] = message;
                len += 1;
            }
        }
        self.len = len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_redraw_is_reserved_and_coalesces_updates() {
        let mut events = SessionMessages::new();
        let target = ClipboardOwner { process: 17, window: 123 };
        let post = SessionMessage { process: target.process, ..SessionMessage::EMPTY };
        for _ in 0..PROCESS_CAPACITY {
            events.post(post, 1).unwrap();
        }
        assert_eq!(events.post(post, 1), Err(EAGAIN));
        events.draw_clipboard(target, 1, 2);
        events.draw_clipboard(target, 2, 3);
        for _ in 0..PROCESS_CAPACITY {
            assert_eq!(events.take(target.process).unwrap().message, post);
        }
        let draw = events.take(target.process).unwrap();
        assert_eq!((draw.message.window, draw.message.id, draw.message.wparam), (123, WM_DRAWCLIPBOARD, 2));
        assert_eq!(events.take(target.process), Err(EAGAIN));
    }

    #[test]
    fn forced_link_changes_preserve_the_oldest_link_and_newest_successor() {
        let mut events = SessionMessages::new();
        let target = ClipboardOwner { process: 17, window: 123 };
        let post = SessionMessage { process: target.process, ..SessionMessage::EMPTY };
        for _ in 0..PROCESS_CAPACITY {
            events.post(post, 1).unwrap();
        }
        events.draw_clipboard(target, 1, 2);
        events.change_viewer_link(target, 200, 201, 3);
        events.change_viewer_link(target, 201, 202, 4);
        assert_eq!(events.post(post, 1), Err(EAGAIN));
        for _ in 0..PROCESS_CAPACITY {
            assert_eq!(events.take(target.process).unwrap().message, post);
        }
        assert_eq!(events.take(target.process).unwrap().message.id, WM_DRAWCLIPBOARD);
        let change = events.take(target.process).unwrap();
        assert_eq!((change.message.id, change.message.wparam, change.message.lparam), (WM_CHANGECBCHAIN, 200, 202));
        assert_eq!(events.take(target.process), Err(EAGAIN));
    }
}
