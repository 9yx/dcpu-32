use crate::{session_windows::MAX_WINDOWS, EAGAIN, EINVAL, ENOENT, ENOSPC};

const FORMATS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClipboardOwner {
    pub process: u32,
    pub window: u32,
}

pub(crate) const WM_RENDERFORMAT: u32 = 0x0305;
pub(crate) const WM_DESTROYCLIPBOARD: u32 = 0x0307;
pub(crate) const WM_DRAWCLIPBOARD: u32 = 0x0308;
pub(crate) const WM_CHANGECBCHAIN: u32 = 0x030d;

pub(crate) struct ClipboardViewers {
    entries: [Option<ClipboardOwner>; MAX_WINDOWS],
    len: usize,
}

impl ClipboardViewers {
    pub(crate) const fn new() -> Self {
        Self { entries: [None; MAX_WINDOWS], len: 0 }
    }

    pub(crate) fn head(&self) -> Option<ClipboardOwner> {
        self.entries[0]
    }

    pub(crate) fn successor(&self, viewer: ClipboardOwner) -> Option<ClipboardOwner> {
        self.position(viewer).and_then(|index| self.next(index))
    }

    pub(crate) fn add(
        &mut self, viewer: ClipboardOwner, notify: impl FnOnce() -> Result<(), u32>,
    ) -> Result<(Option<ClipboardOwner>, bool), u32> {
        if let Some(index) = self.position(viewer) {
            return Ok((self.next(index), false));
        }
        if self.len == self.entries.len() {
            return Err(ENOSPC);
        }
        notify()?;
        let previous = self.head();
        self.entries.copy_within(..self.len, 1);
        self.entries[0] = Some(viewer);
        self.len += 1;
        Ok((previous, true))
    }

    pub(crate) fn remove(
        &mut self, viewer: ClipboardOwner, next: u32,
        complete: impl FnOnce(bool, Option<ClipboardOwner>) -> Result<(), u32>,
    ) -> Result<bool, u32> {
        let Some(index) = self.position(viewer) else {
            complete(false, None)?;
            return Ok(false);
        };
        if next != self.next(index).map_or(0, |viewer| viewer.window) {
            return Err(EINVAL);
        }
        complete(true, self.head().filter(|_| index != 0))?;
        self.entries.copy_within(index + 1..self.len, index);
        self.len -= 1;
        self.entries[self.len] = None;
        Ok(true)
    }

    pub(crate) fn discard(
        &mut self, remove: impl Fn(ClipboardOwner) -> bool,
        mut notify: impl FnMut(ClipboardOwner, u32, u32),
    ) {
        let mut len = 0;
        let mut removed = None;
        for index in 0..self.len {
            let viewer = self.entries[index].unwrap();
            if remove(viewer) {
                if len != 0 {
                    removed.get_or_insert(viewer.window);
                }
            } else {
                if let Some(window) = removed.take() {
                    notify(self.entries[len - 1].unwrap(), window, viewer.window);
                }
                self.entries[len] = Some(viewer);
                len += 1;
            }
        }
        if let Some(window) = removed {
            notify(self.entries[len - 1].unwrap(), window, 0);
        }
        self.entries[len..self.len].fill(None);
        self.len = len;
    }

    fn position(&self, viewer: ClipboardOwner) -> Option<usize> {
        self.entries[..self.len].iter().position(|&entry| entry == Some(viewer))
    }

    fn next(&self, index: usize) -> Option<ClipboardOwner> {
        self.entries.get(index + 1).copied().flatten()
    }
}

#[cfg(test)]
mod viewer_tests {
    use super::*;

    #[test]
    fn discarding_a_process_notifies_only_surviving_predecessors() {
        let mut chain = ClipboardViewers::new();
        let viewer = |window| ClipboardOwner {
            process: if matches!(window, 2 | 5 | 7) { 10 } else { 20 }, window,
        };
        for id in (1..=8).rev() {
            chain.add(viewer(id), || Ok(())).unwrap();
        }
        let mut events = [None; 3];
        let mut size = 0;
        chain.discard(|viewer| viewer.process == 20, |observer, removed, next| {
            events[size] = Some((observer, removed, next));
            size += 1;
        });
        assert_eq!(events, [Some((viewer(2), 3, 5)), Some((viewer(5), 6, 7)), Some((viewer(7), 8, 0))]);
        assert_eq!(chain.head(), Some(viewer(2)));
        assert_eq!(chain.successor(viewer(2)), Some(viewer(5)));
        assert_eq!(chain.successor(viewer(5)), Some(viewer(7)));
        assert_eq!(chain.successor(viewer(7)), None);
    }
}

#[derive(Clone, Copy, Default)]
struct Entry {
    format: u32,
    start: usize,
    len: usize,
    deferred: bool,
}

struct Upload {
    index: usize,
    format: u32,
    len: usize,
    received: usize,
}

pub(crate) struct Clipboard<'a> {
    entries: [Entry; FORMATS],
    count: usize,
    committed: &'a mut [u8],
    staging: &'a mut [u8],
    used: usize,
    upload: Option<Upload>,
    owner: Option<ClipboardOwner>,
}

impl<'a> Clipboard<'a> {
    pub(crate) fn new(committed: &'a mut [u8], staging: &'a mut [u8]) -> Self {
        Self {
            entries: [Entry::default(); FORMATS],
            count: 0,
            committed,
            staging,
            used: 0,
            upload: None,
            owner: None,
        }
    }

    pub(crate) fn owner(&self) -> Option<ClipboardOwner> {
        self.owner
    }

    pub(crate) fn count(&self) -> u32 {
        self.count as u32
    }

    pub(crate) fn empty(&mut self, owner: Option<ClipboardOwner>) {
        self.owner = owner;
        self.upload = None;
        self.count = 0;
        self.used = 0;
    }

    pub(crate) fn reset_process(&mut self, process: u32) -> Option<bool> {
        self.owner.filter(|owner| owner.process == process).map(|_| self.remove_owner())
    }

    pub(crate) fn window_destroyed(&mut self, window: u32) -> Option<bool> {
        self.owner.filter(|owner| owner.window == window).map(|_| self.remove_owner())
    }

    fn remove_owner(&mut self) -> bool {
        self.owner = None;
        let mut count = 0;
        for index in 0..self.count {
            let entry = self.entries[index];
            if !entry.deferred {
                self.entries[count] = entry;
                count += 1;
            }
        }
        let discarded = self.count != count;
        self.count = count;
        if let Some(upload) = self.upload.as_mut() {
            // An ordinary upload can outlive the previous owner's window.
            upload.index = self.entries[..count].iter().position(|entry| entry.format == upload.format).unwrap_or(count);
        }
        discarded
    }

    pub(crate) fn next_format(&self, previous: u32) -> u32 {
        let entries = &self.entries[..self.count];
        let next = if previous == 0 {
            entries.first()
        } else {
            self.index(previous).and_then(|index| entries.get(index + 1))
        };
        next.map_or(0, |entry| entry.format)
    }

    pub(crate) fn data(&self, format: u32) -> Result<&[u8], u32> {
        let entry = self.entries[self.index(format).ok_or(ENOENT)?];
        if entry.deferred {
            return Err(EAGAIN);
        }
        Ok(&self.committed[entry.start..entry.start + entry.len])
    }

    pub(crate) fn defer(&mut self, format: u32) -> Result<(), u32> {
        self.begin(format, 0)?;
        let index = self.index(format).unwrap();
        self.entries[index].deferred = true;
        Ok(())
    }

    pub(crate) fn begin(&mut self, format: u32, len: usize) -> Result<(), u32> {
        if format == 0 || self.upload.is_some() {
            return Err(EINVAL);
        }
        let index = self.index(format).unwrap_or(self.count);
        let replaced = if index < self.count { self.entries[index].len } else { 0 };
        if index == FORMATS || len > self.staging.len() || len > self.committed.len() - (self.used - replaced) {
            return Err(ENOSPC);
        }
        let upload = Upload { index, format, len, received: 0 };
        if len == 0 {
            self.publish(upload);
        } else {
            self.upload = Some(upload);
        }
        Ok(())
    }

    pub(crate) fn uploading(&self) -> bool {
        self.upload.is_some()
    }

    pub(crate) fn upload(&mut self, input: &[u8]) -> Result<(), u32> {
        let upload = self.upload.as_mut().ok_or(EINVAL)?;
        if input.len() > upload.len - upload.received {
            return Err(EINVAL);
        }
        let end = upload.received + input.len();
        self.staging[upload.received..end].copy_from_slice(input);
        upload.received = end;
        if end == upload.len {
            let upload = self.upload.take().unwrap();
            self.publish(upload);
        }
        Ok(())
    }

    pub(crate) fn cancel_upload(&mut self) {
        self.upload = None;
    }

    fn index(&self, format: u32) -> Option<usize> {
        self.entries[..self.count].iter().position(|entry| entry.format == format)
    }

    fn publish(&mut self, upload: Upload) {
        if upload.index == self.count {
            self.count += 1;
        } else {
            let old = self.entries[upload.index];
            let end = old.start + old.len;
            self.committed.copy_within(end..self.used, old.start);
            for (index, entry) in self.entries[..self.count].iter_mut().enumerate() {
                if index != upload.index && entry.start >= end {
                    entry.start -= old.len;
                }
            }
            self.used -= old.len;
        }
        let start = self.used;
        self.used += upload.len;
        self.committed[start..self.used].copy_from_slice(&self.staging[..upload.len]);
        self.entries[upload.index] = Entry { format: upload.format, start, len: upload.len, deferred: false };
    }
}
