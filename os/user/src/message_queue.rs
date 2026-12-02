//! XSI message-queue state used by the user-space POSIX service.
//!
//! A receive commits after its delivery port accepts the message. An empty
//! selection or exhausted queue capacity can be retried by the service.

use crate::{E2BIG, EACCES, EAGAIN, EEXIST, EINVAL, ENOENT, ENOSPC, EPERM};

pub const IPC_PRIVATE: i32 = 0;
pub const IPC_CREAT: u32 = 0o1000;
pub const IPC_EXCL: u32 = 0o2000;
pub const ENOMSG: u32 = 42;
pub const EIDRM: u32 = 43;
pub const MESSAGE_BYTES_MAX: usize = dcpu32_os_abi::IO_BUFFER_MAX - 2 * size_of::<i32>();
pub const DEFAULT_QUEUE_BYTES: u32 = 16_384;

const QUEUES: usize = 8;
const MESSAGES: usize = u16::BITS as usize;
const QUEUE_BYTES_MAX: u32 = (MESSAGES * MESSAGE_BYTES_MAX) as u32;
const READ: u32 = 4;
const WRITE: u32 = 2;

/// Identity and time supplied by the POSIX adapter for an authenticated request.
#[derive(Clone, Copy)]
pub struct Caller {
    pub pid: i32,
    pub effective_uid: u32,
    pub effective_gid: u32,
    pub now: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct QueuePermissions {
    pub owner: u32,
    pub group: u32,
    pub creator: u32,
    pub creator_group: u32,
    pub mode: u32,
}

impl QueuePermissions {
    fn can_administer(self, caller: Caller) -> bool {
        caller.effective_uid == 0 || self.user_matches(caller)
    }

    fn user_matches(self, caller: Caller) -> bool {
        caller.effective_uid == self.owner || caller.effective_uid == self.creator
    }

    fn require(self, caller: Caller, rights: u32) -> Result<(), u32> {
        if caller.effective_uid == 0 {
            return Ok(());
        }
        let shift = if self.user_matches(caller) {
            6
        } else if caller.effective_gid == self.group || caller.effective_gid == self.creator_group {
            3
        } else {
            0
        };
        if (self.mode >> shift) & rights == rights {
            Ok(())
        } else {
            Err(EACCES)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct QueueStatus {
    pub permissions: QueuePermissions,
    pub message_count: u32,
    pub byte_limit: u32,
    pub last_sender: i32,
    pub last_receiver: i32,
    reserved: u32,
    pub send_time: i64,
    pub receive_time: i64,
    pub change_time: i64,
}

pub(crate) const STATUS_BYTES: usize = 64;
const _: () = assert!(size_of::<QueueStatus>() == STATUS_BYTES);

impl QueueStatus {
    pub(crate) fn bytes(&self) -> &[u8] {
        // The layout has no implicit padding; the reserved word is initialized.
        unsafe { core::slice::from_raw_parts(core::ptr::from_ref(self).cast(), STATUS_BYTES) }
    }
}

struct Queue {
    id: i32,
    key: i32,
    status: QueueStatus,
    bytes: u32,
    order: [u8; MESSAGES],
}

impl Queue {
    fn insert(&mut self, slot: usize, length: usize, caller: Caller) {
        self.order[self.status.message_count as usize] = slot as u8;
        self.status.message_count += 1;
        self.bytes += length as u32;
        self.status.last_sender = caller.pid;
        self.status.send_time = caller.now;
    }

    fn remove(&mut self, index: usize, length: usize, caller: Caller) {
        let end = self.status.message_count as usize;
        self.order.copy_within(index + 1..end, index);
        self.status.message_count -= 1;
        self.bytes -= length as u32;
        self.status.last_receiver = caller.pid;
        self.status.receive_time = caller.now;
    }

    fn slots(&self) -> &[u8] {
        &self.order[..self.status.message_count as usize]
    }
}

struct Message {
    kind: i32,
    length: usize,
    bytes: [u8; MESSAGE_BYTES_MAX],
}

impl Message {
    const EMPTY: Self = Self { kind: 0, length: 0, bytes: [0; MESSAGE_BYTES_MAX] };
}

pub struct MessageQueues {
    queues: [Option<Queue>; QUEUES],
    messages: [Message; MESSAGES],
    used: u16,
    last_id: i32,
}

impl MessageQueues {
    pub const fn new() -> Self {
        Self {
            queues: [const { None }; QUEUES],
            messages: [const { Message::EMPTY }; MESSAGES],
            used: 0,
            last_id: 0,
        }
    }

    pub fn get(&mut self, key: i32, flags: u32, caller: Caller) -> Result<i32, u32> {
        if key != IPC_PRIVATE {
            if let Some(queue) = self.queues.iter().flatten().find(|queue| queue.key == key) {
                if flags & (IPC_CREAT | IPC_EXCL) == IPC_CREAT | IPC_EXCL {
                    return Err(EEXIST);
                }
                let requested = (flags | (flags >> 3) | (flags >> 6)) & (READ | WRITE);
                queue.status.permissions.require(caller, requested)?;
                return Ok(queue.id);
            }
            if flags & IPC_CREAT == 0 {
                return Err(ENOENT);
            }
        }
        let slot = self.queues.iter_mut().find(|queue| queue.is_none()).ok_or(ENOSPC)?;
        let id = self.last_id.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Queue {
            id,
            key,
            status: QueueStatus {
                permissions: QueuePermissions {
                    owner: caller.effective_uid,
                    group: caller.effective_gid,
                    creator: caller.effective_uid,
                    creator_group: caller.effective_gid,
                    mode: flags & 0o777,
                },
                message_count: 0,
                byte_limit: DEFAULT_QUEUE_BYTES,
                last_sender: 0,
                last_receiver: 0,
                reserved: 0,
                send_time: 0,
                receive_time: 0,
                change_time: caller.now,
            },
            bytes: 0,
            order: [0; MESSAGES],
        });
        self.last_id = id;
        Ok(id)
    }

    pub fn status(&self, id: i32, caller: Caller) -> Result<QueueStatus, u32> {
        let queue = self.queues[self.queue_index(id)?].as_ref().unwrap();
        queue.status.permissions.require(caller, READ)?;
        Ok(queue.status)
    }

    pub fn set(
        &mut self, id: i32, caller: Caller, owner: u32, group: u32, mode: u32, byte_limit: u32,
    ) -> Result<(), u32> {
        let index = self.queue_index(id)?;
        let status = &mut self.queues[index].as_mut().unwrap().status;
        if !status.permissions.can_administer(caller)
            || (byte_limit > status.byte_limit && caller.effective_uid != 0)
        {
            return Err(EPERM);
        }
        if byte_limit > QUEUE_BYTES_MAX {
            return Err(EINVAL);
        }
        status.permissions.owner = owner;
        status.permissions.group = group;
        status.permissions.mode = mode & 0o777;
        status.byte_limit = byte_limit;
        status.change_time = caller.now;
        Ok(())
    }

    pub fn destroy(&mut self, id: i32, caller: Caller) -> Result<(), u32> {
        let index = self.queue_index(id)?;
        let queue = self.queues[index].as_ref().unwrap();
        if !queue.status.permissions.can_administer(caller) {
            return Err(EPERM);
        }
        for &slot in queue.slots() {
            self.used &= !(1 << slot);
        }
        self.queues[index] = None;
        Ok(())
    }

    pub fn send(&mut self, id: i32, caller: Caller, kind: i32, bytes: &[u8]) -> Result<(), u32> {
        self.send_with(id, caller, kind, bytes, || Ok(()))
    }

    pub(crate) fn send_with(
        &mut self, id: i32, caller: Caller, kind: i32, bytes: &[u8],
        confirm: impl FnOnce() -> Result<(), u32>,
    ) -> Result<(), u32> {
        let index = self.queue_index(id)?;
        let queue = self.queues[index].as_mut().unwrap();
        if kind <= 0 || bytes.len() > MESSAGE_BYTES_MAX {
            return Err(EINVAL);
        }
        queue.status.permissions.require(caller, WRITE)?;
        let length = bytes.len() as u32;
        if self.used == u16::MAX || queue.bytes >= queue.status.byte_limit
            || queue.bytes + length > queue.status.byte_limit
        {
            return Err(EAGAIN);
        }
        confirm()?;
        let slot = self.used.trailing_ones() as usize;
        let message = &mut self.messages[slot];
        message.kind = kind;
        message.length = bytes.len();
        message.bytes[..bytes.len()].copy_from_slice(bytes);
        self.used |= 1 << slot;
        queue.insert(slot, bytes.len(), caller);
        Ok(())
    }

    pub fn receive(
        &mut self, id: i32, caller: Caller, requested: i32, capacity: usize, truncate: bool,
        deliver: impl FnOnce(i32, &[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let queue_index = self.queue_index(id)?;
        let queue = self.queues[queue_index].as_mut().unwrap();
        queue.status.permissions.require(caller, READ)?;
        let mut entries = queue.slots().iter().map(|&slot| slot as usize).enumerate();
        let kind = |&(_, slot): &(usize, usize)| self.messages[slot].kind;
        let selected = match requested {
            0 => entries.next(),
            1.. => entries.find(|entry| kind(entry) == requested),
            _ => entries.filter(|entry| kind(entry) as u32 <= requested.unsigned_abs()).min_by_key(kind),
        };
        let (index, slot) = selected.ok_or(ENOMSG)?;
        let message = &self.messages[slot];
        if message.length > capacity && !truncate {
            return Err(E2BIG);
        }
        let copied = message.length.min(capacity);
        deliver(message.kind, &message.bytes[..copied])?;
        queue.remove(index, message.length, caller);
        self.used &= !(1 << slot);
        Ok(copied)
    }

    fn queue_index(&self, id: i32) -> Result<usize, u32> {
        self.queues.iter().position(|queue| queue.as_ref().is_some_and(|queue| queue.id == id)).ok_or(EINVAL)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EIO;

    const OWNER: Caller = Caller { pid: 14, effective_uid: 1000, effective_gid: 200, now: 101 };
    const GROUP: Caller = Caller { pid: 15, effective_uid: 1001, effective_gid: 200, now: 102 };
    const OTHER: Caller = Caller { pid: 16, effective_uid: 1002, effective_gid: 300, now: 103 };
    const ROOT: Caller = Caller { pid: 1, effective_uid: 0, effective_gid: 0, now: 104 };

    #[test]
    fn key_lookup_uses_permissions_and_private_creates_distinct_queues() {
        let mut queues = MessageQueues::new();
        assert_eq!(queues.get(17, 0, OWNER), Err(ENOENT));
        let id = queues.get(17, IPC_CREAT | 0o640, OWNER).unwrap();
        assert_eq!(queues.get(17, IPC_CREAT | IPC_EXCL, OWNER), Err(EEXIST));
        assert_eq!(queues.get(17, 0o400, GROUP), Ok(id));
        assert_eq!(queues.get(17, 0o020, GROUP), Err(EACCES));
        assert_eq!(queues.get(17, 0o004, OTHER), Err(EACCES));
        assert_eq!(queues.get(17, 0, OTHER), Ok(id));
        assert_eq!(queues.status(id, GROUP).unwrap(), QueueStatus {
            permissions: QueuePermissions { owner: 1000, group: 200, creator: 1000, creator_group: 200, mode: 0o640 },
            message_count: 0, byte_limit: DEFAULT_QUEUE_BYTES, last_sender: 0, last_receiver: 0, reserved: 0,
            send_time: 0, receive_time: 0, change_time: OWNER.now,
        });
        let private = queues.get(IPC_PRIVATE, 0, OWNER).unwrap();
        assert_ne!(queues.get(IPC_PRIVATE, 0, OWNER), Ok(private));
    }

    #[test]
    fn receive_selection_preserves_fifo_for_equal_types() {
        let mut queues = MessageQueues::new();
        let id = queues.get(IPC_PRIVATE, 0o640, OWNER).unwrap();
        for (kind, bytes) in [(7, b"a"), (3, b"b"), (3, b"c"), (1, b"d"), (6, b"e")] {
            queues.send(id, OWNER, kind, bytes).unwrap();
        }
        for (selector, kind, bytes) in [(7, 7, b"a"), (-4, 1, b"d"), (i32::MIN, 3, b"b"), (0, 3, b"c"), (0, 6, b"e")] {
            assert_eq!(queues.receive(id, GROUP, selector, 1, false, |actual, data| {
                assert_eq!((actual, data), (kind, bytes.as_slice()));
                Ok(())
            }), Ok(1));
        }
        assert_eq!(queues.receive(id, GROUP, 0, 0, false, |_, _| unreachable!()), Err(ENOMSG));
        let status = queues.status(id, OWNER).unwrap();
        assert_eq!(status.message_count, 0);
        assert_eq!((status.last_sender, status.send_time), (OWNER.pid, OWNER.now));
        assert_eq!((status.last_receiver, status.receive_time), (GROUP.pid, GROUP.now));
    }

    #[test]
    fn receive_failure_preserves_message_and_truncation_consumes_all_bytes() {
        let mut queues = MessageQueues::new();
        let id = queues.get(IPC_PRIVATE, 0o600, OWNER).unwrap();
        queues.set(id, OWNER, 1000, 200, 0o600, 4).unwrap();
        queues.send(id, OWNER, 2, b"abcd").unwrap();
        let before = queues.status(id, OWNER).unwrap();
        assert_eq!(queues.receive(id, OWNER, 2, 3, false, |_, _| unreachable!()), Err(E2BIG));
        assert_eq!(queues.receive(id, OWNER, 2, 1, true, |_, _| Err(EIO)), Err(EIO));
        assert_eq!(queues.status(id, OWNER), Ok(before));
        assert_eq!(queues.send(id, OWNER, 1, b"x"), Err(EAGAIN));
        assert_eq!(queues.receive(id, OWNER, 2, 1, true, |kind, bytes| {
            assert_eq!((kind, bytes), (2, &b"a"[..]));
            Ok(())
        }), Ok(1));
        assert_eq!(queues.send(id, OWNER, 2, b"abcd"), Ok(()));
    }

    #[test]
    fn owner_and_creator_can_administer_but_only_root_can_raise_quota() {
        let mut queues = MessageQueues::new();
        let id = queues.get(IPC_PRIVATE, 0o640, OWNER).unwrap();
        queues.set(id, OWNER, OTHER.effective_uid, OTHER.effective_gid, 0o640, 3).unwrap();
        assert_eq!(queues.status(id, GROUP).unwrap().permissions.creator_group, GROUP.effective_gid);
        assert_eq!(queues.set(id, OTHER, 1002, 300, 0o640, 4), Err(EPERM));
        assert_eq!(queues.set(id, GROUP, 1002, 300, 0o640, 2), Err(EPERM));
        assert_eq!(queues.destroy(id, GROUP), Err(EPERM));
        queues.set(id, ROOT, 1002, 300, 0o600, 4).unwrap();
        assert_eq!(queues.status(id, GROUP), Err(EACCES));
        assert_eq!(queues.status(id, OWNER).unwrap().change_time, ROOT.now);
        assert_eq!(queues.send(id, GROUP, 1, b""), Err(EACCES));
        queues.destroy(id, OWNER).unwrap();
        assert_eq!(queues.status(id, OTHER), Err(EINVAL));
    }

    #[test]
    fn bound_global_message_slots_even_for_empty_payloads_and_reclaim_on_removal() {
        let mut queues = MessageQueues::new();
        let filled = queues.get(91, IPC_CREAT | 0o600, OWNER).unwrap();
        let other = queues.get(IPC_PRIVATE, 0o600, OWNER).unwrap();
        for _ in 0..MESSAGES {
            queues.send(filled, OWNER, 1, b"").unwrap();
        }
        assert_eq!(queues.send(other, OWNER, 1, b""), Err(EAGAIN));
        assert_eq!(queues.send(other, OWNER, 0, b""), Err(EINVAL));
        assert_eq!(queues.receive(filled, OWNER, 0, 0, false, |_, bytes| {
            assert!(bytes.is_empty());
            Ok(())
        }), Ok(0));
        queues.send(other, OWNER, 1, b"").unwrap();
        queues.destroy(filled, OWNER).unwrap();
        assert_eq!(queues.send(filled, OWNER, 1, b""), Err(EINVAL));
        assert_ne!(queues.get(91, IPC_CREAT | 0o600, OWNER), Ok(filled));
        queues.send(other, OWNER, 1, b"okay").unwrap();
    }

    #[test]
    fn queue_capacity_and_message_size_limits_are_checked() {
        let mut queues = MessageQueues::new();
        let first = queues.get(IPC_PRIVATE, 0o600, OWNER).unwrap();
        for _ in 1..QUEUES {
            queues.get(IPC_PRIVATE, 0o600, OWNER).unwrap();
        }
        assert_eq!(queues.get(IPC_PRIVATE, 0o600, OWNER), Err(ENOSPC));
        assert_eq!(queues.send(first, OWNER, 2, &[0; MESSAGE_BYTES_MAX + 1]), Err(EINVAL));
        assert_eq!(queues.send(first, OWNER, 2, &[0; MESSAGE_BYTES_MAX]), Ok(()));
        queues.set(first, OWNER, 1000, 200, 0o600, 0).unwrap();
        assert_eq!(queues.send(first, OWNER, 2, b""), Err(EAGAIN));
        assert_eq!(queues.receive(first, OWNER, 0, 0, true, |_, _| Ok(())), Ok(0));
        assert_eq!(queues.send(first, OWNER, 2, b""), Err(EAGAIN));
    }
}
