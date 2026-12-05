//! POSIX message queues behind the user service's namespace and IPC adapters.
//!
//! The namespace adapter resolves and publishes queue identities. The domain
//! owns the open descriptions and messages while names or callers retain them.

use crate::{EAGAIN, EBADF, EBUSY, EINVAL, EMFILE, EMSGSIZE, ENFILE, ENOENT, ENOSPC};

pub const QUEUES_MAX: usize = 8;
pub const PRIORITY_MAX: u32 = 32;
pub const MESSAGES_PER_QUEUE_MAX: usize = 16;
pub const MESSAGE_BYTES_MAX: usize = dcpu32_os_abi::IO_BUFFER_MAX - 12;

const MESSAGE_SLOTS: usize = u32::BITS as usize;
const OPEN_DESCRIPTIONS: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueueId(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DescriptionId(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    ReadWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub messages: usize,
    pub message_bytes: usize,
}

impl Limits {
    pub const DEFAULT: Self = Self { messages: 4, message_bytes: 1024 };

    fn validate(self) -> Result<(), u32> {
        if !(1..=MESSAGES_PER_QUEUE_MAX).contains(&self.messages)
            || !(1..=MESSAGE_BYTES_MAX).contains(&self.message_bytes)
        {
            return Err(EINVAL);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Attributes {
    pub limits: Limits,
    pub queued: usize,
    pub nonblocking: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    None,
    Signal { number: i32, value: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notification {
    pub pid: u32,
    pub event: Event,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sender {
    pub(crate) pid: u32,
    pub(crate) uid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer<T> {
    Complete(T),
    Blocked,
}

#[derive(Clone, Copy)]
struct Description {
    id: DescriptionId,
    queue: usize,
    access: Access,
    references: u16,
    nonblocking: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Registration {
    description: DescriptionId,
    pub(crate) notification: Notification,
    pub(crate) thread: Option<u32>,
}

struct Queue {
    id: QueueId,
    linked: bool,
    descriptions: usize,
    limits: Limits,
    count: usize,
    order: [u8; MESSAGES_PER_QUEUE_MAX],
    notification: Option<Registration>,
    arrival: Option<Sender>,
}

struct Message {
    bytes: [u8; MESSAGE_BYTES_MAX],
    size: usize,
    priority: u32,
}

impl Message {
    const EMPTY: Self = Self { bytes: [0; MESSAGE_BYTES_MAX], size: 0, priority: 0 };
}

pub struct NamedMessageQueues {
    queues: [Option<Queue>; QUEUES_MAX],
    descriptions: [Option<Description>; OPEN_DESCRIPTIONS],
    messages: [Message; MESSAGE_SLOTS],
    allocated: u32,
    reserved: usize,
    last_queue: u32,
    last_description: u32,
}

impl NamedMessageQueues {
    pub const fn new() -> Self {
        Self {
            queues: [const { None }; QUEUES_MAX],
            descriptions: [None; OPEN_DESCRIPTIONS],
            messages: [const { Message::EMPTY }; MESSAGE_SLOTS],
            allocated: 0, reserved: 0, last_queue: 0, last_description: 0,
        }
    }

    /// Publish the name only after the queue and its first description fit.
    /// The namespace port must leave the name unchanged on failure.
    pub fn create(
        &mut self, limits: Limits, access: Access, nonblocking: bool,
        publish: impl FnOnce(QueueId) -> Result<(), u32>,
    ) -> Result<DescriptionId, u32> {
        limits.validate()?;
        if limits.messages > MESSAGE_SLOTS - self.reserved {
            return Err(ENOSPC);
        }
        let queue_index = self.queues.iter().position(Option::is_none).ok_or(ENOSPC)?;
        let id = QueueId(self.last_queue.checked_add(1).ok_or(ENOSPC)?);
        let (slot, description) = self.reserve_description(queue_index, access, nonblocking)?;
        publish(id)?;
        self.queues[queue_index] = Some(Queue {
            id, linked: true, descriptions: 0, limits, count: 0,
            order: [0; MESSAGES_PER_QUEUE_MAX], notification: None, arrival: None,
        });
        self.last_queue = id.0;
        self.reserved += limits.messages;
        self.install_description(slot, description);
        Ok(description.id)
    }

    pub fn open(&mut self, id: QueueId, access: Access, nonblocking: bool) -> Result<DescriptionId, u32> {
        let index = self.linked_queue(id)?;
        let (slot, description) = self.reserve_description(index, access, nonblocking)?;
        self.install_description(slot, description);
        Ok(description.id)
    }

    /// Called after the namespace has successfully removed this name.
    pub fn unlink(&mut self, id: QueueId) -> Result<(), u32> {
        let index = self.linked_queue(id)?;
        self.queues[index].as_mut().unwrap().linked = false;
        self.reap(index);
        Ok(())
    }

    pub fn inherit(&mut self, id: DescriptionId) -> Result<(), u32> {
        let index = self.description_index(id)?;
        let description = self.descriptions[index].as_mut().unwrap();
        description.references = description.references.checked_add(1).ok_or(EMFILE)?;
        Ok(())
    }

    pub fn close(&mut self, id: DescriptionId, pid: u32) -> Result<(), u32> {
        self.close_registration(id, pid).map(|_| ())
    }

    pub(crate) fn close_registration(&mut self, id: DescriptionId, pid: u32) -> Result<Option<Registration>, u32> {
        let index = self.description_index(id)?;
        let description = self.descriptions[index].as_mut().unwrap();
        let queue_index = description.queue;
        let queue = self.queues[queue_index].as_mut().unwrap();
        let removed = if queue.notification.is_some_and(|registration|
            registration.description == id && registration.notification.pid == pid)
        {
            queue.arrival = None;
            queue.notification.take()
        } else {
            None
        };
        self.release_description(index);
        Ok(removed)
    }

    pub(crate) fn release_io(&mut self, id: DescriptionId) -> Result<(), u32> {
        let index = self.description_index(id)?;
        self.release_description(index);
        Ok(())
    }

    fn release_description(&mut self, index: usize) {
        let description = self.descriptions[index].as_mut().unwrap();
        description.references -= 1;
        if description.references == 0 {
            let queue_index = description.queue;
            self.descriptions[index] = None;
            self.queues[queue_index].as_mut().unwrap().descriptions -= 1;
            self.reap(queue_index);
        }
    }

    pub fn attributes(&self, id: DescriptionId) -> Result<Attributes, u32> {
        let description = self.description(id)?;
        let queue = self.queues[description.queue].as_ref().unwrap();
        Ok(Attributes { limits: queue.limits, queued: queue.count, nonblocking: description.nonblocking })
    }

    pub fn set_nonblocking(&mut self, id: DescriptionId, enabled: bool) -> Result<Attributes, u32> {
        let old = self.attributes(id)?;
        let index = self.description_index(id)?;
        self.descriptions[index].as_mut().unwrap().nonblocking = enabled;
        Ok(old)
    }

    pub fn notify(&mut self, id: DescriptionId, pid: u32, event: Option<Event>) -> Result<(), u32> {
        self.register(id, pid, event, None, || Ok(())).map(|_| ())
    }

    pub(crate) fn register(
        &mut self, id: DescriptionId, pid: u32, event: Option<Event>,
        thread: Option<u32>, reserve: impl FnOnce() -> Result<(), u32>,
    ) -> Result<Option<Registration>, u32> {
        let description = self.description(id)?;
        let queue = self.queues[description.queue].as_mut().unwrap();
        if let Some(event) = event {
            if queue.notification.is_some() {
                return Err(EBUSY);
            }
            if matches!(event, Event::Signal { .. }) {
                reserve()?;
            }
            queue.notification = Some(Registration { description: id, notification: Notification { pid, event }, thread });
        } else if queue.notification.is_some_and(|registration| registration.notification.pid == pid) {
            queue.arrival = None;
            return Ok(queue.notification.take());
        }
        Ok(None)
    }

    pub fn send(
        &mut self, id: DescriptionId, data: &[u8], priority: u32, receiver_waiting: bool,
        confirm: impl FnOnce() -> Result<(), u32>,
    ) -> Result<Transfer<Option<Notification>>, u32> {
        Ok(match self.enqueue(id, data, priority, confirm)? {
            Transfer::Complete(index) => {
                let queue = self.queues[index].as_mut().unwrap();
                let notification = if queue.count == 1 && !receiver_waiting {
                    queue.notification.take().map(|registration| registration.notification)
                } else {
                    None
                };
                Transfer::Complete(notification)
            }
            Transfer::Blocked => Transfer::Blocked,
        })
    }

    pub(crate) fn send_from(
        &mut self, id: DescriptionId, data: &[u8], priority: u32, sender: Sender,
        confirm: impl FnOnce() -> Result<(), u32>,
    ) -> Result<Transfer<()>, u32> {
        Ok(match self.enqueue(id, data, priority, confirm)? {
            Transfer::Complete(index) => {
                let queue = self.queues[index].as_mut().unwrap();
                if queue.count == 1 && queue.notification.is_some() {
                    queue.arrival = Some(sender);
                }
                Transfer::Complete(())
            }
            Transfer::Blocked => Transfer::Blocked,
        })
    }

    fn enqueue(
        &mut self, id: DescriptionId, data: &[u8], priority: u32, confirm: impl FnOnce() -> Result<(), u32>,
    ) -> Result<Transfer<usize>, u32> {
        let description = self.description(id)?;
        if description.access == Access::Read {
            return Err(EBADF);
        }
        let queue = self.queues[description.queue].as_mut().unwrap();
        if priority >= PRIORITY_MAX {
            return Err(EINVAL);
        }
        if data.len() > queue.limits.message_bytes {
            return Err(EMSGSIZE);
        }
        if queue.count == queue.limits.messages {
            return unavailable(description);
        }
        confirm()?;

        let slot = self.allocated.trailing_ones() as usize;
        let index = queue.order[..queue.count].iter()
            .position(|&old| self.messages[old as usize].priority < priority)
            .unwrap_or(queue.count);
        let message = &mut self.messages[slot];
        message.bytes[..data.len()].copy_from_slice(data);
        message.size = data.len();
        message.priority = priority;
        self.allocated |= 1 << slot;
        queue.order.copy_within(index..queue.count, index + 1);
        queue.order[index] = slot as u8;
        queue.count += 1;
        Ok(Transfer::Complete(description.queue))
    }

    pub fn receive(
        &mut self, id: DescriptionId, capacity: usize,
        deliver: impl FnOnce(u32, &[u8]) -> Result<(), u32>,
    ) -> Result<Transfer<usize>, u32> {
        self.receive_with_wait(id, capacity, false, deliver)
    }

    pub(crate) fn receive_with_wait(
        &mut self, id: DescriptionId, capacity: usize, already_waiting: bool,
        deliver: impl FnOnce(u32, &[u8]) -> Result<(), u32>,
    ) -> Result<Transfer<usize>, u32> {
        let description = self.description(id)?;
        if description.access == Access::Write {
            return Err(EBADF);
        }
        let queue = self.queues[description.queue].as_mut().unwrap();
        if capacity < queue.limits.message_bytes {
            return Err(EMSGSIZE);
        }
        if queue.count == 0 {
            return unavailable(description);
        }
        let slot = queue.order[0] as usize;
        let message = &self.messages[slot];
        deliver(message.priority, &message.bytes[..message.size])?;
        queue.order.copy_within(1..queue.count, 0);
        queue.count -= 1;
        if already_waiting {
            queue.arrival = None;
        }
        self.allocated &= !(1 << slot);
        Ok(Transfer::Complete(message.size))
    }

    /// Resolve arrivals after all deferred readers have had a chance to take the message.
    pub(crate) fn next_notification(&mut self) -> Option<(Registration, Sender)> {
        self.queues.iter_mut().flatten().find_map(|queue| {
            let sender = queue.arrival.take()?;
            let registration = queue.notification.take().expect("registered queue arrival");
            Some((registration, sender))
        })
    }

    pub(crate) fn remove_thread_notification(&mut self, caller: u32) {
        for queue in self.queues.iter_mut().flatten() {
            if queue.notification.is_some_and(|registration| registration.thread == Some(caller)) {
                queue.notification = None;
                queue.arrival = None;
            }
        }
    }

    fn reserve_description(
        &self, queue: usize, access: Access, nonblocking: bool,
    ) -> Result<(usize, Description), u32> {
        let slot = self.descriptions.iter().position(Option::is_none).ok_or(ENFILE)?;
        let id = DescriptionId(self.last_description.checked_add(1).ok_or(ENFILE)?);
        Ok((slot, Description { id, queue, access, references: 1, nonblocking }))
    }

    fn install_description(&mut self, slot: usize, description: Description) {
        self.last_description = description.id.0;
        self.descriptions[slot] = Some(description);
        self.queues[description.queue].as_mut().unwrap().descriptions += 1;
    }

    fn linked_queue(&self, id: QueueId) -> Result<usize, u32> {
        self.queues.iter().position(|queue| queue.as_ref().is_some_and(|queue| queue.linked && queue.id == id))
            .ok_or(ENOENT)
    }

    fn description_index(&self, id: DescriptionId) -> Result<usize, u32> {
        self.descriptions.iter().position(|description| description.is_some_and(|description| description.id == id))
            .ok_or(EBADF)
    }

    fn description(&self, id: DescriptionId) -> Result<Description, u32> {
        Ok(self.descriptions[self.description_index(id)?].unwrap())
    }

    fn reap(&mut self, index: usize) {
        let queue = self.queues[index].as_ref().unwrap();
        if queue.linked || queue.descriptions != 0 {
            return;
        }
        for &slot in &queue.order[..queue.count] {
            self.allocated &= !(1 << slot);
        }
        self.reserved -= queue.limits.messages;
        self.queues[index] = None;
    }
}

impl Default for NamedMessageQueues {
    fn default() -> Self {
        Self::new()
    }
}

fn unavailable<T>(description: Description) -> Result<Transfer<T>, u32> {
    if description.nonblocking { Err(EAGAIN) } else { Ok(Transfer::Blocked) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EIO;

    const SENDER: Sender = Sender { pid: 7, uid: 100 };

    fn create(queues: &mut NamedMessageQueues, limits: Limits) -> (QueueId, DescriptionId) {
        let mut id = QueueId(0);
        let descriptor = queues.create(limits, Access::ReadWrite, false, |published| {
            id = published;
            Ok(())
        }).unwrap();
        (id, descriptor)
    }

    fn send(queues: &mut NamedMessageQueues, descriptor: DescriptionId, data: &[u8], priority: u32) {
        assert_eq!(queues.send_from(descriptor, data, priority, SENDER, || Ok(())), Ok(Transfer::Complete(())));
    }

    #[test]
    fn highest_priority_wins_with_fifo_within_the_same_priority() {
        let mut queues = NamedMessageQueues::new();
        let (_, open) = create(&mut queues, Limits { messages: 4, message_bytes: 4 });
        for (priority, message) in [(0, &b"low"[..]), (3, b"one"), (3, b"two"), (31, b"")] {
            send(&mut queues, open, message, priority);
        }
        assert_eq!(queues.send_from(open, b"x", 8, SENDER, || panic!()), Ok(Transfer::Blocked));
        for (expected, message) in [(31, &b""[..]), (3, b"one"), (3, b"two"), (0, b"low")] {
            assert_eq!(queues.receive_with_wait(open, 4, false, |priority, bytes| {
                assert_eq!((priority, bytes), (expected, message));
                Ok(())
            }), Ok(Transfer::Complete(message.len())));
        }
        assert_eq!(queues.receive_with_wait(open, 4, false, |_, _| panic!()), Ok(Transfer::Blocked));
    }

    #[test]
    fn open_descriptions_share_flags_across_fork_only() {
        let mut queues = NamedMessageQueues::new();
        let (id, parent) = create(&mut queues, Limits::DEFAULT);
        let separate = queues.open(id, Access::Read, false).unwrap();
        queues.inherit(parent).unwrap();
        assert!(!queues.set_nonblocking(parent, true).unwrap().nonblocking);
        assert!(queues.attributes(parent).unwrap().nonblocking);
        assert!(!queues.attributes(separate).unwrap().nonblocking);
        queues.close(parent, 5).unwrap();
        assert_eq!(queues.receive_with_wait(parent, 1024, false, |_, _| panic!()), Err(EAGAIN));
        assert_eq!(queues.receive_with_wait(separate, 1024, false, |_, _| panic!()), Ok(Transfer::Blocked));
        queues.close(parent, 6).unwrap();
        assert_eq!(queues.attributes(parent), Err(EBADF));
        assert_eq!(queues.attributes(separate).unwrap().limits, Limits::DEFAULT);
    }

    #[test]
    fn unlink_and_failed_publication_preserve_objects_and_capacity() {
        let mut queues = NamedMessageQueues::new();
        let limits = Limits { messages: MESSAGES_PER_QUEUE_MAX, message_bytes: 4 };
        let (old, open) = create(&mut queues, limits);
        let (_, other) = create(&mut queues, limits);
        send(&mut queues, open, b"old", 2);
        queues.unlink(old).unwrap();
        assert_eq!(queues.open(old, Access::Read, false), Err(ENOENT));
        assert_eq!(queues.create(limits, Access::Read, false, |_| panic!()), Err(ENOSPC));
        assert_eq!(queues.receive_with_wait(open, 4, false, |_, bytes| {
            assert_eq!(bytes, b"old");
            Ok(())
        }), Ok(Transfer::Complete(3)));
        send(&mut queues, open, b"left", 0);
        queues.close(open, 1).unwrap();
        assert_eq!(queues.create(limits, Access::Read, false, |_| Err(EIO)), Err(EIO));
        let (new, opened) = create(&mut queues, limits);
        assert_ne!(new, old);
        assert_eq!(queues.attributes(opened).unwrap().queued, 0);
        for descriptor in [other, opened] {
            for _ in 0..limits.messages {
                send(&mut queues, descriptor, b"full", 1);
            }
        }
    }

    #[test]
    fn rejected_transfer_leaves_messages_and_notification_unchanged() {
        let mut queues = NamedMessageQueues::new();
        let (id, open) = create(&mut queues, Limits { messages: 1, message_bytes: 4 });
        let reader = queues.open(id, Access::Read, true).unwrap();
        let writer = queues.open(id, Access::Write, true).unwrap();
        queues.register(reader, 5, Some(Event::None), None, || Ok(())).unwrap();
        assert_eq!(queues.send_from(reader, b"", 0, SENDER, || panic!()), Err(EBADF));
        assert_eq!(queues.receive_with_wait(writer, 4, false, |_, _| panic!()), Err(EBADF));
        assert_eq!(queues.send_from(open, b"large", 0, SENDER, || panic!()), Err(EMSGSIZE));
        assert_eq!(queues.send_from(open, b"ok", PRIORITY_MAX, SENDER, || panic!()), Err(EINVAL));
        assert_eq!(queues.send_from(open, b"ok", 1, SENDER, || Err(EIO)), Err(EIO));
        assert_eq!(queues.attributes(open).unwrap().queued, 0);
        send(&mut queues, open, b"ok", 1);
        assert_eq!(queues.send_from(writer, b"", 0, SENDER, || panic!()), Err(EAGAIN));
        assert_eq!(queues.receive_with_wait(reader, 2, false, |_, _| panic!()), Err(EMSGSIZE));
        assert_eq!(queues.receive_with_wait(reader, 4, true, |_, _| Err(EIO)), Err(EIO));
        assert_eq!(queues.next_notification().map(|(registration, sender)| (registration.notification, sender)), Some((Notification { pid: 5, event: Event::None }, SENDER)));
        assert_eq!(queues.attributes(open).unwrap().queued, 1);
        assert_eq!(queues.receive_with_wait(reader, 4, false, |priority, bytes| {
            assert_eq!((priority, bytes), (1, &b"ok"[..]));
            Ok(())
        }), Ok(Transfer::Complete(2)));
    }

    #[test]
    fn blocked_receive_preserves_one_shot_notification_for_next_arrival() {
        let mut queues = NamedMessageQueues::new();
        let (id, open) = create(&mut queues, Limits { messages: 2, message_bytes: 8 });
        let reader = queues.open(id, Access::Read, false).unwrap();
        let event = Event::Signal { number: 10, value: 42 };
        queues.register(reader, 5, Some(event), None, || Ok(())).unwrap();
        assert_eq!(queues.register(open, 6, Some(Event::None), None, || Ok(())), Err(EBUSY));
        assert_eq!(queues.receive_with_wait(reader, 8, false, |_, _| panic!()), Ok(Transfer::Blocked));
        assert_eq!(queues.send_from(open, b"a", 1, SENDER, || Ok(())), Ok(Transfer::Complete(())));
        assert_eq!(queues.receive_with_wait(reader, 8, true, |_, _| Ok(())), Ok(Transfer::Complete(1)));
        assert_eq!(queues.next_notification(), None);
        send(&mut queues, open, b"b", 1);
        assert_eq!(queues.next_notification().map(|(registration, sender)| (registration.notification, sender)), Some((Notification { pid: 5, event }, SENDER)));
        queues.register(reader, 5, Some(event), None, || Ok(())).unwrap();
        // Registering while nonempty does not send an immediate notification.
        send(&mut queues, open, b"c", 1);
        assert_eq!(queues.register(open, 6, Some(Event::None), None, || Ok(())), Err(EBUSY));
        queues.inherit(reader).unwrap();
        queues.close(reader, 6).unwrap(); // Closing the inherited descriptor is not the owner's close.
        assert_eq!(queues.register(open, 6, Some(Event::None), None, || Ok(())), Err(EBUSY));
        queues.close(reader, 5).unwrap();
        queues.register(open, 6, Some(Event::None), None, || Ok(())).unwrap();
    }

    #[test]
    fn global_description_limit_reports_enfile_and_reuses_freed_slots() {
        let mut queues = NamedMessageQueues::new();
        let (id, first) = create(&mut queues, Limits::DEFAULT);
        for _ in 1..OPEN_DESCRIPTIONS {
            queues.open(id, Access::Read, false).unwrap();
        }
        assert_eq!(queues.open(id, Access::Read, false), Err(ENFILE));
        assert_eq!(queues.create(Limits::DEFAULT, Access::Read, false, |_| panic!()), Err(ENFILE));
        queues.close(first, 1).unwrap();
        assert_ne!(queues.open(id, Access::Read, false).unwrap(), first);
        assert_eq!(queues.attributes(first), Err(EBADF));
    }
}
