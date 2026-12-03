//! Transport adapter for System V message queues in the POSIX service.
use crate::{
    credentials::Credentials,
    ipc_status::{Entry, WAIT_RECEIVE, WAIT_SEND},
    message_queue::{Caller, MessageQueues, EIDRM, ENOMSG, MESSAGE_BYTES_MAX, STATUS_BYTES},
    protocol::*,
    stat::Timespec,
    EAGAIN, EINVAL,
};
use dcpu32_os_abi::{IO_BUFFER_MAX, MAX_TASKS};

const SEND_HEADER: usize = 8;
const RECEIVE_HEADER: usize = 12;

#[derive(Clone, Copy)]
enum Operation {
    Send { id: i32, kind: i32, length: usize },
    Receive { id: i32, kind: i32, capacity: usize, truncate: bool },
}

pub struct MessageQueueService {
    queues: MessageQueues,
    pending: [Option<Operation>; MAX_TASKS],
    input: [[u8; IO_BUFFER_MAX]; MAX_TASKS],
    clock: fn() -> Result<Timespec, u32>,
}

impl MessageQueueService {
    pub const fn new(clock: fn() -> Result<Timespec, u32>) -> Self {
        Self {
            queues: MessageQueues::new(),
            pending: [None; MAX_TASKS],
            input: [[0; IO_BUFFER_MAX]; MAX_TASKS],
            clock,
        }
    }

    pub(super) fn handles(op: u32) -> bool {
        (SYSV_MSG_GET..=SYSV_MSG_RECEIVE).contains(&op)
    }

    pub(super) fn report(&self, pid: u32, credentials: Credentials, mut emit: impl FnMut(Entry)) -> bool {
        self.queues.report(self.caller(pid, credentials), |mut entry| {
            for operation in self.pending.iter().flatten() {
                match *operation {
                    Operation::Send { id, .. } if id == entry.id => entry.flags |= WAIT_SEND,
                    Operation::Receive { id, .. } if id == entry.id => entry.flags |= WAIT_RECEIVE,
                    _ => {}
                }
            }
            emit(entry);
        })
    }

    pub(super) fn has_wait(&self, slot: usize) -> bool {
        self.pending[slot].is_some()
    }

    pub(super) fn cancel(&mut self, slot: usize) -> bool {
        self.pending[slot].take().is_some()
    }

    fn caller(&self, pid: u32, credentials: Credentials) -> Caller {
        Caller {
            pid: pid as i32,
            effective_uid: credentials.user.effective,
            effective_gid: credentials.group.effective,
            now: (self.clock)().map_or(0, |time| time.tv_sec),
        }
    }

    pub(super) fn request(
        &mut self, slot: usize, pid: u32, credentials: Credentials, request: Message,
        read: fn(u32, &mut [u8]) -> Result<(), u32>, write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let caller = self.caller(pid, credentials);
        let [header, argument, value, capacity] = request;
        if matches!(header & 0xffff, SYSV_MSG_SEND | SYSV_MSG_RECEIVE) {
            let (operation, flags) = match self.read_operation(slot, pid, request, read) {
                Ok(request) => request,
                Err(errno) => return Some(reply(Err(errno))),
            };
            let result = self.attempt(slot, caller, operation, flags & SYSV_NOWAIT != 0, false, write);
            if result.is_none() {
                self.pending[slot] = Some(operation);
            }
            return result;
        }
        let id = argument as i32;
        let result = match header {
            SYSV_MSG_GET if capacity == 0 => self.queues.get(id, value, caller).map(|id| id as usize),
            SYSV_MSG_REMOVE if value == 0 && capacity == 0 => self.queues.destroy(id, caller).map(|()| 0),
            SYSV_MSG_STATUS if value == 0 && capacity as usize == STATUS_BYTES => {
                self.queues.status(id, caller).and_then(|status| write(pid, status.bytes())).map(|()| STATUS_BYTES)
            }
            SYSV_MSG_SET if value == 0 && capacity == 16 => {
                let mut bytes = [0; 16];
                read(pid, &mut bytes).and_then(|()| {
                    let [owner, group, mode, limit] = core::array::from_fn(|i| word(&bytes, i * 4));
                    self.queues.set(id, caller, owner, group, mode, limit)
                }).map(|()| 0)
            }
            _ => Err(EINVAL),
        };
        Some(reply(result))
    }

    fn read_operation(
        &mut self, slot: usize, pid: u32, request: Message,
        read: fn(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<(Operation, u32), u32> {
        let [header, length, _, capacity] = request;
        let flags = header >> 16;
        let length = length as usize;
        let capacity = capacity as usize;
        if length > capacity || capacity > IO_BUFFER_MAX {
            return Err(EINVAL);
        }
        let input = &mut self.input[slot][..length];
        let operation = match header & 0xffff {
            SYSV_MSG_SEND if length >= SEND_HEADER && flags & !SYSV_NOWAIT == 0 => {
                read(pid, input)?;
                Operation::Send { id: word(input, 0) as i32, kind: word(input, 4) as i32, length }
            }
            SYSV_MSG_RECEIVE if length == RECEIVE_HEADER && flags & !(SYSV_NOWAIT | SYSV_NOERROR) == 0 => {
                read(pid, input)?;
                let requested = word(input, 8) as usize;
                if requested > MESSAGE_BYTES_MAX || requested + 4 > capacity {
                    return Err(EINVAL);
                }
                Operation::Receive {
                    id: word(input, 0) as i32, kind: word(input, 4) as i32,
                    capacity: requested, truncate: flags & SYSV_NOERROR != 0,
                }
            }
            _ => return Err(EINVAL),
        };
        Ok((operation, flags))
    }

    pub(super) fn resume(
        &mut self, slot: usize, pid: u32, credentials: Credentials,
        write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let operation = self.pending[slot]?;
        let caller = self.caller(pid, credentials);
        let result = self.attempt(slot, caller, operation, false, true, write)?;
        self.pending[slot] = None;
        Some(result)
    }

    fn attempt(
        &mut self, slot: usize, caller: Caller, operation: Operation, nowait: bool, deferred: bool,
        write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let mut copied = false;
        let mut deliver = |bytes: &[u8]| {
            copied = true;
            write(caller.pid as u32, bytes)
        };
        let (unavailable, result) = match operation {
            Operation::Send { id, kind, length } => {
                let input = &self.input[slot][SEND_HEADER..length];
                // A deferred copy succeeds only while the caller still owns
                // an active grant. Publish the message only after that check.
                let result = self.queues.send_with(id, caller, kind, input, || deliver(&[0]));
                (EAGAIN, result.map(|()| 0))
            }
            Operation::Receive { id, kind, capacity, truncate } => {
                let output = &mut self.input[slot];
                let result = self.queues.receive(id, caller, kind, capacity, truncate, |kind, bytes| {
                    output[..4].copy_from_slice(&kind.to_le_bytes());
                    output[4..4 + bytes.len()].copy_from_slice(bytes);
                    deliver(&output[..4 + bytes.len()])
                });
                (ENOMSG, result)
            }
        };
        match result {
            Err(EAGAIN) if deferred && copied => None, // A pending cancellation owns the reply.
            Err(errno) if !copied && !nowait && errno == unavailable => None,
            Err(EINVAL) if deferred && !copied => Some(reply(Err(EIDRM))),
            result => Some(reply(result)),
        }
    }
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn reply(result: Result<usize, u32>) -> Message {
    match result {
        Ok(value) => [0, value as u32, 0, 0],
        Err(errno) => [errno, 0, 0, 0],
    }
}
