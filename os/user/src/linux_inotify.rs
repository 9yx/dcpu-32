//! Inode watches and Linux inotify event streams.
use crate::allocator::Buffer;
use crate::{EAGAIN, EEXIST, EINVAL, ENOSPC, ENOTDIR};
pub const IN_ACCESS: u32 = 0x0000_0001;
pub const IN_MODIFY: u32 = 0x0000_0002;
pub const IN_ATTRIB: u32 = 0x0000_0004;
pub const IN_CLOSE_WRITE: u32 = 0x0000_0008;
pub const IN_CLOSE_NOWRITE: u32 = 0x0000_0010;
pub const IN_OPEN: u32 = 0x0000_0020;
pub const IN_MOVED_FROM: u32 = 0x0000_0040;
pub const IN_MOVED_TO: u32 = 0x0000_0080;
pub const IN_CREATE: u32 = 0x0000_0100;
pub const IN_DELETE: u32 = 0x0000_0200;
pub const IN_DELETE_SELF: u32 = 0x0000_0400;
pub const IN_MOVE_SELF: u32 = 0x0000_0800;
pub const IN_UNMOUNT: u32 = 0x0000_2000;
pub const IN_Q_OVERFLOW: u32 = 0x0000_4000;
pub const IN_IGNORED: u32 = 0x0000_8000;
pub const IN_ONLYDIR: u32 = 0x0100_0000;
pub const IN_DONT_FOLLOW: u32 = 0x0200_0000;
pub const IN_EXCL_UNLINK: u32 = 0x0400_0000;
pub const IN_MASK_CREATE: u32 = 0x1000_0000;
pub const IN_MASK_ADD: u32 = 0x2000_0000;
pub const IN_ISDIR: u32 = 0x4000_0000;
pub const IN_ONESHOT: u32 = 0x8000_0000;

/// Every event bit the kernel may report to userspace.
pub const IN_ALL_EVENTS: u32 = IN_ACCESS
    | IN_MODIFY
    | IN_ATTRIB
    | IN_CLOSE_WRITE
    | IN_CLOSE_NOWRITE
    | IN_OPEN
    | IN_MOVED_FROM
    | IN_MOVED_TO
    | IN_CREATE
    | IN_DELETE
    | IN_DELETE_SELF
    | IN_MOVE_SELF;
/// Bits accepted in a watch mask (`inotify_add_watch`). `IN_IGNORED` and
/// `IN_Q_OVERFLOW` are output-only.
pub const IN_ALL_MASK: u32 = IN_ALL_EVENTS
    | IN_UNMOUNT
    | IN_ONLYDIR
    | IN_DONT_FOLLOW
    | IN_EXCL_UNLINK
    | IN_MASK_ADD
    | IN_MASK_CREATE
    | IN_ONESHOT;
/// Flags that are not part of the stored event mask.
const CONTROL_BITS: u32 = IN_MASK_ADD | IN_MASK_CREATE | IN_ONLYDIR | IN_DONT_FOLLOW;

pub const IN_CLOSE: u32 = IN_CLOSE_WRITE | IN_CLOSE_NOWRITE;
pub const IN_MOVE: u32 = IN_MOVED_FROM | IN_MOVED_TO;
/// Request to the host filesystem's native notification source.
#[derive(Clone, Copy)]
pub struct HostWatch {
    pub op: u32,
    pub instance: u32,
    pub wd: i32,
    pub mask: u32,
}
impl HostWatch {
    pub(crate) const ADD: u32 = 0;
    pub(crate) const REMOVE: u32 = 1;
    pub(crate) const READ: u32 = 2;
    pub(crate) const CLOSE: u32 = 3;
    pub(crate) fn new(op: u32, instance: usize, wd: i32, mask: u32) -> Self {
        Self {
            op,
            instance: instance as u32,
            wd,
            mask,
        }
    }
}

const HEADER: usize = 16;
// Linux defaults to 16,384 queued events plus one reserved overflow record.
const MAX_EVENTS: usize = 16_384;
const INSTANCES: usize = crate::descriptors::LINUX_OBJECTS;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Id(pub u32, pub u64);
#[derive(Clone, Copy)]
struct Watch {
    id: Id,
    wd: i32,
    mask: u32,
}
pub(crate) struct Instance {
    watches: Buffer<Option<Watch>>,
    next: i32,
    bytes: Buffer<u8>,
    queued: usize,
    head: usize,
    used: usize,
    last: Option<usize>,
    overflow: bool,
    pub(crate) has_host: bool,
}
impl Instance {
    fn new() -> Result<Self, u32> {
        let mut bytes = Buffer::new();
        bytes.resize(HEADER, 0)?;
        Ok(Self {
            watches: Buffer::new(),
            next: 1,
            bytes,
            head: 0,
            queued: 0,
            used: 0,
            last: None,
            overflow: false,
            has_host: false,
        })
    }
    pub(crate) fn add(&mut self, id: Id, dir: bool, mask: u32) -> Result<i32, u32> {
        let stored = mask & !CONTROL_BITS;
        self.install(id, dir, mask, |previous, next| match previous {
            Some(_) if mask & IN_MASK_CREATE != 0 => Err(EEXIST),
            Some((wd, old)) if mask & IN_MASK_ADD != 0 => Ok((wd, old | stored)),
            Some((wd, _)) => Ok((wd, stored)),
            None => Ok((next, stored)),
        })
    }

    pub(crate) fn install(
        &mut self,
        id: Id,
        dir: bool,
        mask: u32,
        install: impl FnOnce(Option<(i32, u32)>, i32) -> Result<(i32, u32), u32>,
    ) -> Result<i32, u32> {
        if mask & !IN_ALL_MASK != 0
            || mask & IN_ALL_EVENTS == 0
            || mask & IN_MASK_CREATE != 0 && mask & IN_MASK_ADD != 0
        {
            return Err(EINVAL);
        }
        if mask & IN_ONLYDIR != 0 && !dir {
            return Err(ENOTDIR);
        }
        let existing = self
            .watches
            .iter()
            .position(|w| w.is_some_and(|w| w.id == id));
        let next = self.next.checked_add(1).ok_or(ENOSPC)?;
        let slot = if let Some(slot) =
            existing.or_else(|| self.watches.iter().position(Option::is_none))
        {
            slot
        } else {
            self.watches.extend(&[None]).map_err(|_| ENOSPC)?;
            self.watches.len() - 1
        };
        let previous = self.watches[slot].map(|w| (w.wd, w.mask));
        let (wd, effective) = install(previous, self.next)?;
        if wd == self.next {
            self.next = next;
        } else if !previous.is_some_and(|(old, _)| old == wd) {
            return Err(crate::EIO);
        }
        self.watches[slot] = Some(Watch {
            id,
            wd,
            mask: effective,
        });
        Ok(wd)
    }

    pub(crate) fn remove(&mut self, wd: i32) -> Result<(), u32> {
        self.forget(wd)?;
        self.enqueue(wd, IN_IGNORED, 0, &[]);
        Ok(())
    }
    pub(crate) fn host_wd(&self, wd: i32) -> bool {
        self.watches
            .iter()
            .flatten()
            .any(|w| w.wd == wd && crate::ninep::host_export_inode(w.id.0, w.id.1))
    }
    pub(crate) fn ingest(&mut self, mut records: &[u8]) -> Result<(), u32> {
        while !records.is_empty() {
            let header = records.get(..16).ok_or(crate::EIO)?;
            let wd = i32::from_le_bytes(header[..4].try_into().unwrap());
            let mask = u32::from_le_bytes(header[4..8].try_into().unwrap());
            let cookie = u32::from_le_bytes(header[8..12].try_into().unwrap());
            let len = u32::from_le_bytes(header[12..16].try_into().unwrap()) as usize;
            let name = records[16..].get(..len).ok_or(crate::EIO)?;
            if mask & IN_IGNORED != 0 {
                let _ = self.forget(wd);
            }
            if mask != IN_Q_OVERFLOW || !self.overflow {
                self.enqueue(
                    wd,
                    mask,
                    cookie,
                    name.split(|&c| c == 0).next().unwrap_or(&[]),
                );
                if mask == IN_Q_OVERFLOW {
                    self.overflow = true;
                }
            }
            records = &records[16 + len..];
        }
        Ok(())
    }
    pub(crate) fn forget(&mut self, wd: i32) -> Result<(), u32> {
        let w = self
            .watches
            .iter_mut()
            .find(|w| w.is_some_and(|w| w.wd == wd))
            .ok_or(EINVAL)?;
        *w = None;
        Ok(())
    }

    fn enqueue(&mut self, wd: i32, mask: u32, cookie: u32, name: &[u8]) {
        let len = if name.is_empty() {
            0
        } else {
            (name.len() + 1).next_multiple_of(HEADER)
        };
        if let Some(i) = self.last {
            let b = &self.bytes[i..self.used];
            if b.len() == HEADER + len
                && b[..4] == wd.to_le_bytes()
                && b[4..8] == mask.to_le_bytes()
                && b[8..12] == cookie.to_le_bytes()
                && b[16..].split(|&c| c == 0).next() == Some(name)
            {
                return;
            }
        }
        // Reclaim consumed storage in batches so short reads stay cheap.
        if self.head != 0 && self.head >= self.used - self.head {
            self.bytes.copy_within(self.head..self.used, 0);
            self.used -= self.head;
            self.last = self.last.map(|at| at - self.head);
            self.head = 0;
        }
        let end = self.used + HEADER + len;
        if self.queued >= MAX_EVENTS || (end + HEADER > self.bytes.len()
            && self.bytes.resize(end + HEADER, 0).is_err())
        {
            if !self.overflow {
                self.overflow = true;
                self.append(-1, IN_Q_OVERFLOW, 0, &[], 0);
            }
            return;
        }
        self.append(wd, mask, cookie, name, len);
    }
    fn append(&mut self, wd: i32, mask: u32, cookie: u32, name: &[u8], len: usize) {
        let end = self.used + HEADER + len;
        let b = &mut self.bytes[self.used..end];
        b.fill(0);
        b[..4].copy_from_slice(&wd.to_le_bytes());
        b[4..8].copy_from_slice(&mask.to_le_bytes());
        b[8..12].copy_from_slice(&cookie.to_le_bytes());
        b[12..16].copy_from_slice(&(len as u32).to_le_bytes());
        b[16..16 + name.len()].copy_from_slice(name);
        self.last = Some(self.used);
        self.used = end;
        self.queued += 1;
    }
    pub(crate) fn prefix(&self, max: usize) -> Result<&[u8], u32> {
        if self.queued == 0 {
            return Err(EAGAIN);
        }
        let mut n = self.head;
        while n < self.used {
            let end = n
                + HEADER
                + u32::from_le_bytes(self.bytes[n + 12..n + 16].try_into().unwrap()) as usize;
            if end - self.head > max {
                break;
            }
            n = end;
        }
        if n == self.head {
            Err(EINVAL)
        } else {
            Ok(&self.bytes[self.head..n])
        }
    }
    pub(crate) fn consume(&mut self, n: usize) {
        let end = self.head + n;
        while self.head < end {
            let at = self.head;
            if self.bytes[at + 4..at + 8] == IN_Q_OVERFLOW.to_le_bytes() {
                self.overflow = false;
            }
            self.head += HEADER
                + u32::from_le_bytes(self.bytes[at + 12..at + 16].try_into().unwrap()) as usize;
            self.queued -= 1;
        }
        if self.queued == 0 {
            self.used = 0;
            self.head = 0;
            self.last = None;
        }
    }
    pub(crate) fn ready(&self) -> bool {
        self.queued != 0
    }
    fn notify(&mut self, id: Id, mask: u32, cookie: u32, name: &[u8], unlinked: bool) {
        let Some(w) = self.watches.iter().flatten().find(|w| w.id == id).copied() else {
            return;
        };
        if self.has_host && crate::ninep::host_export_inode(id.0,id.1) { return; }
        if name.len() != 0 && unlinked && w.mask & IN_EXCL_UNLINK != 0 {
            return;
        }
        let hit = w.mask & mask & IN_ALL_EVENTS != 0;
        if hit {
            self.enqueue(w.wd, mask, cookie, name);
        }
        if hit && w.mask & IN_ONESHOT != 0 || mask & IN_DELETE_SELF != 0 {
            let _ = self.remove(w.wd);
        }
    }
}
pub(crate) struct Hub {
    slots: [Option<Instance>; INSTANCES],
    active: usize,
    cookie: u32,
}
impl Hub {
    pub(crate) const fn new() -> Self {
        Self {
            slots: [const { None }; INSTANCES],
            active: 0,
            cookie: 0,
        }
    }
    pub(crate) fn next(&self) -> Option<usize> {
        self.slots.iter().position(Option::is_none)
    }
    pub(crate) fn open(&mut self, n: usize) -> Result<(), u32> {
        self.slots[n] = Some(Instance::new()?);
        self.active += 1;
        Ok(())
    }
    pub(crate) fn close(&mut self, n: usize) {
        if self.slots[n].take().is_some() {
            self.active -= 1;
        }
    }
    pub(crate) fn active(&self) -> bool {
        self.active != 0
    }
    pub(crate) fn get(&self, n: usize) -> &Instance {
        self.slots[n].as_ref().unwrap()
    }
    pub(crate) fn get_mut(&mut self, n: usize) -> &mut Instance {
        self.slots[n].as_mut().unwrap()
    }
    pub(crate) fn cookie(&mut self) -> u32 {
        self.cookie = self.cookie.wrapping_add(1).max(1);
        self.cookie
    }
    pub(crate) fn send(&mut self, id: Id, mask: u32, cookie: u32, name: &[u8], unlinked: bool) {
        for i in self.slots.iter_mut().flatten() {
            i.notify(id, mask, cookie, name, unlinked);
        }
    }
}
#[cfg(target_arch = "dcpu32")]
pub fn inotify_init1(flags: u32) -> Result<i32, u32> {
    crate::transport::call_words([crate::protocol::INOTIFY_INIT, flags, 0, 0]).map(|r| r[1] as i32)
}
#[cfg(target_arch = "dcpu32")]
pub fn inotify_rm_watch(fd: i32, wd: i32) -> Result<(), u32> {
    crate::transport::call_words([crate::protocol::INOTIFY_REMOVE, fd as u32, wd as u32, 0])
        .map(|_| ())
}
#[cfg(target_arch = "dcpu32")]
pub fn inotify_add_watch(fd: i32, path: &[u8], mask: u32) -> Result<i32, u32> {
    if path.len() >= crate::PATH_MAX {
        return Err(crate::ENAMETOOLONG);
    }
    let mut packet = [0; crate::PATH_MAX + 4];
    packet[..4].copy_from_slice(&mask.to_le_bytes());
    packet[4..4 + path.len()].copy_from_slice(path);
    crate::transport::call_read_buffer(
        crate::protocol::INOTIFY_ADD,
        fd as u32,
        &packet[..4 + path.len()],
    )
    .map(|wd| wd as i32)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_native_registration_preserves_descriptor_and_filter() {
        let mut queue = Instance::new().unwrap();
        let node = Id(2, 1);
        assert_eq!(queue.install(node, false, IN_MODIFY, |_, _| Err(ENOSPC)), Err(ENOSPC));
        assert_eq!(queue.add(node, false, IN_ACCESS), Ok(1));
        assert_eq!(queue.install(node, false, IN_MODIFY, |_, _| Err(ENOSPC)), Err(ENOSPC));
        queue.notify(node, IN_MODIFY, 0, &[], false);
        assert!(!queue.ready());
        queue.notify(node, IN_ACCESS, 0, &[], false);
        assert!(queue.ready());
    }

    #[test]
    fn oneshot_name_and_removal_are_ordered() {
        let mut i = Instance::new().unwrap();
        let id = Id(2, 7);
        assert_eq!(i.add(id, true, IN_CREATE | IN_ONESHOT), Ok(1));
        i.notify(id, IN_CREATE, 0, b"entry", false);
        assert!(matches!(i.prefix(31), Err(EINVAL)));
        assert_eq!(&i.prefix(32).unwrap()[16..22], b"entry\0");
        i.consume(32);
        assert_eq!(i.prefix(16).unwrap()[4..8], IN_IGNORED.to_le_bytes());
        i.consume(16);
        assert!(!i.ready());
    }
    #[test]
    fn overflow_and_coalescing_preserve_stream() {
        let mut i = Instance::new().unwrap();
        i.enqueue(1, IN_CREATE, 0, b"x");
        i.enqueue(1, IN_CREATE, 0, b"x");
        assert_eq!(i.used, 32);
        for n in 1..MAX_EVENTS + 2 {
            i.enqueue(1, IN_MOVED_TO, n as u32, &[]);
        }
        let all = i.prefix(usize::MAX).unwrap();
        let overflow = 32 + (MAX_EVENTS - 1) * HEADER;
        assert_eq!(all.len(), overflow + HEADER);
        assert_eq!(all[overflow + 4..overflow + 8], IN_Q_OVERFLOW.to_le_bytes());
        i.consume(32);
        i.consume(overflow - 32 + HEADER);
        assert!(!i.overflow);
        i.enqueue(1, IN_MODIFY, 0, &[]);
        assert_eq!(i.prefix(HEADER).unwrap()[4..8], IN_MODIFY.to_le_bytes());
    }

    #[test]
    fn watches_and_instances_grow_and_recycle() {
        let mut hub = Hub::new();
        for n in 0..8 {
            assert_eq!(hub.next(), Some(n));
            hub.open(n).unwrap();
        }
        let stream = hub.get_mut(7);
        for n in 1..=128 {
            assert_eq!(stream.add(Id(1, n), false, IN_ACCESS), Ok(n as i32));
        }
        stream.notify(Id(1, 128), IN_ACCESS, 0, &[], false);
        assert_eq!(stream.prefix(16).unwrap()[..4], 128i32.to_le_bytes());
        hub.close(7);
        hub.open(7).unwrap();
        assert!(!hub.get(7).ready());
    }
}
