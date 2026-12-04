//! Bounded epoll interest tables kept in static storage.
//!
//! The broker owns epoll descriptor lifetime, wait queues and the readiness of
//! the underlying files. This module only keeps the registration rules, so they
//! can be tested on the host without UART or a running kernel.
//!
//! Each registration is keyed by the descriptor number together with the open
//! file description. Two descriptors that share an open file therefore remain
//! distinct registrations, and a recycled number never inherits the state of
//! the previous file.

use crate::descriptors::OpenFile;
use crate::{EBADF, EEXIST, EINVAL, ENOENT, ENOSPC};

/// Maximum number of epoll instances, indexed by the broker's epoll number.
pub(crate) const EPOLL_MAX: usize = 8;
/// Maximum number of registrations in one epoll instance.
pub(crate) const INTEREST_MAX: usize = crate::descriptors::OPEN_MAX;
/// Size of one serialized `epoll_event` on the wire.
pub(crate) const EVENT: usize = 12;

pub(crate) const EPOLL_CTL_ADD: u32 = 1;
pub(crate) const EPOLL_CTL_DEL: u32 = 2;
pub(crate) const EPOLL_CTL_MOD: u32 = 3;

pub(crate) const EPOLLIN: u32 = 0x001;
pub(crate) const EPOLLPRI: u32 = 0x002;
pub(crate) const EPOLLOUT: u32 = 0x004;
pub(crate) const EPOLLERR: u32 = 0x008;
pub(crate) const EPOLLHUP: u32 = 0x010;
pub(crate) const EPOLLNVAL: u32 = 0x020;
pub(crate) const EPOLLET: u32 = 1 << 31;
pub(crate) const EPOLLONESHOT: u32 = 1 << 30;

/// Events reported regardless of the requested mask.
const ALWAYS: u32 = EPOLLERR | EPOLLHUP | EPOLLNVAL;
/// Events a caller may ask for.
const REQUESTABLE: u32 =
    EPOLLIN | EPOLLPRI | EPOLLOUT | EPOLLERR | EPOLLHUP | EPOLLET | EPOLLONESHOT;

#[derive(Clone, Copy)]
struct Registration {
    fd: u32,
    file: OpenFile,
    events: u32,
    data: u64,
    /// Events observed for this entry and not yet collected. For edge-triggered
    /// entries these are the bits latched by the edge and stay queued while
    /// the level is still held.
    pending: u32,
    /// Set for edge-triggered entries while the level is held, so the same
    /// edge is not queued twice.
    last_ready: u32,
    /// Set for one-shot entries after the event has been delivered.
    disarmed: bool,
}

#[derive(Clone, Copy)]
struct Instance {
    /// `None` marks a free slot.
    open: bool,
    /// Next registration to inspect first, so level-triggered entries are
    /// reported in turn across waits.
    cursor: usize,
    entries: [Option<Registration>; INTEREST_MAX],
}

impl Instance {
    const EMPTY: Self = Self {
        open: false,
        cursor: 0,
        entries: [None; INTEREST_MAX],
    };

    fn position(&self, fd: u32, file: OpenFile) -> Option<usize> {
        self.entries
            .iter()
            .position(|entry| entry.is_some_and(|entry| entry.fd == fd && entry.file == file))
    }
}

pub(crate) struct Epolls {
    instances: [Instance; EPOLL_MAX],
}

impl Epolls {
    pub(crate) const fn new() -> Self {
        Self {
            instances: [Instance::EMPTY; EPOLL_MAX],
        }
    }

    /// Mark epoll instance `ep` as open. The broker calls this when it creates
    /// the epoll descriptor and before any control call for it.
    pub(crate) fn open(&mut self, ep: usize) {
        if let Some(instance) = self.instances.get_mut(ep) {
            *instance = Instance {
                open: true,
                ..Instance::EMPTY
            };
        }
    }

    /// Add, remove or modify the registration of `fd` in epoll instance `ep`.
    pub(crate) fn control(
        &mut self,
        ep: usize,
        op: u32,
        fd: u32,
        file: OpenFile,
        events: u32,
        data: u64,
    ) -> Result<(), u32> {
        let instance = self.instance_mut(ep)?;
        let slot = instance.position(fd, file);
        match op {
            EPOLL_CTL_ADD => {
                if events & !REQUESTABLE != 0 {
                    return Err(EINVAL);
                }
                if slot.is_some() {
                    return Err(EEXIST);
                }
                let free = instance
                    .entries
                    .iter()
                    .position(Option::is_none)
                    .ok_or(ENOSPC)?;
                instance.entries[free] = Some(Registration {
                    fd,
                    file,
                    events,
                    data,
                    pending: 0,
                    last_ready: 0,
                    disarmed: false,
                });
                Ok(())
            }
            EPOLL_CTL_MOD => {
                if events & !REQUESTABLE != 0 {
                    return Err(EINVAL);
                }
                let entry = instance.entries[slot.ok_or(ENOENT)?]
                    .as_mut()
                    .expect("slot is occupied");
                entry.events = events;
                entry.data = data;
                // A modified entry starts a fresh interest: an edge-triggered
                // registration may report the current level again, and a
                // disarmed one-shot becomes armed again.
                entry.pending = 0;
                entry.last_ready = 0;
                entry.disarmed = false;
                Ok(())
            }
            EPOLL_CTL_DEL => {
                let slot = slot.ok_or(ENOENT)?;
                instance.entries[slot] = None;
                Ok(())
            }
            _ => Err(EINVAL),
        }
    }

    /// Refresh the readiness of every registration. `sample` receives the
    /// epoll instance index and the watched open file, and returns the
    /// readiness mask of the file, or `None` when the open file is dead, in
    /// which case the registration is dropped.
    pub(crate) fn observe(&mut self, mut sample: impl FnMut(usize, OpenFile) -> Option<u32>) {
        for (index, instance) in self.instances.iter_mut().enumerate() {
            if !instance.open {
                continue;
            }
            for entry in instance.entries.iter_mut() {
                let Some(registration) = entry else { continue };
                let Some(readiness) = sample(index, registration.file) else {
                    *entry = None;
                    continue;
                };
                let level = readiness & (registration.events | ALWAYS);
                registration.pending = if registration.disarmed {
                    0
                } else if registration.events & EPOLLET != 0 {
                    (registration.pending & level) | (level & !registration.last_ready)
                } else {
                    level
                };
                registration.last_ready = level;
            }
        }
    }

    /// Whether epoll instance `ep` has a registration that would be reported.
    pub(crate) fn ready(&self, ep: usize) -> bool {
        self.instances.get(ep).is_some_and(|instance| {
            instance.open
                && instance
                    .entries
                    .iter()
                    .flatten()
                    .any(|entry| entry.pending != 0)
        })
    }

    /// Serialize the reportable events of `ep` as 12-byte little-endian
    /// entries and return the number of events written. Level-triggered
    /// entries are collected in rotation, starting after the last one.
    pub(crate) fn collect(&mut self, ep: usize, out: &mut [u8]) -> usize {
        let Some(instance) = self.instances.get_mut(ep) else {
            return 0;
        };
        if !instance.open {
            return 0;
        }
        let mut count = 0;
        let first = instance.cursor;
        for step in 0..INTEREST_MAX {
            if (count + 1) * EVENT > out.len() {
                break;
            }
            let slot = (first + step) % INTEREST_MAX;
            let Some(registration) = instance.entries[slot].as_mut() else {
                continue;
            };
            if registration.pending == 0 {
                continue;
            }
            let start = count * EVENT;
            out[start..start + 4].copy_from_slice(&registration.pending.to_le_bytes());
            out[start + 4..start + EVENT].copy_from_slice(&registration.data.to_le_bytes());
            registration.pending = 0;
            instance.cursor = (slot + 1) % INTEREST_MAX;
            if registration.events & EPOLLONESHOT != 0 {
                registration.disarmed = true;
            }
            count += 1;
        }
        count
    }

    pub(crate) fn deliver(
        &mut self,
        ep: usize,
        out: &mut [u8],
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let before = self.instances[ep];
        let n = self.collect(ep, out);
        if n > 0 {
            if let Err(e) = copy(&out[..n * EVENT]) {
                self.instances[ep] = before;
                return Err(e);
            }
        }
        Ok(n)
    }

    /// Release epoll instance `ep` and all of its registrations.
    pub(crate) fn close(&mut self, ep: usize) {
        if let Some(instance) = self.instances.get_mut(ep) {
            *instance = Instance::EMPTY;
        }
    }

    pub(crate) fn any_watch(&self, ep: usize, check: impl Fn(OpenFile, u32) -> bool) -> bool {
        self.instances[ep]
            .entries
            .iter()
            .flatten()
            .any(|entry| !entry.disarmed && check(entry.file, entry.events))
    }

    pub(crate) fn active(&self) -> bool {
        self.instances.iter().any(|instance| instance.open)
    }

    /// Whether registering `target` in `ep` would create a cycle. The walk
    /// starts at `target` and follows the nested epoll registrations of each
    /// visited instance, looking for `ep`.
    pub(crate) fn would_cycle(
        &self,
        ep: usize,
        target: usize,
        which: impl Fn(OpenFile) -> Option<usize>,
    ) -> bool {
        if ep == target {
            return true;
        }
        if ep >= EPOLL_MAX || target >= EPOLL_MAX {
            return false;
        }
        let mut seen = [false; EPOLL_MAX];
        let mut pending = [0usize; EPOLL_MAX];
        let mut top = 0;
        seen[target] = true;
        pending[top] = target;
        top += 1;
        while top > 0 {
            top -= 1;
            let current = pending[top];
            let Some(instance) = self.instances.get(current) else {
                continue;
            };
            if !instance.open {
                continue;
            }
            for entry in instance.entries.iter().flatten() {
                let Some(next) = which(entry.file) else {
                    continue;
                };
                if next == ep {
                    return true;
                }
                if next < EPOLL_MAX && !seen[next] && top < EPOLL_MAX {
                    seen[next] = true;
                    pending[top] = next;
                    top += 1;
                }
            }
        }
        false
    }

    fn instance_mut(&mut self, ep: usize) -> Result<&mut Instance, u32> {
        let Some(instance) = self.instances.get_mut(ep) else {
            return Err(EBADF);
        };
        if !instance.open {
            return Err(EBADF);
        }
        Ok(instance)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use self::std::vec::Vec;
    use super::*;
    use crate::descriptors::OPEN_MAX;
    use crate::{EBADF, EEXIST, EINVAL, ENOENT, ENOSPC};

    const CONSOLE: OpenFile = OpenFile::Console(0, crate::pipe::End::Read);
    const PIPE: OpenFile = OpenFile::Pipe(1, crate::pipe::End::Read);
    const SOCKET: OpenFile = OpenFile::Socket(2);

    /// Readiness of the files used by the tests. `None` means the open file
    /// is dead.
    struct Source {
        console: Option<u32>,
        pipe: Option<u32>,
        socket: Option<u32>,
    }

    impl Source {
        fn at(mask: Option<u32>) -> Self {
            Self {
                console: mask,
                pipe: mask,
                socket: mask,
            }
        }

        fn set(&mut self, file: OpenFile, mask: Option<u32>) {
            match file {
                OpenFile::Console(..) => self.console = mask,
                OpenFile::Pipe(..) => self.pipe = mask,
                _ => self.socket = mask,
            }
        }

        fn get(&self, file: OpenFile) -> Option<u32> {
            match file {
                OpenFile::Console(..) => self.console,
                OpenFile::Pipe(..) => self.pipe,
                _ => self.socket,
            }
        }
    }

    fn sample(source: &Source) -> impl FnMut(usize, OpenFile) -> Option<u32> + '_ {
        move |_, file| source.get(file)
    }

    /// Open epoll instance 0 the way the broker does before control calls.
    fn opened() -> Epolls {
        let mut epolls = Epolls::new();
        epolls.open(0);
        epolls
            .control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 0)
            .unwrap();
        epolls
    }

    fn events(epolls: &mut Epolls, ep: usize) -> Vec<(u32, u64)> {
        let mut out = [0u8; 64];
        let count = epolls.collect(ep, &mut out);
        (0..count)
            .map(|i| {
                let at = i * EVENT;
                let mask = u32::from_le_bytes(out[at..at + 4].try_into().unwrap());
                let data = u64::from_le_bytes(out[at + 4..at + EVENT].try_into().unwrap());
                (mask, data)
            })
            .collect()
    }

    #[test]
    fn level_triggered_reports_every_wait() {
        let mut epolls = opened();
        let source = Source {
            console: Some(EPOLLIN),
            pipe: None,
            socket: None,
        };
        epolls.observe(sample(&source));
        assert!(epolls.ready(0));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 0)]);
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 0)]);
    }

    #[test]
    fn edge_triggered_reports_once_until_level_drops() {
        let mut epolls = opened();
        epolls
            .control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN | EPOLLET, 7)
            .unwrap();
        let mut source = Source {
            console: Some(EPOLLIN),
            pipe: None,
            socket: None,
        };
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 7)]);
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), []);
        source.set(CONSOLE, Some(0));
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), []);
        source.set(CONSOLE, Some(EPOLLIN));
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 7)]);
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), []);
    }

    #[test]
    fn new_bits_and_withdrawn_levels_are_sampled_independently() {
        let mut ep = opened();
        ep.control(
            0,
            EPOLL_CTL_MOD,
            0,
            CONSOLE,
            EPOLLIN | EPOLLOUT | EPOLLET,
            1,
        )
        .unwrap();
        ep.observe(|_, _| Some(EPOLLOUT));
        assert_eq!(events(&mut ep, 0), [(EPOLLOUT, 1)]);
        ep.observe(|_, _| Some(EPOLLIN | EPOLLOUT));
        assert_eq!(events(&mut ep, 0), [(EPOLLIN, 1)]);
        ep.control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN, 1)
            .unwrap();
        ep.observe(|_, _| Some(EPOLLIN));
        ep.observe(|_, _| Some(0));
        assert!(!ep.ready(0));
    }

    #[test]
    fn one_shot_disarms_until_modified() {
        let mut epolls = opened();
        epolls
            .control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN | EPOLLONESHOT, 1)
            .unwrap();
        let source = Source {
            console: Some(EPOLLIN),
            pipe: None,
            socket: None,
        };
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 1)]);
        assert!(!epolls.ready(0));
        epolls.observe(sample(&source));
        assert!(!epolls.ready(0));
        assert_eq!(events(&mut epolls, 0), []);
        epolls
            .control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN | EPOLLONESHOT, 2)
            .unwrap();
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 2)]);
    }

    #[test]
    fn dup_registrations_are_distinct() {
        let mut epolls = opened();
        epolls
            .control(0, EPOLL_CTL_ADD, 3, SOCKET, EPOLLIN, 1)
            .unwrap();
        epolls
            .control(0, EPOLL_CTL_ADD, 4, SOCKET, EPOLLIN, 2)
            .unwrap();
        assert_eq!(
            epolls.control(0, EPOLL_CTL_ADD, 3, SOCKET, EPOLLIN, 3),
            Err(EEXIST)
        );
        epolls.control(0, EPOLL_CTL_DEL, 3, SOCKET, 0, 0).unwrap();
        assert_eq!(
            epolls.control(0, EPOLL_CTL_DEL, 3, SOCKET, 0, 0),
            Err(ENOENT)
        );
        let source = Source {
            console: None,
            pipe: None,
            socket: Some(EPOLLIN),
        };
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 2)]);
    }

    #[test]
    fn same_number_with_other_file_is_other_registration() {
        let mut epolls = opened();
        epolls
            .control(0, EPOLL_CTL_ADD, 5, PIPE, EPOLLIN, 1)
            .unwrap();
        epolls
            .control(0, EPOLL_CTL_ADD, 5, SOCKET, EPOLLIN, 2)
            .unwrap();
        assert_eq!(
            epolls.control(0, EPOLL_CTL_MOD, 5, CONSOLE, EPOLLIN, 0),
            Err(ENOENT)
        );
        epolls.control(0, EPOLL_CTL_DEL, 5, PIPE, 0, 0).unwrap();
        let source = Source {
            console: None,
            pipe: None,
            socket: Some(EPOLLIN),
        };
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 2)]);
    }

    #[test]
    fn dead_open_file_is_dropped_and_can_be_readded() {
        let mut epolls = opened();
        let mut source = Source::at(None);
        epolls.observe(sample(&source));
        assert!(!epolls.ready(0));
        epolls
            .control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 9)
            .unwrap();
        source.set(CONSOLE, Some(EPOLLIN));
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 9)]);
    }

    #[test]
    fn close_and_recycle_clears_state() {
        let mut epolls = Epolls::new();
        assert!(!epolls.active());
        epolls.open(0);
        epolls
            .control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 1)
            .unwrap();
        assert!(epolls.active());
        epolls.close(0);
        assert!(!epolls.active());
        assert_eq!(
            epolls.control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 1),
            Err(EBADF)
        );
        epolls.open(0);
        assert!(epolls.active());
        assert!(!epolls.ready(0));
        assert_eq!(
            epolls.control(EPOLL_MAX, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 0),
            Err(EBADF)
        );
    }

    #[test]
    fn table_is_bounded() {
        let mut epolls = opened();
        for fd in 1..OPEN_MAX as u32 {
            epolls
                .control(0, EPOLL_CTL_ADD, fd, SOCKET, EPOLLIN, 0)
                .unwrap();
        }
        assert_eq!(
            epolls.control(0, EPOLL_CTL_ADD, 99, PIPE, EPOLLIN, 0),
            Err(ENOSPC)
        );
        let source = Source::at(Some(EPOLLIN));
        epolls.observe(sample(&source));
        let mut out = [0u8; 4];
        assert_eq!(epolls.collect(0, &mut out), 0);
        let mut out = [0u8; INTEREST_MAX * EVENT];
        assert_eq!(epolls.collect(0, &mut out), INTEREST_MAX);
    }

    #[test]
    fn invalid_operations_and_masks_are_rejected() {
        let mut epolls = Epolls::new();
        assert_eq!(
            epolls.control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 0),
            Err(EBADF)
        );
        epolls.open(0);
        epolls
            .control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 0)
            .unwrap();
        assert_eq!(
            epolls.control(0, EPOLL_CTL_MOD, 0, CONSOLE, 0x8000, 0),
            Err(EINVAL)
        );
        assert_eq!(
            epolls.control(0, EPOLL_CTL_ADD, 1, CONSOLE, 0x8000, 0),
            Err(EINVAL)
        );
        assert_eq!(epolls.control(0, 7, 0, CONSOLE, EPOLLIN, 0), Err(EINVAL));
        let source = Source {
            console: Some(EPOLLHUP),
            pipe: None,
            socket: None,
        };
        epolls.observe(sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLHUP, 0)]);
    }

    #[test]
    fn cycle_detection_follows_nested_registrations() {
        let mut epolls = Epolls::new();
        epolls.open(0);
        epolls
            .control(0, EPOLL_CTL_ADD, 0, SOCKET, EPOLLIN, 0)
            .unwrap();
        epolls.open(1);
        epolls
            .control(1, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 0)
            .unwrap();
        // Console is epoll 0, pipe is epoll 1.
        let which = |file: OpenFile| match file {
            OpenFile::Console(..) => Some(0),
            OpenFile::Pipe(..) => Some(1),
            _ => None,
        };
        assert!(epolls.would_cycle(0, 0, which));
        assert!(epolls.would_cycle(0, 1, which));
        assert!(!epolls.would_cycle(1, 0, which));
        epolls.control(1, EPOLL_CTL_DEL, 0, CONSOLE, 0, 0).unwrap();
        assert!(!epolls.would_cycle(0, 1, which));
    }
}
