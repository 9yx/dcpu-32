//! POSIX queue names use the temporary filesystem port.
use crate::{
    archive::BlockDevice, credentials::Credentials, filesystem::{FileSystem, Node, OpenTarget},
    named_message_queue::{Access, Attributes, DescriptionId, Event, Limits, NamedMessageQueues, Notification, QueueId, Sender, Transfer},
    pathname::named_object_name, protocol::*, tmpfs::{TmpNode, FILES, NAME_BYTES},
    EAGAIN, EBADF, EINVAL, EIO, EMFILE, ENAMETOOLONG, ENOENT, ESRCH, ETIMEDOUT,
    O_ACCMODE, O_CREAT, O_EXCL, O_NONBLOCK, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_os_abi::{IO_BUFFER_MAX, MAX_TASKS};

const DESCRIPTORS: usize = 8;
type Read = fn(u32, &mut [u8]) -> Result<(), u32>;
type Write = fn(u32, &[u8]) -> Result<(), u32>;

pub enum QueueSignal {
    Reserve,
    Release,
    Deliver { number: i32, value: u32, sender: u32, uid: u32 },
}

#[derive(Clone, Copy)]
enum Pending {
    Send(DescriptionId, u32, usize, usize),
    Receive(DescriptionId, usize),
}

#[derive(Clone, Copy)]
struct Wait {
    operation: Pending,
    deadline: Option<u64>,
}

pub struct NamedQueueService {
    queues: NamedMessageQueues,
    names: [Option<QueueId>; FILES],
    descriptors: [[Option<DescriptionId>; DESCRIPTORS]; MAX_TASKS],
    pending: [Option<Wait>; MAX_TASKS],
    bytes: [[u8; IO_BUFFER_MAX]; MAX_TASKS],
    realtime: fn() -> Result<u64, u32>,
    signal: fn(u32, QueueSignal) -> Result<(), u32>,
}

impl NamedQueueService {
    pub const fn new(realtime: fn() -> Result<u64, u32>) -> Self {
        Self {
            queues: NamedMessageQueues::new(), names: [None; FILES],
            descriptors: [[None; DESCRIPTORS]; MAX_TASKS], pending: [None; MAX_TASKS],
            bytes: [[0; IO_BUFFER_MAX]; MAX_TASKS],
            realtime, signal: |_, _| Err(crate::ENOSYS),
        }
    }

    pub const fn with_signal(mut self, signal: fn(u32, QueueSignal) -> Result<(), u32>) -> Self {
        self.signal = signal;
        self
    }

    pub(super) fn handles(op: u32) -> bool {
        (MQ_OPEN..=MQ_NOTIFY).contains(&op)
    }

    pub(super) fn has_wait(&self, slot: usize) -> bool {
        self.pending[slot].is_some()
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        self.pending.iter().flatten().filter_map(|wait| wait.deadline).min()
    }

    pub(super) fn cancel(&mut self, slot: usize) -> bool {
        self.pending[slot].take().is_some()
    }

    pub(super) fn close_all(&mut self, slot: usize, pid: u32) {
        self.cancel(slot);
        for id in self.descriptors[slot].iter_mut().filter_map(Option::take) {
            let registration = self.queues.close_registration(id, pid).expect("live queue description");
            Self::release_signal(self.signal, registration).expect("reserved queue signal");
        }
    }

    pub(super) fn inherit(&mut self, parent: usize, child: usize) -> Result<(), u32> {
        let descriptions = self.descriptors[parent];
        for id in descriptions.into_iter().flatten() {
            self.queues.inherit(id)?;
        }
        self.descriptors[child] = descriptions;
        Ok(())
    }

    pub(super) fn request<D: BlockDevice>(
        &mut self, fs: &mut FileSystem<'_, D>, slot: usize, pid: u32, credentials: &Credentials,
        [header, argument, value, capacity]: Message, live: u32, read: Read, write: Write,
    ) -> Option<Message> {
        if matches!(header, MQ_SEND | MQ_RECEIVE | MQ_TIMEDSEND | MQ_TIMEDRECEIVE) {
            return match self.read_transfer(slot, pid, header, argument as usize, capacity as usize, read) {
                Ok(operation) => self.transfer(slot, Sender { pid, uid: credentials.user.real }, operation, false, write),
                Err(error) => Some(reply(Err(error))),
            };
        }
        let result = match header {
            MQ_OPEN | MQ_UNLINK if value == 0 => {
                let mut bytes = [0; MQ_OPEN_HEADER + NAME_BYTES + 1];
                let Some(input) = bytes.get_mut(..capacity as usize).filter(|input| !input.is_empty()) else {
                    return Some(reply(Err(ENAMETOOLONG)));
                };
                read(pid, input).and_then(|()| {
                    if header == MQ_OPEN {
                        self.open(fs, slot, credentials, argument, input, live)
                    } else {
                        self.unlink(fs, credentials, input).map(|()| 0)
                    }
                })
            }
            MQ_CLOSE if value == 0 && capacity == 0 => self.close(slot, pid, argument).map(|()| 0),
            MQ_NOTIFY => self.notify(slot, pid, argument, value, capacity).map(|()| 0),
            MQ_GETATTR | MQ_SETATTR if value == 0 => self.attributes(slot, pid, header, argument, capacity, read, write),
            _ => Err(EINVAL),
        };
        Some(reply(result))
    }

    fn open<D: BlockDevice>(
        &mut self, fs: &mut FileSystem<'_, D>, slot: usize, credentials: &Credentials,
        flags: u32, input: &[u8], live: u32,
    ) -> Result<u32, u32> {
        if input.len() <= MQ_OPEN_HEADER || flags & !(3 | O_CREAT | O_EXCL | O_NONBLOCK) != 0 {
            return Err(EINVAL);
        }
        let access = match flags & O_ACCMODE {
            O_RDONLY => Access::Read, O_WRONLY => Access::Write, O_RDWR => Access::ReadWrite,
            _ => return Err(EINVAL),
        };
        let fd = self.descriptors[slot].iter().position(Option::is_none).ok_or(EMFILE)?;
        let nonblocking = flags & O_NONBLOCK != 0;
        let name = named_object_name(&input[MQ_OPEN_HEADER..])?;
        let found = fs.named_object_entry(TmpNode::MQUEUE_ROOT, name)?;
        let description = if found.parts().0.is_some() {
            let node = fs.open(found, credentials, flags, 0, || live, || Err(EINVAL))?;
            self.queues.open(self.queue_id(node)?, access, nonblocking)?
        } else {
            if flags & O_CREAT == 0 {
                return Err(ENOENT);
            }
            let limits = Limits { messages: word(input, 4) as usize, message_bytes: word(input, 8) as usize };
            let names = &mut self.names;
            self.queues.create(limits, access, nonblocking, |id| {
                let node = fs.open(found, credentials, flags | O_EXCL, word(input, 0), || live, || Err(EINVAL))?;
                let OpenTarget::File(Node::Tmp(node)) = node else { unreachable!("mqueue file") };
                names[node.0] = Some(id);
                Ok(())
            })?
        };
        self.descriptors[slot][fd] = Some(description);
        Ok(fd as u32)
    }

    fn queue_id(&self, node: OpenTarget) -> Result<QueueId, u32> {
        let OpenTarget::File(Node::Tmp(node)) = node else { return Err(EIO) };
        self.names.get(node.0).copied().flatten().ok_or(EIO)
    }

    fn unlink<D: BlockDevice>(
        &mut self, fs: &mut FileSystem<'_, D>, credentials: &Credentials, input: &[u8],
    ) -> Result<(), u32> {
        let name = named_object_name(input)?;
        let found = fs.named_object_entry(TmpNode::MQUEUE_ROOT, name)?;
        let Node::Tmp(node) = found.existing()? else { return Err(EIO) };
        let id = self.queue_id(OpenTarget::File(Node::Tmp(node)))?;
        fs.remove(found, credentials, false)?;
        self.names[node.0] = None;
        self.queues.unlink(id)
    }

    fn descriptor(&self, slot: usize, fd: u32) -> Result<DescriptionId, u32> {
        self.descriptors[slot].get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    fn close(&mut self, slot: usize, pid: u32, fd: u32) -> Result<(), u32> {
        let id = self.descriptor(slot, fd)?;
        let registration = self.queues.close_registration(id, pid)?;
        self.descriptors[slot][fd as usize] = None;
        Self::release_signal(self.signal, registration)
    }

    fn notify(&mut self, slot: usize, pid: u32, fd: u32, number: u32, value: u32) -> Result<(), u32> {
        let id = self.descriptor(slot, fd)?;
        let event = match number {
            MQ_NOTIFY_REMOVE if value == 0 => None,
            0 if value == 0 => Some(Event::None),
            number if dcpu32_os_abi::signal::signal_bit(number as i32).is_some() =>
                Some(Event::Signal { number: number as i32, value }),
            _ => return Err(EINVAL),
        };
        let signal = self.signal;
        let registration = self.queues.register(id, pid, event, || signal(pid, QueueSignal::Reserve))?;
        Self::release_signal(signal, registration)
    }

    fn release_signal(signal: fn(u32, QueueSignal) -> Result<(), u32>, registration: Option<Notification>) -> Result<(), u32> {
        if let Some(Notification { pid, event: Event::Signal { .. } }) = registration {
            signal(pid, QueueSignal::Release).or_else(ignore_exited)?;
        }
        Ok(())
    }

    pub(super) fn deliver_notifications(&mut self) -> Result<(), u32> {
        while let Some((notification, sender)) = self.queues.next_notification() {
            if let Event::Signal { number, value } = notification.event {
                (self.signal)(notification.pid, QueueSignal::Deliver {
                    number, value, sender: sender.pid, uid: sender.uid,
                }).or_else(ignore_exited)?;
            }
        }
        Ok(())
    }

    fn attributes(&mut self, slot: usize, pid: u32, op: u32, fd: u32, capacity: u32, read: Read, write: Write) -> Result<u32, u32> {
        if capacity as usize != MQ_ATTR_BYTES {
            return Err(EINVAL);
        }
        if op == MQ_SETATTR {
            if fd as usize != MQ_ATTR_BYTES {
                return Err(EINVAL);
            }
            let mut input = [0; MQ_ATTR_BYTES];
            read(pid, &mut input)?;
            let id = self.descriptor(slot, word(&input, 0))?;
            write(pid, &encode_attributes(self.queues.attributes(id)?))?;
            self.queues.set_nonblocking(id, word(&input, 4) & O_NONBLOCK != 0)?;
        } else {
            let id = self.descriptor(slot, fd)?;
            write(pid, &encode_attributes(self.queues.attributes(id)?))?;
        }
        Ok(capacity)
    }

    fn read_transfer(&mut self, slot: usize, pid: u32, op: u32, length: usize, capacity: usize, read: Read) -> Result<Wait, u32> {
        let timed = matches!(op, MQ_TIMEDSEND | MQ_TIMEDRECEIVE);
        let send = matches!(op, MQ_SEND | MQ_TIMEDSEND);
        let header = if timed { MQ_TIMED_HEADER } else { 8 };
        if length < header || length > capacity || capacity > IO_BUFFER_MAX {
            return Err(EINVAL);
        }
        if !send && length != header {
            return Err(EINVAL);
        }
        let input = &mut self.bytes[slot][..length];
        read(pid, input)?;
        let first = word(input, 0);
        let (fd, value, deadline) = if timed {
            let deadline = u64::from_le_bytes(input[4..header].try_into().unwrap());
            (first & 0xffff, first >> 16, Some(deadline))
        } else {
            (first, word(input, 4), None)
        };
        let id = self.descriptor(slot, fd)?;
        let operation = if send {
            Pending::Send(id, value, header, length)
        } else if (value as usize) <= capacity - 4 {
            Pending::Receive(id, value as usize)
        } else {
            return Err(EINVAL);
        };
        Ok(Wait { operation, deadline })
    }

    pub(super) fn resume(&mut self, slot: usize, pid: u32, uid: u32, write: Write) -> Option<Message> {
        self.transfer(slot, Sender { pid, uid }, self.pending[slot]?, true, write)
    }

    fn transfer(&mut self, slot: usize, sender: Sender, wait: Wait, waiting: bool, write: Write) -> Option<Message> {
        let deliver = |bytes: &[u8]| write(sender.pid, bytes);
        if waiting {
            if let Err(errno) = self.check_deadline(wait.deadline) {
                // Cancellation owns the reply if the kernel revoked this grant.
                return match deliver(&[0]) {
                    Err(EAGAIN) => None,
                    result => {
                        self.pending[slot] = None;
                        Some(reply(result.and(Err(errno))))
                    }
                };
            }
        }
        let buffer = &mut self.bytes[slot];
        let result = match wait.operation {
            Pending::Send(id, priority, start, end) => self.queues.send_from(
                id, &buffer[start..end], priority, sender, || deliver(&[0]),
            ).map(|result| match result { Transfer::Complete(_) => Transfer::Complete(0), Transfer::Blocked => Transfer::Blocked }),
            Pending::Receive(id, capacity) => self.queues.receive_with_wait(id, capacity, waiting, |priority, bytes| {
                buffer[..4].copy_from_slice(&priority.to_le_bytes());
                buffer[4..4 + bytes.len()].copy_from_slice(bytes);
                deliver(&buffer[..4 + bytes.len()])
            }).map(|result| match result { Transfer::Complete(length) => Transfer::Complete(length as u32), Transfer::Blocked => Transfer::Blocked }),
        };
        // A flag change on a shared description affects new calls. A blocked
        // call also stays pending if the kernel owns its cancellation reply.
        let result = match result {
            Ok(Transfer::Blocked) if waiting => return None,
            Ok(Transfer::Blocked) => match self.check_deadline(wait.deadline) {
                Ok(()) => {
                    self.pending[slot] = Some(wait);
                    return None;
                }
                Err(errno) => Err(errno),
            },
            Err(EAGAIN) if waiting => return None,
            Ok(Transfer::Complete(value)) => Ok(value),
            Err(errno) => Err(errno),
        };
        self.pending[slot] = None;
        Some(reply(result))
    }

    fn check_deadline(&self, deadline: Option<u64>) -> Result<(), u32> {
        match deadline {
            Some(MQ_INVALID_DEADLINE) => Err(EINVAL),
            Some(deadline) if (self.realtime)()? >= deadline => Err(ETIMEDOUT),
            _ => Ok(()),
        }
    }
}

fn ignore_exited(errno: u32) -> Result<(), u32> {
    if errno == ESRCH { Ok(()) } else { Err(errno) }
}

fn encode_attributes(attr: Attributes) -> [u8; MQ_ATTR_BYTES] {
    let values = [if attr.nonblocking { O_NONBLOCK } else { 0 }, attr.limits.messages as u32,
        attr.limits.message_bytes as u32, attr.queued as u32];
    let mut bytes = [0; MQ_ATTR_BYTES];
    for (field, value) in bytes.chunks_exact_mut(4).zip(values) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn word(input: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(input[offset..offset + 4].try_into().unwrap())
}

fn reply(result: Result<u32, u32>) -> Message {
    match result { Ok(value) => [0, value, 0, 0], Err(error) => [error, 0, 0, 0] }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_timed_receive_leaves_message_waiting() {
        let mut service = NamedQueueService::new(|| Ok(200));
        let id = service.queues.create(Limits::DEFAULT, Access::ReadWrite, false, |_| Ok(())).unwrap();
        service.pending[0] = Some(Wait {
            operation: Pending::Receive(id, Limits::DEFAULT.message_bytes),
            deadline: Some(200),
        });
        service.queues.send_from(id, b"preserve", 0, Sender { pid: 2, uid: 0 }, || Ok(())).unwrap();

        assert_eq!(service.resume(0, 1, 0, |_, _| Err(EAGAIN)), None);
        assert_eq!(service.deadline(), Some(200));
        assert_eq!(service.queues.attributes(id).unwrap().queued, 1);
        assert!(service.cancel(0));
        assert_eq!(service.deadline(), None);
        assert_eq!(service.queues.attributes(id).unwrap().queued, 1);
    }
}
