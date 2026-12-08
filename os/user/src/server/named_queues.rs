//! POSIX queue names use the temporary filesystem port.
use crate::tmpfs::TmpPins;
use crate::{
    archive::BlockDevice, config::MQ_OPEN_MAX, credentials::Credentials, filesystem::{FileSystem, Node, OpenTarget},
    named_message_queue::{Access, Attributes, DescriptionId, Event, Limits, NamedMessageQueues, Notification, QueueId, Registration, Sender, Transfer, QUEUES_MAX},
    pathname::named_object_name, protocol::*, tmpfs::{TmpNode, NAME_BYTES},
    EAGAIN, EBADF, EBUSY, EINVAL, EIO, EMFILE, ENAMETOOLONG, ENOENT, ESRCH, ETIMEDOUT,
    O_ACCMODE, O_CREAT, O_EXCL, O_NONBLOCK, O_RDONLY, O_RDWR, O_WRONLY,
};
use dcpu32_os_abi::{task_slot, IO_BUFFER_MAX, MAX_TASKS};
use dcpu32_os_abi::process::TaskMask;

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
    caller: u32,
    sender: Sender,
    operation: Pending,
    deadline: Option<u64>,
}

impl Wait {
    fn description(self) -> DescriptionId {
        match self.operation {
            Pending::Send(id, ..) | Pending::Receive(id, _) => id,
        }
    }
}

#[derive(Clone, Copy)]
struct ThreadNotification {
    pid: u32,
    endpoint: u32,
    waiting: bool,
    outcome: Option<bool>,
}

pub struct NamedQueueService {
    queues: NamedMessageQueues,
    names: [Option<QueueId>; QUEUES_MAX],
    descriptors: [[Option<DescriptionId>; MQ_OPEN_MAX]; MAX_TASKS],
    pending: [Option<Wait>; MAX_TASKS],
    thread_notifications: [Option<ThreadNotification>; MAX_TASKS],
    arrived: [u64; MAX_TASKS],
    sequence: u64,
    priority: fn(TaskMask) -> TaskMask,
    cpu_client: fn(u32) -> bool,
    bytes: [[u8; IO_BUFFER_MAX]; MAX_TASKS],
    realtime: fn() -> Result<u64, u32>,
    signal: fn(u32, QueueSignal) -> Result<(), u32>,
}

impl NamedQueueService {
    pub const fn new(realtime: fn() -> Result<u64, u32>) -> Self {
        Self {
            queues: NamedMessageQueues::new(), names: [None; QUEUES_MAX],
            descriptors: [[None; MQ_OPEN_MAX]; MAX_TASKS], pending: [None; MAX_TASKS],
            thread_notifications: [None; MAX_TASKS],
            arrived: [0; MAX_TASKS], sequence: 0, priority: |mask| mask,
            cpu_client: |_| true,
            bytes: [[0; IO_BUFFER_MAX]; MAX_TASKS],
            realtime, signal: |_, _| Err(crate::ENOSYS),
        }
    }

    pub const fn with_signal(mut self, signal: fn(u32, QueueSignal) -> Result<(), u32>) -> Self {
        self.signal = signal;
        self
    }

    pub const fn with_priority(mut self, priority: fn(TaskMask) -> TaskMask) -> Self {
        self.priority = priority;
        self
    }

    pub const fn with_deferred_cpu_client(mut self, cpu_client: fn(u32) -> bool) -> Self {
        self.cpu_client = cpu_client;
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

    pub(super) fn cancel(&mut self, caller: u32) -> bool {
        let Some(slot) = task_slot(caller) else { return false; };
        if self.pending[slot].is_some_and(|wait| wait.caller == caller) {
            self.clear_wait(slot);
            return true;
        }
        let Some(notification) = self.thread_notifications[slot].as_mut()
            .filter(|notification| notification.endpoint == caller)
        else { return false; };
        core::mem::take(&mut notification.waiting)
    }

    pub(super) fn cancel_process(&mut self, pid: u32) -> TaskMask {
        let mut removed = 0;
        for slot in 0..MAX_TASKS {
            if self.pending[slot].is_some_and(|wait| wait.sender.pid == pid) {
                self.clear_wait(slot);
                removed |= 1 << slot;
            }
            if self.thread_notifications[slot].is_some_and(|notification| notification.pid == pid) {
                self.thread_notifications[slot] = None;
            }
        }
        removed
    }

    pub(super) fn thread_exited(&mut self, caller: u32) {
        if let Some(slot) = task_slot(caller).filter(|&slot| {
            self.thread_notifications[slot].is_some_and(|notification| notification.endpoint == caller)
        }) {
            self.thread_notifications[slot] = None;
            self.queues.remove_thread_notification(caller);
        }
    }

    fn clear_wait(&mut self, slot: usize) {
        if let Some(wait) = self.pending[slot].take() {
            self.queues.release_io(wait.description()).expect("held queue description");
        }
    }

    pub(super) fn close_all(&mut self, slot: usize, pid: u32) {
        for fd in 0..MQ_OPEN_MAX {
            if self.descriptors[slot][fd].is_some() {
                self.close(slot, pid, fd as u32).expect("live queue description");
            }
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
        &mut self, fs: &mut FileSystem<'_, D>, slot: usize, pid: u32, caller: u32, credentials: &Credentials,
        [header, argument, value, capacity]: Message, live: TmpPins, read: Read, write: Write,
    ) -> Option<Message> {
        if matches!(header, MQ_SEND | MQ_RECEIVE | MQ_TIMEDSEND | MQ_TIMEDRECEIVE) {
            let sender = Sender { pid, uid: credentials.user.real };
            let endpoint = task_slot(caller).expect("authenticated caller");
            return match self.read_transfer(slot, endpoint, caller, sender, header, argument as usize, capacity as usize, read) {
                Ok(wait) => self.transfer(endpoint, wait, false, write, &mut None),
                Err(error) => Some(reply(Err(error))),
            };
        }
        if header == MQ_NOTIFY && argument == 0 && value == MQ_NOTIFY_WAIT && capacity == 0 {
            return self.wait_notification(pid, caller);
        }
        let result = match header {
            MQ_OPEN | MQ_UNLINK if value == 0 => {
                let mut bytes = [0; MQ_OPEN_HEADER + NAME_BYTES + 1];
                let Some(input) = bytes.get_mut(..capacity as usize).filter(|input| !input.is_empty()) else {
                    return Some(reply(Err(ENAMETOOLONG)));
                };
                read(caller, input).and_then(|()| {
                    if header == MQ_OPEN {
                        self.open(fs, slot, credentials, argument, input, live)
                    } else {
                        self.unlink(fs, credentials, input).map(|()| 0)
                    }
                })
            }
            MQ_CLOSE if value == 0 && capacity == 0 => self.close(slot, pid, argument).map(|()| 0),
            MQ_NOTIFY => self.notify(slot, pid, caller, argument, value, capacity).map(|()| 0),
            MQ_GETATTR | MQ_SETATTR if value == 0 => self.attributes(slot, caller, header, argument, capacity, read, write),
            _ => Err(EINVAL),
        };
        Some(reply(result))
    }

    fn open<D: BlockDevice>(
        &mut self, fs: &mut FileSystem<'_, D>, slot: usize, credentials: &Credentials,
        flags: u32, input: &[u8], live: TmpPins,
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
            let node = fs.open(None, found, credentials, flags, 0, || live, || Err(EINVAL))?;
            self.queues.open(self.queue_id(node)?, access, nonblocking)?
        } else {
            if flags & O_CREAT == 0 {
                return Err(ENOENT);
            }
            let limits = Limits { messages: word(input, 4) as usize, message_bytes: word(input, 8) as usize };
            let names = &mut self.names;
            self.queues.create(limits, access, nonblocking, |id| {
                let node = fs.open(None, found, credentials, flags | O_EXCL, word(input, 0), || live, || Err(EINVAL))?;
                let OpenTarget::File(Node::Tmp(node, _)) = node else { unreachable!("mqueue file") };
                names[node.mqueue_slot().expect("mqueue inode")] = Some(id);
                Ok(())
            })?
        };
        self.descriptors[slot][fd] = Some(description);
        Ok(fd as u32)
    }

    fn queue_id(&self, node: OpenTarget) -> Result<QueueId, u32> {
        let OpenTarget::File(Node::Tmp(node, _)) = node else { return Err(EIO) };
        self.names[node.mqueue_slot().ok_or(EIO)?].ok_or(EIO)
    }

    fn unlink<D: BlockDevice>(
        &mut self, fs: &mut FileSystem<'_, D>, credentials: &Credentials, input: &[u8],
    ) -> Result<(), u32> {
        let name = named_object_name(input)?;
        let found = fs.named_object_entry(TmpNode::MQUEUE_ROOT, name)?;
        let Node::Tmp(node, _) = found.existing()? else { return Err(EIO) };
        let id = self.queue_id(OpenTarget::File(Node::temporary(node)))?;
        fs.remove(found, credentials, false)?;
        self.names[node.mqueue_slot().ok_or(EIO)?] = None;
        self.queues.unlink(id)
    }

    fn descriptor(&self, slot: usize, fd: u32) -> Result<DescriptionId, u32> {
        self.descriptors[slot].get(fd as usize).copied().flatten().ok_or(EBADF)
    }

    fn close(&mut self, slot: usize, pid: u32, fd: u32) -> Result<(), u32> {
        let id = self.descriptor(slot, fd)?;
        let registration = self.queues.close_registration(id, pid)?;
        self.descriptors[slot][fd as usize] = None;
        self.release_registration(registration)
    }

    fn notify(&mut self, slot: usize, pid: u32, caller: u32, fd: u32, number: u32, value: u32) -> Result<(), u32> {
        let id = self.descriptor(slot, fd)?;
        let event = match number {
            MQ_NOTIFY_REMOVE if value == 0 => None,
            MQ_NOTIFY_THREAD if value == 0 => {
                let endpoint_slot = task_slot(caller).ok_or(EINVAL)?;
                if self.thread_notifications[endpoint_slot].is_some() {
                    return Err(EBUSY);
                }
                self.queues.register(id, pid, Some(Event::None), Some(caller), || Ok(()))?;
                self.thread_notifications[endpoint_slot] = Some(ThreadNotification {
                    pid, endpoint: caller, waiting: false, outcome: None,
                });
                return Ok(());
            }
            0 if value == 0 => Some(Event::None),
            number if dcpu32_os_abi::signal::signal_bit(number as i32).is_some() =>
                Some(Event::Signal { number: number as i32, value }),
            _ => return Err(EINVAL),
        };
        let signal = self.signal;
        let registration = self.queues.register(id, pid, event, None, || signal(pid, QueueSignal::Reserve))?;
        self.release_registration(registration)
    }

    fn release_registration(&mut self, registration: Option<Registration>) -> Result<(), u32> {
        if let Some(Registration { notification: Notification { pid, event }, thread, .. }) = registration {
            if let Some(endpoint) = thread {
                self.finish_thread_notification(pid, endpoint, false);
            } else if matches!(event, Event::Signal { .. }) {
                (self.signal)(pid, QueueSignal::Release).or_else(ignore_exited)?;
            }
        }
        Ok(())
    }

    fn finish_thread_notification(&mut self, pid: u32, endpoint: u32, delivered: bool) {
        if let Some(notification) = task_slot(endpoint).and_then(|slot| self.thread_notifications[slot].as_mut())
            .filter(|notification| notification.pid == pid && notification.endpoint == endpoint)
        {
            notification.outcome = Some(delivered);
        }
    }

    fn wait_notification(&mut self, pid: u32, endpoint: u32) -> Option<Message> {
        let Some(slot) = task_slot(endpoint) else { return Some(reply(Err(EINVAL))); };
        let state = &mut self.thread_notifications[slot];
        let Some(notification) = state.as_mut().filter(|notification| {
            notification.pid == pid && notification.endpoint == endpoint
        }) else { return Some(reply(Err(EINVAL))); };
        if let Some(delivered) = notification.outcome {
            *state = None;
            return Some(reply(Ok(u32::from(delivered))));
        }
        notification.waiting = true;
        None
    }

    pub(super) fn next_thread_notification(&mut self) -> Option<(u32, Message)> {
        self.thread_notifications.iter_mut().find_map(|state| {
            let notification = (*state).filter(|notification| notification.waiting)?;
            let delivered = notification.outcome?;
            *state = None;
            Some((notification.endpoint, reply(Ok(u32::from(delivered)))))
        })
    }

    pub(super) fn deliver_notifications(&mut self) -> Result<(), u32> {
        while let Some((registration, sender)) = self.queues.next_notification() {
            let Notification { pid, event } = registration.notification;
            if let Some(endpoint) = registration.thread {
                self.finish_thread_notification(pid, endpoint, true);
            } else if let Event::Signal { number, value } = event {
                (self.signal)(pid, QueueSignal::Deliver {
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

    fn read_transfer(
        &mut self, slot: usize, endpoint: usize, caller: u32, sender: Sender,
        op: u32, length: usize, capacity: usize, read: Read,
    ) -> Result<Wait, u32> {
        let timed = matches!(op, MQ_TIMEDSEND | MQ_TIMEDRECEIVE);
        let send = matches!(op, MQ_SEND | MQ_TIMEDSEND);
        let header = if timed { MQ_TIMED_HEADER } else { 8 };
        if length < header || length > capacity || capacity > IO_BUFFER_MAX {
            return Err(EINVAL);
        }
        if !send && length != header {
            return Err(EINVAL);
        }
        let input = &mut self.bytes[endpoint][..length];
        read(caller, input)?;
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
        Ok(Wait { caller, sender, operation, deadline })
    }

    pub(super) fn resume_next(&mut self, candidates: TaskMask, write: Write) -> Option<(usize, u32, Message)> {
        let mut candidates = candidates;
        let mut ready = 0;
        let mut now = None;
        while candidates != 0 {
            let slot = candidates.trailing_zeros() as usize;
            let bit = 1 << slot;
            candidates &= !bit;
            if let Some(wait) = self.pending[slot] {
                let can_transfer = self.queues.attributes(wait.description()).map_or(true, |attr| match wait.operation {
                    Pending::Send(..) => attr.queued < attr.limits.messages,
                    Pending::Receive(..) => attr.queued != 0,
                });
                if can_transfer || self.check_deadline(wait.deadline, &mut now).is_err() {
                    ready |= bit;
                }
            }
        }

        while ready != 0 {
            let highest = if ready.is_power_of_two() { ready } else { (self.priority)(ready) & ready };
            let slot = (0..MAX_TASKS).filter(|&slot| highest & (1 << slot) != 0)
                .max_by_key(|&slot| self.sequence.wrapping_sub(self.arrived[slot]))?;
            ready &= !(1 << slot);
            let wait = self.pending[slot].expect("ready queue waiter");
            if !(self.cpu_client)(wait.caller) {
                continue;
            }
            if let Some(reply) = self.transfer(slot, wait, true, write, &mut now) {
                return Some((slot, wait.caller, reply));
            }
            (self.cpu_client)(0);
        }
        None
    }

    fn transfer(
        &mut self, slot: usize, wait: Wait, waiting: bool, write: Write, now: &mut Option<Result<u64, u32>>,
    ) -> Option<Message> {
        let deliver = |bytes: &[u8]| write(wait.caller, bytes);
        if waiting {
            if let Err(errno) = self.check_deadline(wait.deadline, now) {
                // Cancellation owns the reply if the kernel revoked this grant.
                return match deliver(&[0]) {
                    Err(EAGAIN) => None,
                    result => {
                        self.clear_wait(slot);
                        Some(reply(result.and(Err(errno))))
                    }
                };
            }
        }
        let buffer = &mut self.bytes[slot];
        let result = match wait.operation {
            Pending::Send(id, priority, start, end) => self.queues.send_from(
                id, &buffer[start..end], priority, wait.sender, || deliver(&[0]),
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
            Ok(Transfer::Blocked) => match self.check_deadline(wait.deadline, now)
                .and_then(|()| self.queues.inherit(wait.description()))
            {
                Ok(()) => {
                    self.pending[slot] = Some(wait);
                    self.arrived[slot] = self.sequence;
                    self.sequence = self.sequence.wrapping_add(1);
                    return None;
                }
                Err(errno) => Err(errno),
            },
            Err(EAGAIN) if waiting => return None,
            Ok(Transfer::Complete(value)) => Ok(value),
            Err(errno) => Err(errno),
        };
        self.clear_wait(slot);
        Some(reply(result))
    }

    fn check_deadline(&self, deadline: Option<u64>, now: &mut Option<Result<u64, u32>>) -> Result<(), u32> {
        match deadline {
            Some(MQ_INVALID_DEADLINE) => Err(EINVAL),
            Some(deadline) if (*now.get_or_insert_with(self.realtime))? >= deadline => Err(ETIMEDOUT),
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
    fn thread_notification_latches_delivery_and_authenticates_the_waiter() {
        let mut service = NamedQueueService::new(|| Ok(0));
        let id = service.queues.create(Limits::DEFAULT, Access::ReadWrite, false, |_| Ok(())).unwrap();
        service.descriptors[0][0] = Some(id);
        service.notify(0, 1, 3, 0, MQ_NOTIFY_THREAD, 0).unwrap();
        service.queues.send_from(id, b"ready", 0, Sender { pid: 2, uid: 0 }, || Ok(())).unwrap();
        service.deliver_notifications().unwrap();
        assert_eq!(service.next_thread_notification(), None);
        assert_eq!(service.wait_notification(2, 3), Some([EINVAL, 0, 0, 0]));
        assert_eq!(service.wait_notification(1, 3 + MAX_TASKS as u32), Some([EINVAL, 0, 0, 0]));
        assert_eq!(service.wait_notification(1, 3), Some([0, 1, 0, 0]));

        service.notify(0, 1, 3, 0, MQ_NOTIFY_THREAD, 0).unwrap();
        assert_eq!(service.wait_notification(1, 3), None);
        assert!(service.cancel(3)); // Interrupt the wait, keeping its registration.
        service.notify(0, 1, 1, 0, MQ_NOTIFY_REMOVE, 0).unwrap();
        assert_eq!(service.next_thread_notification(), None);
        assert_eq!(service.wait_notification(1, 3), Some([0, 0, 0, 0]));

        service.notify(0, 1, 3, 0, MQ_NOTIFY_THREAD, 0).unwrap();
        assert_eq!(service.wait_notification(1, 3), None);
        service.close(0, 1, 0).unwrap();
        assert_eq!(service.next_thread_notification(), Some((3, [0, 0, 0, 0])));
        assert_eq!(service.next_thread_notification(), None);
    }

    #[test]
    fn ready_waiters_use_current_priority_then_arrival_order() {
        let mut service = NamedQueueService::new(|| Ok(0)).with_priority(|mask| {
            let higher = mask & (1 << 5);
            if higher != 0 { higher } else { mask }
        });
        let id = service.queues.create(Limits::DEFAULT, Access::ReadWrite, false, |_| Ok(())).unwrap();
        let sender = Sender { pid: 3, uid: 0 };
        let mut pending = 0;
        for slot in [4, 1, 5] {
            let wait = Wait {
                caller: slot as u32 + 1, sender, deadline: None,
                operation: Pending::Receive(id, Limits::DEFAULT.message_bytes),
            };
            assert_eq!(service.transfer(slot, wait, false, |_, _| unreachable!(), &mut None), None);
            pending |= 1 << slot;
        }
        assert_eq!(service.resume_next(pending, |_, _| unreachable!()), None);
        for expected in [5, 4, 1] {
            service.queues.send_from(id, b"x", 0, sender, || Ok(())).unwrap();
            let (slot, caller, reply) = service.resume_next(pending, |_, _| Ok(())).unwrap();
            assert_eq!((slot, caller, reply), (expected, expected as u32 + 1, [0, 1, 0, 0]));
            pending &= !(1 << slot);
        }
    }

    #[test]
    fn cancelled_receive_releases_the_last_reference_to_an_unlinked_queue() {
        let mut service = NamedQueueService::new(|| Ok(0));
        let mut queue = None;
        let id = service.queues.create(Limits::DEFAULT, Access::ReadWrite, false, |id| {
            queue = Some(id);
            Ok(())
        }).unwrap();
        let wait = Wait {
            caller: 1, sender: Sender { pid: 3, uid: 0 },
            operation: Pending::Receive(id, Limits::DEFAULT.message_bytes),
            deadline: None,
        };
        assert_eq!(service.transfer(0, wait, false, |_, _| unreachable!(), &mut None), None);
        service.queues.unlink(queue.unwrap()).unwrap();
        service.queues.close(id, 3).unwrap();
        assert!(service.queues.attributes(id).is_ok());
        assert!(!service.cancel(1 + MAX_TASKS as u32));
        assert!(service.cancel(1));
        assert_eq!(service.queues.attributes(id), Err(EBADF));
    }

    #[test]
    fn cancelled_timed_receive_leaves_message_waiting() {
        let mut service = NamedQueueService::new(|| Ok(200));
        let id = service.queues.create(Limits::DEFAULT, Access::ReadWrite, false, |_| Ok(())).unwrap();
        service.queues.inherit(id).unwrap();
        service.pending[0] = Some(Wait {
            caller: 1, sender: Sender { pid: 1, uid: 0 },
            operation: Pending::Receive(id, Limits::DEFAULT.message_bytes),
            deadline: Some(200),
        });
        service.queues.send_from(id, b"preserve", 0, Sender { pid: 2, uid: 0 }, || Ok(())).unwrap();

        assert_eq!(service.resume_next(1, |_, _| Err(EAGAIN)), None);
        assert_eq!(service.deadline(), Some(200));
        assert_eq!(service.queues.attributes(id).unwrap().queued, 1);
        assert!(service.cancel(1));
        assert_eq!(service.deadline(), None);
        assert_eq!(service.queues.attributes(id).unwrap().queued, 1);
    }
}
