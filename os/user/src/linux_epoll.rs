//! Epoll interest tables with fallible, on-demand watch storage.
//!
//! The broker owns epoll descriptor lifetime, wait queues and the readiness of
//! the underlying files. This module only keeps the registration rules, so they
//! can be tested on the host without UART or a running kernel.
//!
//! Each registration is keyed by the descriptor number together with the open
//! file description. Two descriptors that share an open file therefore remain
//! distinct registrations, and a recycled number never inherits the state of
//! the previous file.

use crate::allocator::Buffer;
use crate::descriptors::OpenFile;
use crate::{EBADF, EEXIST, EINVAL, ENOENT};

pub(crate) use crate::descriptors::LINUX_OBJECTS as EPOLL_MAX;
// Linux permits up to four edges between nested epoll instances.
const MAX_NESTED_EDGES: u8 = 4;
/// Size of one serialized `epoll_event` on the wire.
pub(crate) const EVENT: usize = 12;

use crate::linux_events::*;
const EPOLLNVAL: u32 = 0x020;
const ALWAYS: u32 = EPOLLERR | EPOLLHUP | EPOLLNVAL;
const EXCLUSIVE_MASK: u32 = EPOLLEXCLUSIVE | EPOLLIN | EPOLLOUT | EPOLLERR | EPOLLHUP | EPOLLET | EPOLLWAKEUP;
const REQUESTABLE: u32 = EXCLUSIVE_MASK | EPOLLPRI | EPOLLONESHOT | EPOLLRDHUP
    | EPOLLRDNORM | EPOLLRDBAND | EPOLLWRNORM | EPOLLWRBAND | EPOLLMSG;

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
    /// Exclusive edges consumed by a sleeping waiter on this observation.
    claimed: u32,
    /// Levels whose wakeup was consumed by another exclusive watcher.
    suppressed: u32,
    /// Set for one-shot entries after the event has been delivered.
    disarmed: bool,
}

struct Instance {
    /// `None` marks a free slot.
    open: bool,
    /// Next registration to inspect first, so level-triggered entries are
    /// reported in turn across waits.
    cursor: usize,
    entries: Buffer<Option<Registration>>,
}

impl Instance {
    const EMPTY: Self = Self {
        open: false,
        cursor: 0,
        entries: Buffer::new(),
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
            instances: [const { Instance::EMPTY }; EPOLL_MAX],
        }
    }

    pub(crate) fn vacant(&self) -> Option<usize> {
        self.instances.iter().position(|instance| !instance.open)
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
                if events & !REQUESTABLE != 0 || (events & EPOLLEXCLUSIVE != 0 && events & !EXCLUSIVE_MASK != 0) {
                    return Err(EINVAL);
                }
                if slot.is_some() {
                    return Err(EEXIST);
                }
                let free = match instance.entries.iter().position(Option::is_none) {
                    Some(slot) => slot,
                    None => {
                        let slot = instance.entries.len();
                        instance.entries.extend(&[None])?;
                        slot
                    }
                };
                instance.entries[free] = Some(Registration {
                    fd,
                    file,
                    events,
                    data,
                    pending: 0,
                    last_ready: u32::MAX,
                    suppressed: 0,
                    claimed: 0,
                    disarmed: false,
                });
                Ok(())
            }
            EPOLL_CTL_MOD => {
                if events & (!REQUESTABLE | EPOLLEXCLUSIVE) != 0 {
                    return Err(EINVAL);
                }
                let entry = instance.entries[slot.ok_or(ENOENT)?]
                    .as_mut()
                    .expect("slot is occupied");
                if entry.events & EPOLLEXCLUSIVE != 0 {
                    return Err(EINVAL);
                }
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
    pub(crate) fn observe(&mut self, waiting: &[bool; EPOLL_MAX], mut sample: impl FnMut(usize, OpenFile) -> Option<u32>) {
        for index in 0..self.instances.len() {
            let (prior, rest) = self.instances.split_at_mut(index);
            let instance = &mut rest[0];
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
                // ADD polls the current level independently, even if an earlier
                // exclusive registration already consumed a wakeup.
                let initial = registration.last_ready == u32::MAX;
                let mut raised = if initial { level } else { level & !registration.last_ready };
                if registration.events & EPOLLEXCLUSIVE != 0 {
                    registration.claimed = 0;
                    registration.suppressed &= level;
                    if !initial && raised != 0 {
                        for other in prior.iter().flat_map(|ep| ep.entries.iter().flatten()) {
                            if other.file == registration.file {
                                registration.suppressed |= other.claimed & raised;
                            }
                        }
                        raised &= !registration.suppressed;
                        if waiting[index] {
                            registration.claimed = raised;
                        }
                    }
                }
                registration.pending = if registration.disarmed {
                    0
                } else if registration.events & EPOLLET != 0 {
                    (registration.pending & level) | raised
                } else {
                    level & !registration.suppressed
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

    #[cfg(test)]
    fn collect(&mut self, ep: usize, out: &mut [u8]) -> usize {
        self.deliver(ep, out, |_| Ok(())).unwrap()
    }

    /// Consume events and advance the rotation only after a successful copy.
    pub(crate) fn deliver(
        &mut self,
        ep: usize,
        out: &mut [u8],
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
    ) -> Result<usize, u32> {
        let instance = self.instance_mut(ep)?;
        let slots = instance.entries.len();
        let first = instance.cursor;
        let mut count = 0;
        let mut scanned = 0;
        for offset in 0..slots {
            if count == out.len() / EVENT {
                break;
            }
            let slot = (first + offset) % slots;
            let Some(reg) = instance.entries[slot].as_ref().filter(|reg| reg.pending != 0) else {
                continue;
            };
            let start = count * EVENT;
            out[start..start + 4].copy_from_slice(&reg.pending.to_le_bytes());
            out[start + 4..start + EVENT].copy_from_slice(&reg.data.to_le_bytes());
            count += 1;
            scanned = offset + 1;
        }
        if count > 0 {
            copy(&out[..count * EVENT])?;
            for offset in 0..scanned {
                let slot = (first + offset) % slots;
                if let Some(reg) = instance.entries[slot].as_mut().filter(|reg| reg.pending != 0) {
                    reg.pending = 0;
                    reg.disarmed |= reg.events & EPOLLONESHOT != 0;
                }
            }
            instance.cursor = (first + scanned) % slots;
        }
        Ok(count)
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

    /// Return interests that can still rise without a change to the file.
    /// Use the last observation, never a new clock sample: a timer may have
    /// expired since observe(), in which case we still need its wakeup.
    pub(crate) fn wake_interests(&self, ep: usize) -> impl Iterator<Item = (OpenFile, i16)> + '_ {
        self.instances[ep].entries.iter().flatten().filter(|r| !r.disarmed).map(|r| {
            let observed = if r.last_ready == u32::MAX { 0 } else { r.last_ready };
            (r.file, (r.events & !observed) as i16)
        })
    }

    pub(crate) fn active(&self) -> bool {
        self.instances.iter().any(|instance| instance.open)
    }

    /// Compute the longest nested path including the proposed edge. A cycle
    /// keeps increasing the path length until it too exceeds the Linux limit.
    pub(crate) fn invalid_nesting(
        &self,
        ep: usize,
        target: usize,
        which: impl Fn(OpenFile) -> Option<usize>,
    ) -> bool {
        let mut depth = [0u8; EPOLL_MAX];
        for _ in 0..=MAX_NESTED_EDGES {
            let previous = depth;
            for (index, instance) in self.instances.iter().enumerate().filter(|(_, ep)| ep.open) {
                for child in instance.entries.iter().flatten().filter_map(|reg| which(reg.file)) {
                    depth[index] = depth[index].max(1 + previous[child]);
                }
                if index == ep {
                    depth[index] = depth[index].max(1 + previous[target]);
                }
                if depth[index] > MAX_NESTED_EDGES {
                    return true;
                }
            }
            if depth == previous {
                break;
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
    use crate::{EBADF, EEXIST, EINVAL, ENOENT};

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
    fn exclusive_control_rules() {
        let mut ep = Epolls::new();
        ep.open(0);
        for invalid in [EPOLLPRI, EPOLLONESHOT, EPOLLRDHUP, EPOLLRDNORM] {
            assert_eq!(ep.control(0, EPOLL_CTL_ADD, 4, PIPE, EPOLLEXCLUSIVE | invalid, 0), Err(EINVAL));
        }
        ep.control(0, EPOLL_CTL_ADD, 4, PIPE, EXCLUSIVE_MASK, 0).unwrap();
        assert_eq!(ep.control(0, EPOLL_CTL_MOD, 4, PIPE, EPOLLIN, 0), Err(EINVAL));
        ep.control(0, EPOLL_CTL_DEL, 4, PIPE, u32::MAX, 0).unwrap();
        ep.control(0, EPOLL_CTL_ADD, 4, PIPE, EPOLLIN, 0).unwrap();
        assert_eq!(ep.control(0, EPOLL_CTL_MOD, 4, PIPE, EPOLLEXCLUSIVE, 0), Err(EINVAL));
    }

    #[test]
    fn exclusive_wakes_sleepers_and_preserves_levels_and_edges() {
        for mode in [0, EPOLLET] {
            let mut ep = Epolls::new();
            for index in 0..4 {
                ep.open(index);
                let flags = if index == 3 { mode } else { mode | EPOLLEXCLUSIVE };
                ep.control(index, EPOLL_CTL_ADD, 4, PIPE, flags | EPOLLIN, 0).unwrap();
            }
            let mut waiting = [false; EPOLL_MAX];
            waiting[1] = true;
            waiting[2] = true;
            ep.observe(&waiting, |_, _| Some(0));
            ep.observe(&waiting, |_, _| Some(EPOLLIN));
            // Instance 0 receives the event but has no sleeper. Instance 1
            // consumes the exclusive wakeup. Instance 3 always receives it.
            for index in [0, 1, 3] {
                assert_eq!(events(&mut ep, index), [(EPOLLIN, 0)]);
            }
            assert!(!ep.ready(2));
            ep.observe(&waiting, |_, _| Some(EPOLLIN));
            assert_eq!(ep.ready(1), mode == 0);
            assert!(!ep.ready(2));
            // ADD already-ready source to a previously suppressed instance.
            ep.control(2, EPOLL_CTL_ADD, 5, PIPE, mode | EPOLLEXCLUSIVE | EPOLLIN, 5).unwrap();
            ep.observe(&waiting, |_, _| Some(EPOLLIN));
            assert_eq!(events(&mut ep, 2), [(EPOLLIN, 5)]);
            ep.observe(&waiting, |_, _| Some(0));
            waiting[1] = false;
            ep.observe(&waiting, |_, _| Some(EPOLLIN));
            assert!(ep.ready(2));
        }
    }

    #[test]
    fn level_triggered_reports_every_wait() {
        let mut epolls = opened();
        let source = Source {
            console: Some(EPOLLIN),
            pipe: None,
            socket: None,
        };
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert!(epolls.ready(0));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 0)]);
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 7)]);
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), []);
        source.set(CONSOLE, Some(0));
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), []);
        source.set(CONSOLE, Some(EPOLLIN));
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 7)]);
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
        ep.observe(&[false; EPOLL_MAX], |_, _| Some(EPOLLOUT));
        assert_eq!(events(&mut ep, 0), [(EPOLLOUT, 1)]);
        ep.observe(&[false; EPOLL_MAX], |_, _| Some(EPOLLIN | EPOLLOUT));
        assert_eq!(events(&mut ep, 0), [(EPOLLIN, 1)]);
        ep.control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN, 1)
            .unwrap();
        ep.observe(&[false; EPOLL_MAX], |_, _| Some(EPOLLIN));
        ep.observe(&[false; EPOLL_MAX], |_, _| Some(0));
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
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 1)]);
        assert!(!epolls.ready(0));
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert!(!epolls.ready(0));
        assert_eq!(events(&mut epolls, 0), []);
        epolls
            .control(0, EPOLL_CTL_MOD, 0, CONSOLE, EPOLLIN | EPOLLONESHOT, 2)
            .unwrap();
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert_eq!(events(&mut epolls, 0), [(EPOLLIN, 2)]);
    }

    #[test]
    fn dead_open_file_is_dropped_and_can_be_readded() {
        let mut epolls = opened();
        let mut source = Source::at(None);
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
        assert!(!epolls.ready(0));
        epolls
            .control(0, EPOLL_CTL_ADD, 0, CONSOLE, EPOLLIN, 9)
            .unwrap();
        source.set(CONSOLE, Some(EPOLLIN));
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
    fn instances_share_the_broker_object_limit_and_grow_watches_independently() {
        let mut epolls = Epolls::new();
        for index in 0..EPOLL_MAX {
            assert_eq!(epolls.vacant(), Some(index));
            epolls.open(index);
            for fd in 0..OPEN_MAX as u32 {
                epolls.control(index, EPOLL_CTL_ADD, fd, SOCKET, EPOLLIN, 0).unwrap();
            }
            // A recycled descriptor can also register a distinct open file.
            epolls.control(index, EPOLL_CTL_ADD, 0, PIPE, EPOLLIN, 1).unwrap();
        }
        assert_eq!(epolls.vacant(), None);
        epolls.observe(&[false; EPOLL_MAX], sample(&Source::at(Some(EPOLLIN))));
        let mut out = [0u8; (OPEN_MAX + 1) * EVENT];
        for index in 0..EPOLL_MAX {
            assert_eq!(epolls.collect(index, &mut out), OPEN_MAX + 1);
        }
        epolls.close(9);
        assert_eq!(epolls.vacant(), Some(9));
    }

    #[test]
    fn nesting_depth_includes_both_sides_of_the_new_edge() {
        let mut epolls = Epolls::new();
        let which = |file| match file { OpenFile::Socket(i) => Some(i), _ => None };
        for index in 0..6 { epolls.open(index); }
        for (parent, child) in [(0, 1), (1, 2), (3, 4), (4, 5)] {
            epolls.control(parent, EPOLL_CTL_ADD, 0, OpenFile::Socket(child), EPOLLIN, 0).unwrap();
        }
        assert!(!epolls.invalid_nesting(1, 3, which));
        assert!(epolls.invalid_nesting(2, 3, which));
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
        epolls.observe(&[false; EPOLL_MAX], sample(&source));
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
        assert!(epolls.invalid_nesting(0, 0, which));
        assert!(epolls.invalid_nesting(0, 1, which));
        assert!(!epolls.invalid_nesting(1, 0, which));
        epolls.control(1, EPOLL_CTL_DEL, 0, CONSOLE, 0, 0).unwrap();
        assert!(!epolls.invalid_nesting(0, 1, which));
    }
}
