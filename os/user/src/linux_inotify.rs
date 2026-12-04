//! Inode watches and bounded Linux inotify event streams.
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
const HEADER: usize = 16;
const CAPACITY: usize = 4096;
const WATCHES: usize = 32;
pub(crate) const INSTANCES: usize = 4;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Id(pub u32, pub u64);
#[derive(Clone, Copy)]
struct Watch {
    id: Id,
    wd: i32,
    mask: u32,
}
pub(crate) struct Instance {
    watches: [Option<Watch>; WATCHES],
    next: i32,
    bytes: [u8; CAPACITY + HEADER],
    used: usize,
    last: Option<usize>,
    overflow: bool,
}
impl Instance {
    const fn new() -> Self {
        Self {
            watches: [None; WATCHES],
            next: 1,
            bytes: [0; CAPACITY + HEADER],
            used: 0,
            last: None,
            overflow: false,
        }
    }
    pub(crate) fn add(&mut self, id: Id, dir: bool, mask: u32) -> Result<i32, u32> {
        if mask & !IN_ALL_MASK != 0
            || mask & IN_ALL_EVENTS == 0
            || mask & IN_MASK_CREATE != 0 && mask & IN_MASK_ADD != 0
        {
            return Err(EINVAL);
        }
        if mask & IN_ONLYDIR != 0 && !dir {
            return Err(ENOTDIR);
        }
        let stored = mask & !CONTROL_BITS;
        if let Some(w) = self.watches.iter_mut().flatten().find(|w| w.id == id) {
            if mask & IN_MASK_CREATE != 0 {
                return Err(EEXIST);
            }
            w.mask = if mask & IN_MASK_ADD != 0 {
                stored | w.mask
            } else {
                stored
            };
            return Ok(w.wd);
        }
        let slot = self
            .watches
            .iter_mut()
            .find(|w| w.is_none())
            .ok_or(ENOSPC)?;
        let wd = self.next;
        self.next = self.next.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Watch {
            id,
            wd,
            mask: stored,
        });
        Ok(wd)
    }
    pub(crate) fn remove(&mut self, wd: i32) -> Result<(), u32> {
        let w = self
            .watches
            .iter_mut()
            .find(|w| w.is_some_and(|w| w.wd == wd))
            .ok_or(EINVAL)?;
        *w = None;
        self.enqueue(wd, IN_IGNORED, 0, &[]);
        Ok(())
    }
    fn enqueue(&mut self, wd: i32, mask: u32, cookie: u32, name: &[u8]) {
        let len = if name.is_empty() {
            0
        } else {
            (name.len() + 1).next_multiple_of(HEADER)
        };
        let end = self.used + HEADER + len;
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
        if end > CAPACITY && mask != IN_Q_OVERFLOW {
            if !self.overflow {
                self.overflow = true;
                self.enqueue(-1, IN_Q_OVERFLOW, 0, &[]);
            }
            return;
        }
        let b = &mut self.bytes[self.used..end];
        b.fill(0);
        b[..4].copy_from_slice(&wd.to_le_bytes());
        b[4..8].copy_from_slice(&mask.to_le_bytes());
        b[8..12].copy_from_slice(&cookie.to_le_bytes());
        b[12..16].copy_from_slice(&(len as u32).to_le_bytes());
        b[16..16 + name.len()].copy_from_slice(name);
        self.last = Some(self.used);
        self.used = end;
    }
    pub(crate) fn prefix(&self, max: usize) -> Result<&[u8], u32> {
        if self.used == 0 {
            return Err(EAGAIN);
        }
        let mut n = 0;
        while n < self.used {
            let end = n
                + HEADER
                + u32::from_le_bytes(self.bytes[n + 12..n + 16].try_into().unwrap()) as usize;
            if end > max {
                break;
            }
            n = end;
        }
        if n == 0 {
            Err(EINVAL)
        } else {
            Ok(&self.bytes[..n])
        }
    }
    pub(crate) fn consume(&mut self, n: usize) {
        let mut i = 0;
        while self.overflow && i < n {
            if self.bytes[i + 4..i + 8] == IN_Q_OVERFLOW.to_le_bytes() {
                self.overflow = false;
            }
            i += HEADER
                + u32::from_le_bytes(self.bytes[i + 12..i + 16].try_into().unwrap()) as usize;
        }
        self.bytes.copy_within(n..self.used, 0);
        self.used -= n;
        self.last = self.last.and_then(|i| i.checked_sub(n));
    }
    pub(crate) fn ready(&self) -> bool {
        self.used != 0
    }
    fn notify(&mut self, id: Id, mask: u32, cookie: u32, name: &[u8], unlinked: bool) {
        let Some(w) = self.watches.iter().flatten().find(|w| w.id == id).copied() else {
            return;
        };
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
    pub(crate) fn open(&mut self, n: usize) {
        self.slots[n] = Some(Instance::new());
        self.active += 1;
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
    fn oneshot_name_and_removal_are_ordered() {
        let mut i = Instance::new();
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
        let mut i = Instance::new();
        i.enqueue(1, IN_CREATE, 0, b"x");
        i.enqueue(1, IN_CREATE, 0, b"x");
        assert_eq!(i.used, 32);
        for n in 0..400 {
            i.enqueue(1, IN_MOVED_TO, n, &[]);
        }
        let all = i.prefix(10000).unwrap();
        assert_eq!(all.len(), CAPACITY + HEADER);
        assert_eq!(all[CAPACITY + 4..CAPACITY + 8], IN_Q_OVERFLOW.to_le_bytes());
        i.consume(CAPACITY + HEADER);
        assert!(!i.overflow);
    }
}
