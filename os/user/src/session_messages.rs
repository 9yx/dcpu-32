use crate::{clipboard::{ClipboardOwner, WM_CHANGECBCHAIN, WM_DRAWCLIPBOARD}, session_windows::MAX_WINDOWS, EAGAIN, EBUSY, EINVAL, ENOSPC};
use crate::session_calls::{USER_SCROLL_EDIT, USER_SCROLL_EDIT_VERTICAL};

pub const USER_MESSAGE_BYTES: usize = 20;
pub const POSTED_USER_MESSAGE_BYTES: usize = USER_MESSAGE_BYTES + 16;
/// Two little-endian words: the task capacity and its local occupancy.
pub const USER_POST_QUEUE_BYTES: usize = 8;
/// Reserve one local post only after all older records have been imported.
pub const USER_POST_QUEUE_RESERVE: u32 = 1 << 31;
pub const USER_POST_CONTROL_SOURCE_BYTES: usize = 8;
pub const USER_CONTROL_COMMAND: u32 = 0x0111;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionControlSource {
    pub process: u32,
    pub window: u32,
}

impl SessionControlSource {
    pub fn from_bytes(bytes: [u8; USER_POST_CONTROL_SOURCE_BYTES]) -> Self {
        Self {
            process: u32::from_le_bytes(bytes[..4].try_into().unwrap()),
            window: u32::from_le_bytes(bytes[4..].try_into().unwrap()),
        }
    }

    pub fn to_bytes(self) -> [u8; USER_POST_CONTROL_SOURCE_BYTES] {
        let mut bytes = [0; USER_POST_CONTROL_SOURCE_BYTES];
        bytes[..4].copy_from_slice(&self.process.to_le_bytes());
        bytes[4..].copy_from_slice(&self.window.to_le_bytes());
        bytes
    }
}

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

    fn is_scroll_notification(self) -> bool {
        // The native USER request occupies the whole word, from SB_LINEUP to SB_ENDSCROLL.
        matches!(self.id, USER_SCROLL_EDIT | USER_SCROLL_EDIT_VERTICAL) && self.wparam <= 8
    }

    pub fn can_have_control_source(self) -> bool {
        self.id == USER_CONTROL_COMMAND || self.is_scroll_notification()
    }

    /// Window posts cross address spaces as scalar parameters.
    pub(crate) fn can_post_to_window(self) -> bool {
        match self.id {
            // Null, visibility, enable, redraw, close, system colors and show.
            0x0000 | 0x0009..=0x000b | 0x0010 | 0x0015 | 0x0018 => true,
            // Hit testing, mouse motion/buttons and keyboard input carry packed scalars.
            0x0084 | 0x00a0..=0x00a9 | 0x0100..=0x0107 | 0x0200..=0x0209 => true,
            // Menu/accelerator command (no control HWND) or timer without a procedure.
            USER_CONTROL_COMMAND | 0x0113 | 0x0118 => self.lparam == 0,
            USER_SCROLL_EDIT | USER_SCROLL_EDIT_VERTICAL => self.is_scroll_notification(),
            // Cut, copy, paste and clear use the target's own clipboard context.
            0x0300..=0x0303 => true,
            id => id >= 0x0400, // WM_USER and registered messages
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SessionMessageStamp {
    pub time_us: u64,
    pub position: [i32; 2],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PostedSessionMessage {
    pub message: SessionMessage,
    pub stamp: SessionMessageStamp,
}

impl PostedSessionMessage {
    const EMPTY: Self = Self { message: SessionMessage::EMPTY, stamp: SessionMessageStamp { time_us: 0, position: [0; 2] } };

    pub fn from_bytes(bytes: [u8; POSTED_USER_MESSAGE_BYTES]) -> Self {
        let (message, stamp) = bytes.split_at(USER_MESSAGE_BYTES);
        Self {
            message: SessionMessage::from_bytes(message.try_into().unwrap()),
            stamp: SessionMessageStamp {
                time_us: u64::from_le_bytes(stamp[..8].try_into().unwrap()),
                position: [
                    i32::from_le_bytes(stamp[8..12].try_into().unwrap()),
                    i32::from_le_bytes(stamp[12..].try_into().unwrap()),
                ],
            },
        }
    }

    pub fn to_bytes(self) -> [u8; POSTED_USER_MESSAGE_BYTES] {
        let mut bytes = [0; POSTED_USER_MESSAGE_BYTES];
        let (message, stamp) = bytes.split_at_mut(USER_MESSAGE_BYTES);
        message.copy_from_slice(&self.message.to_bytes());
        stamp[..8].copy_from_slice(&self.stamp.time_us.to_le_bytes());
        stamp[8..12].copy_from_slice(&self.stamp.position[0].to_le_bytes());
        stamp[12..].copy_from_slice(&self.stamp.position[1].to_le_bytes());
        bytes
    }
}

const SESSION_CAPACITY: usize = 128;
const PROCESS_CAPACITY: usize = 64;

#[derive(Clone, Copy)]
struct QueuedMessage {
    posted: PostedSessionMessage,
    source: Option<SessionControlSource>,
    reserved: bool,
}

impl QueuedMessage {
    const EMPTY: Self = Self { posted: PostedSessionMessage::EMPTY, source: None, reserved: false };

    fn record_size(self) -> usize {
        POSTED_USER_MESSAGE_BYTES + usize::from(self.source.is_some()) * USER_POST_CONTROL_SOURCE_BYTES
    }
}

#[derive(Clone, Copy)]
struct PostQueue {
    process: u32,
    capacity: usize,
    local: usize,
}

pub(crate) struct SessionMessages {
    // At most one reserved redraw and one forced link change per live window.
    messages: [QueuedMessage; SESSION_CAPACITY + 2 * MAX_WINDOWS],
    len: usize,
    queues: [Option<PostQueue>; MAX_WINDOWS],
}

impl SessionMessages {
    pub(crate) const fn new() -> Self {
        Self { messages: [QueuedMessage::EMPTY; SESSION_CAPACITY + 2 * MAX_WINDOWS], len: 0, queues: [None; MAX_WINDOWS] }
    }

    pub(crate) fn update_queue(&mut self, process: u32, capacity: usize, local: usize) -> Result<(), u32> {
        if capacity == 0 || capacity > PROCESS_CAPACITY || local > capacity {
            return Err(EINVAL);
        }
        let existing = self.queues.iter().position(|queue| queue.is_some_and(|queue| queue.process == process));
        let next = PostQueue { process, capacity, local };
        if let Some(index) = existing {
            let previous = self.queues[index].unwrap();
            // An urgent notification can use a slot before an ordinary record.
            // Allow the owner to release slots while the queue drains.
            if local <= previous.local && capacity >= previous.capacity {
                self.queues[index] = Some(next);
                return Ok(());
            }
        }
        if local + self.ordinary_pending(process) > capacity {
            return Err(EAGAIN);
        }
        let index = existing.or_else(|| self.queues.iter().position(Option::is_none)).ok_or(ENOSPC)?;
        self.queues[index] = Some(next);
        Ok(())
    }

    pub(crate) fn reserve_local(
        &mut self, process: u32, capacity: usize, local: usize,
    ) -> Result<(), u32> {
        if capacity == 0 || capacity > PROCESS_CAPACITY || local == 0 || local > capacity {
            return Err(EINVAL);
        }
        if local + self.ordinary_pending(process) > capacity {
            return Err(EAGAIN);
        }
        if self.pending_bytes(process) != 0 {
            return Err(EBUSY);
        }
        self.update_queue(process, capacity, local)
    }

    fn ordinary_pending(&self, process: u32) -> usize {
        self.messages[..self.len].iter()
            .filter(|queued| !queued.reserved && queued.posted.message.process == process).count()
    }

    pub(crate) fn post(&mut self, message: SessionMessage, stamp: SessionMessageStamp) -> Result<(), u32> {
        self.post_with_source(message, stamp, None)
    }

    pub(crate) fn post_with_source(
        &mut self, message: SessionMessage, stamp: SessionMessageStamp, source: Option<SessionControlSource>,
    ) -> Result<(), u32> {
        let (capacity, local) = self.queues.iter().flatten().find(|queue| queue.process == message.process)
            .map_or((PROCESS_CAPACITY, 0), |queue| (queue.capacity, queue.local));
        if local + self.ordinary_pending(message.process) >= capacity
            || self.messages[..self.len].iter().filter(|queued| !queued.reserved).count() == SESSION_CAPACITY
        {
            return Err(EAGAIN);
        }
        self.append(message, stamp, source, false);
        Ok(())
    }

    /// Reserve one pending redraw per live window even when ordinary posts are full.
    pub(crate) fn draw_clipboard(&mut self, viewer: ClipboardOwner, owner: u32, stamp: SessionMessageStamp) {
        let message = SessionMessage { process: viewer.process, window: viewer.window, id: WM_DRAWCLIPBOARD, wparam: owner, lparam: 0 };
        if let Some(queued) = self.reserved(viewer.window, WM_DRAWCLIPBOARD) {
            queued.wparam = owner;
        } else {
            self.append(message, stamp, None, true);
        }
    }

    pub(crate) fn change_viewer_link(&mut self, viewer: ClipboardOwner, removed: u32, next: u32, stamp: SessionMessageStamp) {
        if let Some(queued) = self.reserved(viewer.window, WM_CHANGECBCHAIN) {
            // The observer still needs to replace its earliest cached successor.
            queued.lparam = next as i32;
        } else {
            let message = SessionMessage {
                process: viewer.process, window: viewer.window, id: WM_CHANGECBCHAIN,
                wparam: removed, lparam: next as i32,
            };
            self.append(message, stamp, None, true);
        }
    }

    fn reserved(&mut self, window: u32, id: u32) -> Option<&mut SessionMessage> {
        self.messages[..self.len].iter_mut().find(|queued| {
            queued.reserved && queued.posted.message.window == window && queued.posted.message.id == id
        }).map(|queued| &mut queued.posted.message)
    }

    fn append(
        &mut self, message: SessionMessage, stamp: SessionMessageStamp, source: Option<SessionControlSource>, reserved: bool,
    ) {
        self.messages[self.len] = QueuedMessage { posted: PostedSessionMessage { message, stamp }, source, reserved };
        self.len += 1;
    }

    pub(crate) fn read(&mut self, process: u32, output: &mut [u8]) -> Result<usize, u32> {
        let index = self.first_for(process).ok_or(EAGAIN)?;
        let queued = self.messages[index];
        let size = queued.record_size();
        let record = output.get_mut(..size).ok_or(EINVAL)?;
        record[..POSTED_USER_MESSAGE_BYTES].copy_from_slice(&queued.posted.to_bytes());
        if let Some(source) = queued.source {
            record[POSTED_USER_MESSAGE_BYTES..].copy_from_slice(&source.to_bytes());
        }
        self.remove(index);
        Ok(size)
    }

    #[cfg(test)]
    pub(crate) fn take(&mut self, process: u32) -> Result<PostedSessionMessage, u32> {
        let index = self.first_for(process).ok_or(EAGAIN)?;
        let message = self.messages[index].posted;
        self.remove(index);
        Ok(message)
    }

    fn first_for(&self, process: u32) -> Option<usize> {
        self.messages[..self.len].iter().position(|queued| queued.posted.message.process == process)
    }

    fn remove(&mut self, index: usize) {
        let process = self.messages[index].posted.message.process;
        self.messages.copy_within(index + 1..self.len, index);
        self.len -= 1;
        if let Some(queue) = self.queues.iter_mut().flatten().find(|queue| queue.process == process) {
            queue.local += 1;
        }
    }

    pub(crate) fn pending_bytes(&self, process: u32) -> usize {
        self.messages[..self.len].iter().copied().filter(|queued| queued.posted.message.process == process)
            .map(QueuedMessage::record_size).sum()
    }

    pub(crate) fn remove_window(&mut self, window: u32) {
        self.retain(|message| message.window != window);
    }

    pub(crate) fn cancel_viewer_notifications(&mut self, window: u32) {
        self.retain(|message| message.window != window || !matches!(message.id, WM_DRAWCLIPBOARD | WM_CHANGECBCHAIN));
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        self.retain(|message| message.process != process);
        if let Some(queue) = self.queues.iter_mut().find(|queue| queue.is_some_and(|queue| queue.process == process)) {
            *queue = None;
        }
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

    fn stamp(time_us: u64) -> SessionMessageStamp {
        SessionMessageStamp { time_us, position: [1, 2] }
    }

    #[test]
    fn importing_does_not_free_a_shared_post_slot() {
        let mut events = SessionMessages::new();
        let process = 17;
        let post = SessionMessage { process, window: 123, ..SessionMessage::EMPTY };
        events.update_queue(process, 2, 1).unwrap();
        events.post(post, stamp(1)).unwrap();
        assert_eq!(events.update_queue(process, 2, 2), Err(EAGAIN));
        assert_eq!(events.update_queue(process, 1, 1), Err(EAGAIN));
        assert_eq!(events.take(process).unwrap().message, post);
        assert_eq!(events.post(post, stamp(2)), Err(EAGAIN));
        events.update_queue(process, 2, 1).unwrap();
        events.post(post, stamp(2)).unwrap();
        events.remove_window(post.window);
        events.post(post, stamp(3)).unwrap();
        events.reset_process(process);
        events.update_queue(process, 1, 0).unwrap();
        events.post(post, stamp(4)).unwrap();
        assert_eq!(events.take(process).unwrap().stamp, stamp(4));
    }

    #[test]
    fn local_reservation_waits_for_older_pending_records_even_when_space_remains() {
        let mut events = SessionMessages::new();
        let post = SessionMessage { process: 17, ..SessionMessage::EMPTY };
        events.update_queue(post.process, 3, 0).unwrap();
        events.post(post, stamp(1)).unwrap();
        assert_eq!(events.reserve_local(post.process, 3, 1), Err(EBUSY));
        assert_eq!(events.take(post.process).unwrap().stamp, stamp(1));
        events.post(post, stamp(2)).unwrap();
        assert_eq!(events.reserve_local(post.process, 3, 2), Err(EBUSY));
        assert_eq!(events.take(post.process).unwrap().stamp, stamp(2));
        events.reserve_local(post.process, 3, 3).unwrap();
        assert_eq!(events.post(post, stamp(3)), Err(EAGAIN));
        assert_eq!(events.reserve_local(post.process, u32::MAX as usize, usize::MAX), Err(EINVAL));
    }

    #[test]
    fn window_post_parameters_allow_keyboard_but_keep_local_references_out() {
        let post = |id, lparam| SessionMessage { id, lparam, ..SessionMessage::EMPTY }.can_post_to_window();
        for id in 0x0100..=0x0107 {
            assert!(post(id, i32::MIN));
        }
        for id in [0x0111, 0x0113, 0x0118] {
            assert!(post(id, 0));
            assert!(!post(id, 1));
        }
        for id in [USER_SCROLL_EDIT, USER_SCROLL_EDIT_VERTICAL] {
            let scroll = SessionMessage { id, wparam: 8, lparam: i32::MIN, ..SessionMessage::EMPTY };
            assert!(scroll.can_post_to_window() && scroll.can_have_control_source());
            let invalid = SessionMessage { wparam: 9, ..scroll };
            assert!(!invalid.can_post_to_window() && !invalid.can_have_control_source());
        }
        for id in [0x0001, 0x000c, 0x0014, 0x0019, 0x0083, 0x0116, 0x0309] {
            assert!(!post(id, 0));
        }
        assert!(post(0x0400, i32::MIN));
    }

    #[test]
    fn clipboard_redraw_is_reserved_and_coalesces_updates() {
        let mut events = SessionMessages::new();
        let target = ClipboardOwner { process: 17, window: 123 };
        let post = SessionMessage { process: target.process, ..SessionMessage::EMPTY };
        for _ in 0..PROCESS_CAPACITY {
            events.post(post, stamp(1)).unwrap();
        }
        assert_eq!(events.post(post, stamp(1)), Err(EAGAIN));
        events.draw_clipboard(target, 1, stamp(2));
        events.draw_clipboard(target, 2, stamp(3));
        for _ in 0..PROCESS_CAPACITY {
            assert_eq!(events.take(target.process).unwrap().message, post);
        }
        let draw = events.take(target.process).unwrap();
        assert_eq!((draw.message.window, draw.message.id, draw.message.wparam), (123, WM_DRAWCLIPBOARD, 2));
        assert_eq!(draw.stamp, stamp(2));
        assert_eq!(events.take(target.process), Err(EAGAIN));
    }

    #[test]
    fn forced_link_changes_preserve_the_oldest_link_and_newest_successor() {
        let mut events = SessionMessages::new();
        let target = ClipboardOwner { process: 17, window: 123 };
        let post = SessionMessage { process: target.process, ..SessionMessage::EMPTY };
        for _ in 0..PROCESS_CAPACITY {
            events.post(post, stamp(1)).unwrap();
        }
        events.draw_clipboard(target, 1, stamp(2));
        events.change_viewer_link(target, 200, 201, stamp(3));
        events.change_viewer_link(target, 201, 202, stamp(4));
        assert_eq!(events.post(post, stamp(1)), Err(EAGAIN));
        for _ in 0..PROCESS_CAPACITY {
            assert_eq!(events.take(target.process).unwrap().message, post);
        }
        assert_eq!(events.take(target.process).unwrap().message.id, WM_DRAWCLIPBOARD);
        let change = events.take(target.process).unwrap();
        assert_eq!((change.message.id, change.message.wparam, change.message.lparam), (WM_CHANGECBCHAIN, 200, 202));
        assert_eq!(change.stamp, stamp(3));
        assert_eq!(events.take(target.process), Err(EAGAIN));
    }
}
