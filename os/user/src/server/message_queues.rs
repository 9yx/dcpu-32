//! Transport adapter for System V message queues in the POSIX service.
use crate::{
    credentials::Credentials,
    ipc_status::{Entry, WAIT_RECEIVE, WAIT_SEND},
    message_queue::{Caller, MessageQueues, EIDRM, ENOMSG, MESSAGE_BYTES_MAX, STATUS_BYTES},
    protocol::*,
    stat::Timespec,
    EAGAIN, EINVAL,
};
use dcpu32_os_abi::{task_slot, IO_BUFFER_MAX, MAX_TASKS};
use dcpu32_os_abi::process::TaskMask;

const SEND_HEADER: usize = 8;
const RECEIVE_HEADER: usize = 12;

#[derive(Clone, Copy)]
enum Operation {
    Send { id: i32, kind: i32, length: usize },
    Receive { id: i32, kind: i32, capacity: usize, truncate: bool },
}

#[derive(Clone, Copy)]
struct Wait {
    endpoint: u32,
    process: u32,
    operation: Operation,
}

pub struct MessageQueueService {
    queues: MessageQueues,
    pending: [Option<Wait>; MAX_TASKS],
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
            for wait in self.pending.iter().flatten() {
                match wait.operation {
                    Operation::Send { id, .. } if id == entry.id => entry.flags |= WAIT_SEND,
                    Operation::Receive { id, .. } if id == entry.id => entry.flags |= WAIT_RECEIVE,
                    _ => {}
                }
            }
            emit(entry);
        })
    }

    pub(super) fn waiting(&self, slot: usize) -> Option<(u32, u32)> {
        self.pending[slot].map(|wait| (wait.endpoint, wait.process))
    }

    pub(super) fn cancel(&mut self, endpoint: u32) -> bool {
        let Some(slot) = task_slot(endpoint).filter(|&slot| {
            self.pending[slot].is_some_and(|wait| wait.endpoint == endpoint)
        }) else { return false };
        self.pending[slot] = None;
        true
    }

    pub(super) fn cancel_process(&mut self, process: u32) -> TaskMask {
        let mut removed = 0;
        for (slot, pending) in self.pending.iter_mut().enumerate() {
            if pending.is_some_and(|wait| wait.process == process) {
                *pending = None;
                removed |= 1 << slot;
            }
        }
        removed
    }

    fn caller(&self, pid: u32, credentials: Credentials) -> Caller {
        Caller {
            privileged: credentials.privileged(),
            pid: pid as i32,
            effective_uid: credentials.user.effective,
            effective_gid: credentials.group.effective,
            now: (self.clock)().map_or(0, |time| time.tv_sec),
        }
    }

    pub(super) fn request(
        &mut self, slot: usize, endpoint: u32, process: u32, credentials: Credentials, request: Message,
        read: fn(u32, &mut [u8]) -> Result<(), u32>, write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let caller = self.caller(process, credentials);
        let [header, argument, value, capacity] = request;
        if matches!(header & 0xffff, SYSV_MSG_SEND | SYSV_MSG_RECEIVE) {
            let (operation, flags) = match self.read_operation(slot, endpoint, request, read) {
                Ok(request) => request,
                Err(errno) => return Some(reply(Err(errno))),
            };
            let wait = Wait { endpoint, process, operation };
            let result = self.attempt(slot, caller, wait, flags & SYSV_NOWAIT != 0, None, write);
            if result.is_none() {
                self.pending[slot] = Some(wait);
            }
            return result;
        }
        let id = argument as i32;
        let result = match header {
            SYSV_MSG_GET if capacity == 0 => self.queues.get(id, value, caller).map(|id| id as usize),
            SYSV_MSG_REMOVE if value == 0 && capacity == 0 => self.queues.destroy(id, caller).map(|()| 0),
            SYSV_MSG_STATUS if value == 0 && capacity as usize == STATUS_BYTES => {
                self.queues.status(id, caller).and_then(|status| write(endpoint, status.bytes())).map(|()| STATUS_BYTES)
            }
            SYSV_MSG_SET if value == 0 && capacity == 16 => {
                let mut bytes = [0; 16];
                read(endpoint, &mut bytes).and_then(|()| {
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
        &mut self, slot: usize, credentials: Credentials, mut admit: impl FnMut() -> bool,
        write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let wait = self.pending[slot]?;
        let caller = self.caller(wait.process, credentials);
        let result = self.attempt(slot, caller, wait, false, Some(&mut admit), write)?;
        self.pending[slot] = None;
        Some(result)
    }

    fn attempt(
        &mut self, slot: usize, caller: Caller, wait: Wait, nowait: bool,
        mut admit: Option<&mut dyn FnMut() -> bool>, write: fn(u32, &[u8]) -> Result<(), u32>,
    ) -> Option<Message> {
        let deferred = admit.is_some();
        let mut transfer_started = false;
        let mut begin_transfer = || {
            transfer_started = true;
            if admit.as_mut().is_none_or(|admit| admit()) { Ok(()) } else { Err(EAGAIN) }
        };
        let (unavailable, result) = match wait.operation {
            Operation::Send { id, kind, length } => {
                let input = &self.input[slot][SEND_HEADER..length];
                // A deferred copy succeeds only while the caller still owns
                // an active grant. Publish the message only after that check.
                let result = self.queues.send_with(id, caller, kind, input, || {
                    begin_transfer()?;
                    write(wait.endpoint, &[0])
                });
                (EAGAIN, result.map(|()| 0))
            }
            Operation::Receive { id, kind, capacity, truncate } => {
                let output = &mut self.input[slot];
                let result = self.queues.receive(id, caller, kind, capacity, truncate, |kind, bytes| {
                    begin_transfer()?;
                    output[..4].copy_from_slice(&kind.to_le_bytes());
                    output[4..4 + bytes.len()].copy_from_slice(bytes);
                    write(wait.endpoint, &output[..4 + bytes.len()])
                });
                (ENOMSG, result)
            }
        };
        match result {
            Err(EAGAIN) if deferred && transfer_started => None,
            Err(errno) if !transfer_started && !nowait && errno == unavailable => None,
            // Terminal errors can be ready without reaching the transfer callback.
            _ if !transfer_started && admit.is_some_and(|admit| !admit()) => None,
            Err(EINVAL) if deferred && !transfer_started => Some(reply(Err(EIDRM))),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{archive::NoDisk, server::Server};
    use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

    #[test]
    fn deferred_queue_receive_requires_budget_and_a_live_grant() {
        static ID: AtomicU32 = AtomicU32::new(0);
        static ADMITTED: AtomicBool = AtomicBool::new(false);
        static INTERRUPTED: AtomicBool = AtomicBool::new(false);
        static SELECTIONS: AtomicU32 = AtomicU32::new(0);
        static RELEASES: AtomicU32 = AtomicU32::new(0);
        static DELIVERIES: AtomicU32 = AtomicU32::new(0);

        let mut queues = MessageQueueService::new(|| Ok(Timespec::default()));
        let mut server = Server::with_disk(NoDisk, |_, _| unreachable!())
            .with_input_copy(|endpoint, input| {
                input[..4].copy_from_slice(&ID.load(Relaxed).to_le_bytes());
                match endpoint {
                    1 => input[4..].copy_from_slice(&[7, 0, 0, 0, b'x']),
                    3 => input[4..].copy_from_slice(&[7, 0, 0, 0, 1, 0, 0, 0]),
                    _ => unreachable!(),
                }
                Ok(())
            })
            .with_buffer_copy(|endpoint, bytes| match endpoint {
                1 => {
                    assert_eq!(bytes, &[0]);
                    Ok(())
                }
                3 => {
                    assert_eq!(bytes, &[7, 0, 0, 0, b'x']);
                    DELIVERIES.fetch_add(1, Relaxed);
                    if INTERRUPTED.load(Relaxed) { Err(EAGAIN) } else { Ok(()) }
                }
                _ => unreachable!(),
            })
            .with_deferred_cpu_client(|endpoint| {
                if endpoint == 0 {
                    RELEASES.fetch_add(1, Relaxed);
                    return true;
                }
                assert_eq!(endpoint, 3);
                SELECTIONS.fetch_add(1, Relaxed);
                ADMITTED.load(Relaxed)
            });
        server.install_message_queues(&mut queues);
        let call = |server: &mut Server<'_, NoDisk>, endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| unreachable!(), |_| unreachable!())
        };
        let Some([0, id, 0, 0]) = call(&mut server, 1, [SYSV_MSG_GET, 0, 0o600, 0]) else {
            panic!("queue creation failed");
        };
        ID.store(id, Relaxed);
        let receive = [SYSV_MSG_RECEIVE, 12, 0, 12];
        assert_eq!(call(&mut server, 3, receive), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 0);

        assert_eq!(call(&mut server, 1, [SYSV_MSG_SEND, 9, 0, 9]), Some([0; 4]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 1);
        assert_eq!(DELIVERIES.load(Relaxed), 0);

        ADMITTED.store(true, Relaxed);
        INTERRUPTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(RELEASES.load(Relaxed), 1);
        assert_eq!(DELIVERIES.load(Relaxed), 1);
        INTERRUPTED.store(false, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [0, 1, 0, 0])));
        assert_eq!(DELIVERIES.load(Relaxed), 2);

        assert_eq!(call(&mut server, 3, receive), None);
        assert_eq!(call(&mut server, 1, [SYSV_MSG_REMOVE, id, 0, 0]), Some([0; 4]));
        ADMITTED.store(false, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        ADMITTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [EIDRM, 0, 0, 0])));
        assert_eq!(DELIVERIES.load(Relaxed), 2);
    }
}
