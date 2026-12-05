//! Presentation Manager queue records carried by the graphics 9P export.

pub const PATH: &[u8] = b"/dev/pmqueue";
pub const SEND_PATH: &[u8] = b"/dev/pmsend";
pub const PEEK: u32 = 0;
pub const GET: u32 = 1;
pub const WAIT: u32 = 2;
pub const DESTROY: u32 = 3;
pub const CREATE_WINDOW: u32 = 4;
pub const DESTROY_WINDOW: u32 = 5;
pub const SENT_ONLY: u32 = 6;
pub const REPLY_SENT: u32 = 7;
pub const MESSAGE_BYTES: usize = 28;
pub const SEND_BYTES: usize = 20;
pub const SEND_RESULT_BYTES: usize = 8;
pub const HWND_OBJECT: u32 = 2;

pub const fn bind(thread: u32, capacity: u32) -> [u8; 8] {
    let a = thread.to_le_bytes();
    let b = capacity.to_le_bytes();
    [a[0], a[1], a[2], a[3], b[0], b[1], b[2], b[3]]
}

pub const fn select(first: u16, last: u16, operation: u32) -> [u8; 8] {
    bind(first as u32 | ((last as u32) << 16), operation)
}

pub fn window_request(first: u16, last: u16, operation: u32, window: u32) -> [u8; 12] {
    let mut out = [0; 12];
    out[..8].copy_from_slice(&select(first, last, operation));
    out[8..].copy_from_slice(&window.to_le_bytes());
    out
}

pub fn post(queue: u32, id: u16, first: u32, second: u32) -> [u8; 16] {
    let mut out = [0; 16];
    for (field, value) in out.chunks_exact_mut(4).zip([queue, u32::from(id), first, second]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    out
}

pub fn post_window(window: u32, id: u16, first: u32, second: u32) -> [u8; 20] {
    let mut out = [0; 20];
    out[..16].copy_from_slice(&post(0, id, first, second));
    out[16..].copy_from_slice(&window.to_le_bytes());
    out
}

pub fn send_message(queue: u32, window: u32, id: u16, first: u32, second: u32) -> [u8; SEND_BYTES] {
    let mut out = post_window(window, id, first, second);
    out[..4].copy_from_slice(&queue.to_le_bytes());
    out
}

pub fn sent_reply(token: u32, result: u32) -> [u8; 12] {
    let mut out = window_request(0, 0, REPLY_SENT, result);
    out[..4].copy_from_slice(&token.to_le_bytes());
    out
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub window: u32,
    pub id: u32,
    pub first: u32,
    pub second: u32,
    pub time: u32,
    pub x: i32,
    pub y: i32,
}

impl Message {
    pub fn from_bytes(bytes: [u8; MESSAGE_BYTES]) -> Self {
        let fields = bytes.as_chunks::<4>().0;
        let word = |i: usize| u32::from_le_bytes(fields[i]);
        Self { window: word(0), id: word(1), first: word(2), second: word(3),
            time: word(4), x: word(5) as i32, y: word(6) as i32 }
    }

    fn write(self, bytes: &mut [u8; MESSAGE_BYTES]) {
        for (field, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip([
            self.window, self.id, self.first, self.second, self.time, self.x as u32, self.y as u32,
        ]) {
            *field = value.to_le_bytes();
        }
    }
}

use crate::{EAGAIN, EBADF, EBUSY, EINVAL, ENOENT, ENOSPC};

const QUEUES: usize = 24;
const MESSAGES: usize = 256;

#[derive(Clone, Copy)]
struct Selection {
    first: u16,
    last: u16,
    op: u32,
    window: u32,
}

impl Selection {
    fn matches(self, id: u16) -> bool {
        match (self.first, self.last) {
            (0, 0) => true,
            (first, last) if first > last => id < last || id > first,
            (first, last) => (first..=last).contains(&id),
        }
    }
}

#[derive(Clone, Copy)]
struct Queue {
    handle: u32,
    process: u32,
    thread: u32,
    capacity: usize,
    observed: u64,
    handle_pending: bool,
    window_reply: Option<u32>,
    selection: Option<Selection>,
}

#[derive(Clone, Copy)]
struct Queued {
    handle: u32,
    sequence: u64,
    message: Message,
}

pub(super) struct Queues {
    queues: [Option<Queue>; QUEUES],
    messages: [Option<Queued>; MESSAGES],
    len: usize,
    last_handle: u32,
    last_sequence: u64,
}

impl Queues {
    pub const fn new() -> Self {
        Self { queues: [None; QUEUES], messages: [None; MESSAGES], len: 0,
            last_handle: 0, last_sequence: 0 }
    }

    pub fn open(&mut self, process: u32) -> Result<u32, u32> {
        let slot = self.queues.iter_mut().find(|queue| queue.is_none()).ok_or(ENOSPC)?;
        let handle = self.last_handle.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Queue { handle, process, thread: 0, capacity: 0, observed: self.last_sequence,
            handle_pending: false, window_reply: None, selection: None });
        self.last_handle = handle;
        Ok(handle)
    }

    fn index(&self, handle: u32) -> Result<usize, u32> {
        self.queues.iter().position(|queue| queue.is_some_and(|queue| queue.handle == handle))
            .ok_or(EBADF)
    }

    pub fn close(&mut self, handle: u32) {
        if let Ok(index) = self.index(handle) {
            self.queues[index] = None;
            self.retain_messages(|record| record.handle != handle);
        }
    }

    fn retain_messages(&mut self, mut keep: impl FnMut(Queued) -> bool) {
        let mut end = 0;
        for queued in 0..self.len {
            if self.messages[queued].is_some_and(&mut keep) {
                self.messages[end] = self.messages[queued];
                end += 1;
            }
        }
        self.messages[end..self.len].fill(None);
        self.len = end;
    }

    pub fn discard_window(&mut self, window: u32) {
        self.retain_messages(|record| record.message.window != window);
    }

    pub fn reset_process(&mut self, process: u32) {
        for index in 0..self.queues.len() {
            if let Some(queue) = self.queues[index].filter(|queue| queue.process == process) {
                self.close(queue.handle);
            }
        }
    }

    pub fn owner_for_window_request(&self, handle: u32) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.thread == 0 || queue.handle_pending || queue.window_reply.is_some() {
            return Err(EINVAL);
        }
        Ok(queue.process)
    }

    pub fn bound_process(&self, handle: u32) -> Result<u32, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.thread == 0 || queue.handle_pending { return Err(ENOENT); }
        Ok(queue.process)
    }

    pub fn set_window_reply(&mut self, handle: u32, window: u32) {
        let slot = self.index(handle).unwrap();
        self.queues[slot].as_mut().unwrap().window_reply = Some(window);
    }

    pub fn request(&mut self, handle: u32, bytes: &[u8], window: u32) -> Result<usize, u32> {
        let [first, second] = bytes.as_chunks::<4>().0 else { return Err(EINVAL) };
        if bytes.len() != 8 { return Err(EINVAL); }
        let first = u32::from_le_bytes(*first);
        let second = u32::from_le_bytes(*second);
        let slot = self.index(handle)?;
        let mut queue = self.queues[slot].ok_or(EBADF)?;
        if queue.thread == 0 {
            if window != 0 || first == 0 || second > MESSAGES as u32 { return Err(EINVAL); }
            if self.queues.iter().flatten().any(|entry| entry.process == queue.process && entry.thread == first) {
                return Err(EBUSY);
            }
            let capacity = if second == 0 { 10 } else { second as usize };
            if self.queues.iter().flatten().map(|queue| queue.capacity).sum::<usize>() + capacity > MESSAGES {
                return Err(ENOSPC);
            }
            queue.thread = first;
            queue.capacity = capacity;
            queue.handle_pending = true;
        } else {
            if queue.handle_pending || queue.window_reply.is_some() { return Err(EINVAL); }
            if second == DESTROY && first == 0 && window == 0 {
                self.close(handle);
                return Ok(bytes.len());
            }
            if !matches!(second, PEEK | GET | WAIT | SENT_ONLY) {
                return Err(EINVAL);
            }
            queue.selection = Some(Selection { first: first as u16, last: (first >> 16) as u16, op: second, window });
        }
        self.queues[slot] = Some(queue);
        Ok(bytes.len())
    }

    pub fn post(&mut self, bytes: &[u8], target: Option<(u32, u32)>, time: u32, x: i32, y: i32) -> Result<usize, u32> {
        let [handle, id, first, second] = bytes.as_chunks::<4>().0 else { return Err(EINVAL) };
        if bytes.len() != 16 { return Err(EINVAL); }
        let (handle, window) = target.unwrap_or((u32::from_le_bytes(*handle), 0));
        let id = u32::from_le_bytes(*id);
        if id > u16::MAX as u32 { return Err(EINVAL); }
        let queue = self.queues[self.index(handle).map_err(|_| ENOENT)?].ok_or(ENOENT)?;
        if queue.thread == 0 || queue.handle_pending { return Err(ENOENT); }
        if self.messages[..self.len].iter().flatten().filter(|record| record.handle == handle).count() == queue.capacity {
            return Err(EAGAIN);
        }
        let sequence = self.last_sequence.checked_add(1).ok_or(ENOSPC)?;
        self.messages[self.len] = Some(Queued { handle, sequence, message: Message {
            window, id, first: u32::from_le_bytes(*first), second: u32::from_le_bytes(*second), time, x, y,
        } });
        self.len += 1;
        self.last_sequence = sequence;
        Ok(bytes.len())
    }

    fn matching(&self, queue: Queue, selection: Selection, in_window: impl Fn(u32, u32) -> bool) -> Option<usize> {
        if selection.op == SENT_ONLY { return None; }
        self.messages[..self.len].iter().position(|record| record.is_some_and(|record| {
            record.handle == queue.handle && selection.matches(record.message.id as u16)
                && (selection.window == 0 || in_window(selection.window, record.message.window))
                && (selection.op != WAIT || record.sequence > queue.observed)
        }))
    }

    pub fn dispatches_sent(&self, handle: u32) -> bool {
        self.index(handle).ok().and_then(|slot| self.queues[slot]).is_some_and(|queue| {
            queue.selection.is_some() && queue.window_reply.is_none()
        })
    }

    pub fn ready_bytes(&self, handle: u32, in_window: impl Fn(u32, u32) -> bool) -> Result<i64, u32> {
        let queue = self.queues[self.index(handle)?].ok_or(EBADF)?;
        if queue.handle_pending || queue.window_reply.is_some() { return Ok(4); }
        Ok(queue.selection.and_then(|selection| self.matching(queue, selection, in_window))
            .map_or(0, |_| MESSAGE_BYTES as i64))
    }

    pub fn read(&mut self, handle: u32, out: &mut [u8], in_window: impl Fn(u32, u32) -> bool) -> Result<usize, u32> {
        let slot = self.index(handle)?;
        let mut queue = self.queues[slot].ok_or(EBADF)?;
        if let Some(reply) = queue.window_reply.or(queue.handle_pending.then_some(handle)) {
            out.get_mut(..4).ok_or(EINVAL)?.copy_from_slice(&reply.to_le_bytes());
            queue.handle_pending = false;
            queue.window_reply = None;
            self.queues[slot] = Some(queue);
            return Ok(4);
        }
        let selection = queue.selection.ok_or(EINVAL)?;
        if selection.op == SENT_ONLY { return Err(EAGAIN); }
        let out: &mut [u8; MESSAGE_BYTES] = out.get_mut(..MESSAGE_BYTES).ok_or(EINVAL)?
            .try_into().map_err(|_| EINVAL)?;
        let matched = self.matching(queue, selection, in_window);
        if matched.is_some() || selection.op != WAIT {
            queue.observed = self.last_sequence;
            self.queues[slot] = Some(queue);
        }
        let index = matched.ok_or(EAGAIN)?;
        self.messages[index].ok_or(EBADF)?.message.write(out);
        if selection.op == GET {
            self.messages.copy_within(index + 1..self.len, index);
            self.len -= 1;
            self.messages[self.len] = None;
        }
        Ok(MESSAGE_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(queues: &mut Queues, pid: u32, thread: u32, capacity: u32) -> u32 {
        let queue = queues.open(pid).unwrap();
        assert_eq!(queues.request(queue, &bind(thread, capacity), 0), Ok(8));
        assert_eq!(queues.ready_bytes(queue, |_, _| false), Ok(4));
        let mut reply = [0; 4];
        assert_eq!(queues.read(queue, &mut reply, |_, _| false), Ok(4));
        assert_eq!(u32::from_le_bytes(reply), queue);
        queue
    }

    #[test]
    fn filter_wait_has_queue_wide_observation_and_keeps_old_posts() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 2);
        let other = bound(&mut queues, 1, 2, 1);
        let duplicate = queues.open(1).unwrap();
        assert_eq!(queues.request(duplicate, &bind(1, 2), 0), Err(EBUSY));
        let mut reply = [0; MESSAGE_BYTES];
        assert_eq!(queues.post(&post(queue, 20, 1, 2), None, 3, 4, 5), Ok(16));
        assert_eq!(queues.post(&post(other, 20, 8, 9), None, 10, 11, 12), Ok(16));
        queues.request(queue, &select(40, 40, PEEK), 0).unwrap();
        assert_eq!(queues.read(queue, &mut reply, |_, _| false), Err(EAGAIN));
        queues.request(queue, &select(20, 20, WAIT), 0).unwrap();
        assert_eq!(queues.ready_bytes(queue, |_, _| false), Ok(0));
        assert_eq!(queues.post(&post(queue, 20, 6, 7), None, 8, 9, 10), Ok(16));
        assert_eq!(queues.post(&post(queue, 21, 0, 0), None, 0, 0, 0), Err(EAGAIN));
        assert_eq!(queues.ready_bytes(queue, |_, _| false), Ok(MESSAGE_BYTES as i64));
        assert_eq!(queues.read(queue, &mut reply, |_, _| false), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(reply).first, 6);
        assert_eq!(queues.ready_bytes(queue, |_, _| false), Ok(0));
        queues.request(queue, &select(0, 0, GET), 0).unwrap();
        for expected in [1, 6] {
            assert_eq!(queues.read(queue, &mut reply, |_, _| false), Ok(MESSAGE_BYTES));
            assert_eq!(Message::from_bytes(reply).first, expected);
        }
        assert_eq!(queues.request(queue, &select(0, 0, DESTROY), 0), Ok(8));
        queues.close(queue);
        assert_eq!(queues.post(&post(queue, 20, 0, 0), None, 0, 0, 0), Err(ENOENT));
        assert_eq!(queues.open(1).map(|id| id > queue), Ok(true));
        queues.request(other, &select(0, 0, GET), 0).unwrap();
        assert_eq!(queues.read(other, &mut reply, |_, _| false), Ok(MESSAGE_BYTES));
        assert_eq!(Message::from_bytes(reply).first, 8);
        let unrelated = bound(&mut queues, 2, 1, 1);
        queues.reset_process(1);
        assert_eq!(queues.ready_bytes(other, |_, _| false), Err(EBADF));
        assert_eq!(queues.post(&post(unrelated, 20, 0, 0), None, 0, 0, 0), Ok(16));
    }

    #[test]
    fn polling_only_for_sent_calls_does_not_observe_posted_messages() {
        let mut queues = Queues::new();
        let queue = bound(&mut queues, 1, 1, 2);
        assert_eq!(queues.post(&post(queue, 20, 1, 2), None, 3, 4, 5), Ok(16));
        queues.request(queue, &select(0, 0, SENT_ONLY), 0).unwrap();
        assert_eq!(queues.read(queue, &mut [0; MESSAGE_BYTES], |_, _| false), Err(EAGAIN));
        queues.request(queue, &select(0, 0, WAIT), 0).unwrap();
        assert_eq!(queues.ready_bytes(queue, |_, _| false), Ok(MESSAGE_BYTES as i64));
    }
}
