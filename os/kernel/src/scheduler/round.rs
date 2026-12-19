//! Single-writer dispatch. The adapter runs a bounded cooperative slice per
//! CPU and must join all CPUs before returning. Only yield traps are accepted.
//! No worker borrows the scheduler or owns a pointer into its task table.
use super::{Context, Kernel};

/// CPU sets supplied by the dispatcher. Only the hard set is mandatory.
#[derive(Clone, Copy)]
pub struct CpuAffinity {
    pub hard: u32,
    pub preferred: u32,
}

impl CpuAffinity {
    pub fn target(self, available: u32) -> Option<usize> {
        let allowed = available & self.hard;
        let preferred = allowed & self.preferred;
        let mask = if preferred != 0 { preferred } else { allowed };
        (mask != 0).then(|| mask.trailing_zeros() as usize)
    }

    /// Keep a pinned peer's only CPU free even if the first task prefers it.
    pub fn pair(available: u32, [a, b]: [Self; 2]) -> Option<[usize; 2]> {
        let peer = available & b.hard;
        let reserved = if peer.is_power_of_two() { peer } else { 0 };
        let first = a.target(available & !reserved)?;
        let second = b.target(available & !(1 << first))?;
        Some([first, second])
    }
}

impl Kernel {
    /// Snapshot the other side of a committed fork before either process
    /// leaves the common return site. The owner joins both CPUs before
    /// allowing another scheduler operation.
    pub fn fork_peer(&self, parent: usize, child: usize) -> Option<(u32, Context)> {
        if parent == child || parent >= self.slot_end || child >= self.slot_end
            || ![parent, child].contains(&self.current) { return None; }
        let p = &self.tasks[parent];
        let c = &self.tasks[child];
        if c.parent != p.pid || p.frame.pc != c.frame.pc { return None; }
        let peer = self.ordinary_peer()?;
        let expected = if self.current == parent { c.pid } else { p.pid };
        (peer.0 == expected).then_some(peer)
    }

    /// Preview the next ordinary process without changing queue position.
    /// CPU 0 must join both workers before mutating the scheduler.
    pub fn ordinary_peer(&self) -> Option<(u32, Context)> {
        if self.current >= self.slot_end || self.realtime_candidates() != 0
            || self.has_sporadic() || self.groups.timed() { return None; }
        let peer = self.next_ordinary()?;
        if self.tasks[self.current].frame.root == self.tasks[peer].frame.root { return None; }
        for slot in [self.current, peer] {
            let t = &self.tasks[slot];
            if self.is_service(slot) || !self.eligible(slot) || t.process_id != t.pid
                || t.state != super::State::Ready || !matches!(t.interrupted, super::InterruptedCall::None)
                || t.signals.needs_user_entry() || t.cancellation.async_requested()
                || self.tasks[..self.slot_end].iter().enumerate().any(|(other, task)|
                    other != slot && task.alive() && task.frame.root == t.frame.root)
            { return None; }
        }
        Some((self.tasks[peer].pid, self.tasks[peer].frame))
    }

    /// Retire an undelivered architecture frame when its task has exited
    /// or the address space no longer belongs to this generation.
    pub fn owns_trap(&self, pid: u32, root: u32) -> bool {
        let Some(slot) = super::task_slot(pid) else { return false; };
        let task = &self.tasks[slot];
        slot < self.slot_end && task.pid == pid && task.thread_alive() && task.frame.root == root
    }

    pub fn selected_pid(&self) -> u32 {
        self.tasks[self.current].pid
    }

    /// Each element is a CPU assignment. Tasks sharing an address space
    /// cannot run together. The adapter receives only occupied
    /// lanes, up to N. Root identity stays kernel-owned.
    pub fn cooperative_round<const N: usize>(
        &mut self,
        mut write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
        run: impl FnOnce(&mut [Context]) -> bool,
    ) -> Option<usize> {
        let mut slots = [0; N];
        let mut frames = [Context::EMPTY; N];
        let mut used = 0;
        while used < N {
            if !self.eligible(self.current) { self.rotate(); }
            if self.selected(&mut write).is_null() { break; }
            let slot = self.current;
            let frame = self.tasks[slot].frame;
            for (i, task) in self.tasks[..self.slot_end].iter().enumerate() {
                if task.frame.root == frame.root { self.reserved |= 1 << i; }
            }
            slots[used] = slot;
            frames[used] = frame;
            used += 1;
        }
        // The exclusive borrow prevents any concurrent syscall, fork, exec,
        // signal delivery or slot reuse until the adapter has joined.
        self.reserved = 0;
        if used == 0 { return Some(0); }
        if !run(&mut frames[..used]) || (0..used).any(|i| {
            frames[i].root != self.tasks[slots[i]].frame.root
        }) { return None; }
        for i in 0..used {
            self.tasks[slots[i]].frame = frames[i];
        }
        // Move the head by one. Moving past the last assigned CPU can
        // permanently skip a sibling whose root was already reserved.
        self.current = slots[0];
        self.rotate();
        Some(used)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn placement_obeys_hard_masks_and_never_double_books() {
        for active in 0..8 {
            for a in 0..8 {
                for b in 0..8 {
                    let tasks = [a, b].map(|hard| CpuAffinity { hard, preferred: 2 });
                    let possible = (0..3).any(|i| active & a & (1 << i) != 0
                        && active & b & !(1 << i) != 0);
                    let pair = CpuAffinity::pair(active, tasks);
                    assert_eq!(pair.is_some(), possible);
                    if let Some([x, y]) = pair {
                        assert_ne!(x, y);
                        assert_ne!(active & a & (1 << x), 0);
                        assert_ne!(active & b & (1 << y), 0);
                    }
                }
            }
        }
        let task = CpuAffinity { hard: 6, preferred: 4 };
        assert_eq!(task.target(7), Some(2));
        assert_eq!(task.target(3), Some(1));
        assert_eq!(task.target(1), None);
    }

    fn deny(_: u32, _: u32, _: &[u8]) -> Result<(), u32> { Err(14) }

    #[test]
    fn independent_peer_preserves_order_and_rejects_shared_roots() {
        let mut k = Kernel::new();
        assert!(k.ordinary_peer().is_none());
        k.start(&[[1, 10, 0], [2, 20, 0], [3, 30, 0], [4, 40, 0]], 0);
        assert!(k.ordinary_peer().is_none()); // service next
        k.current = 2;
        assert!(k.fork_peer(2, 3).is_none());
        let (pid, next) = k.ordinary_peer().unwrap();
        assert_eq!((k.current, pid, next.pc, next.root), (2, 4, 40, 4));
        assert!(k.owns_trap(pid, next.root));
        assert!(!k.owns_trap(pid, 3));
        assert!(!k.owns_trap(pid + dcpu32_os_abi::MAX_TASKS as u32, next.root));
        k.mask_exchange(3, 0);
        assert!(k.ordinary_peer().is_none());
        k.restore_exchange_mask(3);
        assert!(k.ordinary_peer().is_some());
        k.tasks[0].frame.root = 4;
        assert!(k.ordinary_peer().is_none());
        k.tasks[0].frame.root = 3;
        assert!(k.ordinary_peer().is_none());
        k.tasks[0].frame.root = 1;
        k.tasks[3].stopped = true;
        assert_eq!(k.ordinary_peer().unwrap().1.pc, 10);
        k.rotate();
        assert_eq!(k.current, 0);
    }

    #[test]
    fn exclusive_roots_and_fair_resume() {
        let mut k = Kernel::new();
        k.start(&[[0, 10, 0], [1, 20, 0], [0, 30, 0], [3, 40, 0]], 0);
        k.tasks[3].stopped = true;
        for expected in [[10, 20], [21, 30], [31, 22], [11, 23]] {
            assert_eq!(k.cooperative_round::<8>(deny, |frames| {
                assert_eq!(frames.len(), 2);
                for (frame, pc) in frames.iter_mut().zip(expected) {
                    assert_eq!(frame.pc, pc);
                    frame.pc += 1;
                }
                true
            }), Some(2));
        }
    }

    #[test]
    fn failed_round_commits_no_frames_and_releases_slots() {
        let mut k = Kernel::new();
        k.start(&[[0, 10, 0], [1, 20, 0]], 0);
        for success in [false, true] {
            assert_eq!(k.cooperative_round::<2>(deny, |frames| {
                assert_eq!(frames.len(), 2);
                frames[0].pc = 99;
                if success { frames[1].root = 99; }
                success
            }), None);
            assert_eq!(k.tasks[0].frame.pc, 10);
            assert_eq!(k.tasks[1].frame.pc, 20);
            assert!(k.eligible(0) && k.eligible(1));
        }
        k.tasks[0].stopped = true;
        k.tasks[1].stopped = true;
        assert_eq!(k.cooperative_round::<8>(deny, |_| panic!()), Some(0));
    }
}
