//! Thread-owned Presentation Manager anchor and posted-message queue.

use crate::Point;

mod rect;
pub use rect::RectL;

pub const PM_REMOVE: u32 = 1;
const DEFAULT_QUEUE_SIZE: usize = 10;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub window: u32,
    pub id: u32,
    pub param1: u32,
    pub param2: u32,
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct PostStamp {
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

/// A presentation thread supplies its message storage. Handles belong to this context.
pub struct Thread<'a> {
    messages: &'a mut [Message],
    last_handle: u32,
    anchor: u32,
    queue: u32,
    capacity: usize,
    len: usize,
    last_message: PostStamp,
}

impl<'a> Thread<'a> {
    pub fn new(messages: &'a mut [Message]) -> Self {
        Self {
            messages, last_handle: 0, anchor: 0, queue: 0,
            capacity: 0, len: 0, last_message: PostStamp::default(),
        }
    }

    fn next_handle(&mut self) -> Option<u32> {
        self.last_handle = self.last_handle.checked_add(1)?;
        Some(self.last_handle)
    }

    pub fn initialize(&mut self, _options: u32) -> u32 {
        // Build 4.99 ignores the reserved options.
        if self.anchor != 0 {
            return self.anchor;
        }
        let Some(anchor) = self.next_handle() else { return 0 };
        self.anchor = anchor;
        anchor
    }

    pub fn terminate(&self, _anchor: u32) -> bool {
        // Build 4.99 reports success and leaves the queue available to its thread.
        true
    }

    pub fn create_queue(&mut self, anchor: u32, count: i32) -> u32 {
        if anchor == 0 || anchor != self.anchor || self.queue != 0 || !(0..=i32::from(i16::MAX)).contains(&count) {
            return 0;
        }
        let capacity = if count == 0 { DEFAULT_QUEUE_SIZE } else { count as usize };
        if capacity > self.messages.len() {
            return 0;
        }
        let Some(queue) = self.next_handle() else { return 0 };
        self.capacity = capacity;
        self.last_message = PostStamp::default();
        self.queue = queue;
        queue
    }

    pub fn destroy_queue(&mut self, queue: u32) -> bool {
        if queue == 0 || queue != self.queue {
            return false;
        }
        self.queue = 0;
        self.len = 0;
        true
    }

    pub fn post(&mut self, queue: u32, id: u16, param1: u32, param2: u32, stamp: PostStamp) -> bool {
        if queue == 0 || queue != self.queue || self.len == self.capacity {
            return false;
        }
        self.messages[self.len] = Message {
            window: 0, id: u32::from(id), param1, param2, time: stamp.time, x: stamp.x, y: stamp.y,
        };
        self.len += 1;
        true
    }

    pub fn peek(&mut self, anchor: u32, window: u32, first: u16, last: u16, flags: u32) -> Option<Message> {
        if anchor == 0 || anchor != self.anchor || self.queue == 0 || window != 0 {
            return None;
        }
        let index = self.messages[..self.len].iter().position(|message| {
            let id = message.id as u16;
            match (first, last) {
                (0, 0) => true,
                (a, b) if a > b => id < b || id > a,
                (a, b) => (a..=b).contains(&id),
            }
        })?;
        let message = self.messages[index];
        self.last_message = PostStamp { time: message.time, x: message.x, y: message.y };
        if flags & PM_REMOVE != 0 {
            self.messages.copy_within(index + 1..self.len, index);
            self.len -= 1;
        }
        Some(message)
    }

    pub fn last_message(&self, anchor: u32) -> Option<PostStamp> {
        (self.queue != 0 && anchor == self.anchor).then_some(self.last_message)
    }
}

/// Shared dispatch layout for the native DLL and its POSIX loader.
#[repr(C)]
pub struct QueueApi {
    pub initialize: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub terminate: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub create: extern "C" fn(&mut Thread<'_>, u32, i32) -> u32,
    pub destroy: extern "C" fn(&mut Thread<'_>, u32) -> u32,
    pub post: extern "C" fn(&mut Thread<'_>, u32, u16, u32, u32, &PostStamp) -> u32,
    pub peek: extern "C" fn(&mut Thread<'_>, u32, Option<&mut Message>, u32, u16, u16, u32) -> u32,
    pub query_pos: extern "C" fn(&Thread<'_>, u32, Option<&mut Point>) -> u32,
    pub query_time: extern "C" fn(&Thread<'_>, u32) -> u32,
}
