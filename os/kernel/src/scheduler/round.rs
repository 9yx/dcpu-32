//! Single-writer dispatch. The coordinator can account for an exclusively
//! returned frame before joining all CPUs. Dispatch and root reuse wait for join.
//! No worker borrows the scheduler or owns a pointer into its task table.
use super::{Context, DispatchTimer, Kernel, Scheduling};
use dcpu32_os_abi::process::SCHED_OTHER;
use dcpu32_os_abi::CPU_CLOCK_THREAD;

/// Private ordinary scheduling state. It travels with the architecture
/// frame and contains no references into the coordinator's task table.
#[derive(Clone, Copy)]
pub struct WorkerRun {
    epoch: u64,
    pid: u32,
    root: u32,
    period: u32,
    used: u32,
    demand: crate::smp::Demand,
    first: Option<u32>,
    last: Option<u32>,
    ids: Option<[u32; 2]>,
    process_clock: Option<(u64, u32)>,
    thread_us: u64,
    allow_yield: bool,
}

impl WorkerRun {
    pub fn job_ids(&self) -> Option<[u32; 2]> { self.ids }
    pub fn can_yield(&self) -> bool { self.allow_yield && self.first.is_none() }

    /// Only a live interval can answer. A resumed frame carries the
    /// previous charge, never the wall time spent waiting for a peer.
    pub fn self_clock(&self, kind: u32, elapsed: u64) -> Option<[u32; 4]> {
        self.ids?;
        if self.last.is_some() { return None; }
        let (base, id) = match kind {
            0 => self.process_clock?,
            CPU_CLOCK_THREAD => (self.thread_us, self.pid),
            _ => return None,
        };
        let us = base.saturating_add(u64::from(self.first.unwrap_or(0)))
            .saturating_add(elapsed.min(u64::from(u32::MAX)));
        Some([us as u32, (us >> 32) as u32, id, 0])
    }

    /// Close the interval on the executing CPU before offering the frame.
    pub fn finish(&mut self, elapsed: u32, interrupted: bool) {
        assert!(self.last.is_none());
        if interrupted { self.allow_yield = false; }
        self.demand.observe(elapsed, interrupted, self.period);
        Scheduling::charge_interval(&mut self.used, elapsed, self.period);
        self.last = Some(elapsed);
    }

    pub fn resume(&mut self, timer: DispatchTimer, now: u64) -> Option<DispatchTimer> {
        if !self.can_yield() { return None; }
        let rest = timer.after_yield(self.last?, now)?;
        self.first = self.last.take();
        self.used = 0;
        Some(rest)
    }
}

impl Kernel {
    /// Only the selected process may submit its register message before
    /// join. Peer traps retain scheduler order. A timer or a filter can
    /// change another task, so those calls must wait for all CPU charges.
    pub fn can_submit_worker_call(&self, pid: u32, frame: &Context) -> bool {
        use super::{A, EX, SERVER, SERVER_PID, State};
        let task = &self.tasks[self.current];
        frame.regs[EX] == 1 && frame.regs[A] == SERVER_PID
            && task.pid == pid && task.process_id == pid && self.owns_trap(pid, frame.root)
            && !self.is_service(self.current) && task.state == State::Ready
            && task.filter.is_none() && self.continue_trap.is_none()
            && task.signals.deliverable() == 0 && !task.cancellation.async_requested()
            && !task.cpu_times.has_cpu_limit() && !self.timers.has_cpu_deadlines(self.current)
            && !self.has_deadlines() && self.tasks[SERVER].state != State::Dead
    }

    /// Issue a fresh epoch even when a previous launch was cancelled.
    /// A spinning thread gets one extra turn per sequence of yields.
    pub fn prepare_worker(&mut self, pid: u32, root: u32) -> Option<(DispatchTimer, WorkerRun)> {
        let timer = self.worker_timer(pid, root)?;
        let ids = self.worker_job_ids(pid, root);
        let slot = super::task_slot(pid)?;
        let process_clock = ids.and_then(|_| self.cpu_clock_target(slot, 0).ok())
            .filter(|&leader| leader == slot)
            .map(|_| (self.tasks[slot].cpu_times.total_us(), self.visible_process_id(slot, pid)));
        let task = &mut self.tasks[slot];
        if task.scheduling.policy != SCHED_OTHER { return None; }
        task.worker_epoch = task.worker_epoch.wrapping_add(1);
        Some((timer, WorkerRun {
            epoch: task.worker_epoch, pid, root, period: timer.weight(),
            used: task.scheduling.slice_used, demand: task.demand, first: None, last: None,
            ids, process_clock, thread_us: task.thread_cpu_us,
            allow_yield: ids.is_some() && !task.yielded_locally,
        }))
    }

    /// Only the coordinator writes aggregate clocks. A completed frame
    /// must no longer be executable or available to a thief.
    pub fn commit_worker(&mut self, pid: u32, root: u32, cpu: usize, run: WorkerRun)
        -> Option<(Option<u32>, u32)>
    {
        let last = run.last?;
        if (pid, root) != (run.pid, run.root) || cpu >= u32::BITS as usize || !self.owns_trap(pid, root) {
            return None;
        }
        let slot = super::task_slot(pid)?;
        let task = &mut self.tasks[slot];
        if task.worker_epoch != run.epoch || task.scheduling.policy != SCHED_OTHER { return None; }
        task.worker_epoch = task.worker_epoch.wrapping_add(1);
        task.last_worker = Some(cpu as u8);
        task.demand = run.demand;
        task.scheduling.slice_used = run.used;
        task.yielded_locally |= run.first.is_some();
        self.charge_totals(slot, false, u64::from(last) + u64::from(run.first.unwrap_or(0)));
        Some((run.first, last))
    }

    /// Retire a detached timer interrupt without selecting its task just
    /// to replay interrupt_trap. The coordinator retains the current turn.
    pub fn commit_worker_irq(&mut self, pid: u32, root: u32, cpu: usize, run: WorkerRun, pc: u32)
        -> Option<(Option<u32>, u32)>
    {
        let slot = super::task_slot(pid)?;
        let charge = self.commit_worker(pid, root, cpu, run)?;
        self.tasks[slot].frame.pc = pc;
        self.tasks[slot].yielded_locally = false;
        Some(charge)
    }

    /// A placement hint for joined workers, never a constraint. The task
    /// owns its history so a fork or a recycled slot starts without a hint.
    pub fn worker_mask(&self, pid: u32) -> u32 {
        let Some(slot) = super::task_slot(pid) else { return 0; };
        let task = &self.tasks[slot];
        if task.pid != pid || !task.thread_alive() { return 0; }
        task.last_worker.map_or(0, |cpu| 1 << cpu)
    }

    /// Charge a completed application slice before handling either trap.
    /// This also covers a peer killed before its queued trap is consumed.
    pub fn record_worker(&mut self, pid: u32, cpu: usize, user_us: u32) {
        let Some(slot) = super::task_slot(pid) else { return; };
        if self.is_service(slot) { return; }
        let task = &mut self.tasks[slot];
        if task.pid == pid && task.thread_alive() && cpu < u32::BITS as usize {
            task.last_worker = Some(cpu as u8);
            let period = super::clock::quantum_us(task.nice);
            task.demand.observe(user_us, false, period);
            self.charge_execution(slot, slot, false, user_us, false);
        }
    }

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
        Some(self.ordinary_batch::<2>()?[1])
    }

    /// Preview a contiguous prefix of the eligible queue, including the
    /// selected task. Never skip a service, shared root or pending signal
    /// to fill a lane. Only the coordinator can commit the resulting traps.
    pub fn ordinary_batch<const N: usize>(&self) -> Option<[(u32, Context); N]> {
        let mut batch = [(0, Context::EMPTY); N];
        (N > 0 && self.ordinary_prefix(&mut batch, &[]) == N).then_some(batch)
    }

    pub fn ordinary_prefix(&self, batch: &mut [(u32, Context)], returned: &[(u32, u32)]) -> usize {
        if self.current >= self.slot_end || !self.eligible(self.current)
            || self.realtime_candidates() != 0 || self.has_sporadic() || self.groups.timed() {
            return 0;
        }
        let order = (self.current..self.slot_end).chain(0..self.current)
            .filter(|&slot| self.eligible(slot));
        let mut used = 0;
        for (entry, slot) in batch.iter_mut().zip(order) {
            let t = &self.tasks[slot];
            // A saved exception still owns this process. Do not execute
            // its old context again or bypass it to fill another lane.
            if returned.contains(&(t.pid, t.frame.root))
                || self.is_service(slot) || t.process_id != t.pid
                || t.state != super::State::Ready || !matches!(t.interrupted, super::InterruptedCall::None)
                || t.signals.needs_user_entry() || t.cancellation.async_requested()
                || self.tasks[..self.slot_end].iter().enumerate().any(|(other, task)|
                    other != slot && task.alive() && task.frame.root == t.frame.root)
            { break; }
            *entry = (t.pid, t.frame);
            used += 1;
        }
        used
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
    use crate::smp::CpuAffinity;
    #[test]
    fn placement_moves_a_chain_for_a_pinned_peer_and_rejects_partial_rounds() {
        let mut tasks = core::array::from_fn::<_, 8, _>(|i| CpuAffinity { hard: 3 << i, preferred: 1 << i });
        tasks[7].hard = 1;
        assert_eq!(CpuAffinity::place(255, &tasks), Some([1, 2, 3, 4, 5, 6, 7, 0]));
        assert_eq!(CpuAffinity::place::<7>(255, &tasks), None);
        assert_eq!(CpuAffinity::place::<8>(127, &tasks), None);
        tasks[5].hard = 1;
        assert_eq!(CpuAffinity::place::<8>(255, &tasks), None);
    }

    #[test]
    fn placement_matches_exhaustive_queue_order_on_three_cpus() {
        let choices = [[0,1,2], [0,2,1], [1,0,2], [1,2,0], [2,0,1], [2,1,0]];
        for hard in 0..512 {
            for soft in 0..512 {
                let tasks = [0, 3, 6].map(|shift| CpuAffinity {
                    hard: (hard >> shift) & 7, preferred: (soft >> shift) & 7,
                });
                let score = |cpus: [usize; 3]| {
                    let mut rank = 0;
                    for (t, cpu) in tasks.iter().zip(cpus) {
                        if t.hard & (1 << cpu) == 0 { return None; }
                        rank = rank * 2 + i32::from(t.preferred & (1 << cpu) != 0);
                    }
                    Some(rank)
                };
                let expected = choices.iter().copied().filter_map(score).max();
                let actual = CpuAffinity::place(7, &tasks);
                assert_eq!(actual.is_some(), expected.is_some());
                if let Some(cpus) = actual {
                    assert!(choices.contains(&cpus));
                    assert_eq!(score(cpus), expected);
                }
            }
        }
    }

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

    #[test]
    fn pair_honors_both_preferences_when_feasible() {
        for active in 0..8 {
            for hard in 0..64 {
                for soft in 0..64 {
                    let [a, b] = [0, 3].map(|shift| CpuAffinity {
                        hard: (hard >> shift) & 7, preferred: (soft >> shift) & 7,
                    });
                    let possible = (0..3).any(|i| active & a.hard & a.preferred & (1 << i) != 0
                        && active & b.hard & b.preferred & !(1 << i) != 0);
                    if possible {
                        let [x, y] = CpuAffinity::pair(active, [a, b]).unwrap();
                        assert_ne!(a.preferred & (1 << x), 0);
                        assert_ne!(b.preferred & (1 << y), 0);
                    }
                }
            }
        }
        let any = CpuAffinity { hard: 6, preferred: 0 };
        let local = CpuAffinity { preferred: 2, ..any };
        assert_eq!(CpuAffinity::pair(6, [any, local]), Some([2, 1]));
        assert_eq!(CpuAffinity::pair(6, [local, local]), Some([1, 2]));
    }

    #[test]
    fn spinning_task_cannot_win_an_extra_turn_in_consecutive_rounds() {
        use dcpu32_os_abi::process::SCHED_YIELD;
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0]], 0);
        k.current = 2;
        let (timer, mut run) = k.prepare_worker(3, 2).unwrap();
        assert!(run.can_yield());
        run.finish(1, false);
        run.resume(timer, 1).unwrap();
        run.finish(1, false);
        k.commit_worker(3, 2, 0, run).unwrap();
        let mut frame = k.tasks[2].frame;
        frame.regs[super::super::EX] = SCHED_YIELD;
        k.syscall_trap(frame, |_,_| unreachable!(), |_| unreachable!(), |_| unreachable!(), |_| unreachable!());
        assert!(!k.prepare_worker(3, 2).unwrap().1.can_yield());
        k.current = 2;
        k.interrupt_trap(frame);
        assert!(k.prepare_worker(3, 2).unwrap().1.can_yield());
        k.tasks[2].filter = Some(0);
        assert!(!k.prepare_worker(3, 2).unwrap().1.can_yield());
    }

    #[test]
    fn early_call_preserves_fifo_and_excludes_side_effects() {
        use super::super::{A, EX, SERVER, SERVER_PID, State};
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        let mut f = k.tasks[2].frame;
        f.regs[EX] = 1;
        f.regs[A] = SERVER_PID;
        assert!(k.can_submit_worker_call(3, &f));
        assert!(!k.can_submit_worker_call(4, &f));
        f.root = 3;
        assert!(!k.can_submit_worker_call(3, &f));
        f.root = 2;
        f.regs[A] = 0;
        assert!(!k.can_submit_worker_call(3, &f));
        f.regs[A] = SERVER_PID;
        f.regs[EX] = 0;
        assert!(!k.can_submit_worker_call(3, &f));
        f.regs[EX] = 1;
        k.tasks[2].filter = Some(0);
        assert!(!k.can_submit_worker_call(3, &f));
        k.tasks[2].filter = None;
        k.alarming = 1 << 3;
        assert!(!k.can_submit_worker_call(3, &f));
        k.alarming = 0;
        k.call(SERVER, 3);
        assert!(k.can_submit_worker_call(3, &f));
        k.syscall_trap(f, |_,_| unreachable!(), |_| unreachable!(), |_| unreachable!(), |_| unreachable!());
        assert_eq!(k.calls.pending(), &[3, 2]);
        assert!(matches!(k.tasks[2].state, State::Sending));
        assert!(!k.can_submit_worker_call(3, &f));
    }

    #[test]
    fn boot_cpu_claim_preserves_peer_identity_and_both_charges() {
        let queue = crate::smp::YieldQueue::EMPTY;
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        let (timer, mut run) = k.prepare_worker(4, 3).unwrap();
        run.finish(41, false);
        queue.offer(7);
        assert_eq!(queue.steal(0), Some(7));
        assert_eq!(queue.steal(1), None);
        assert_eq!(queue.ready_returns(), 0);
        run.resume(timer, 100).unwrap();
        run.finish(13, false);
        queue.publish_return(7);
        assert_eq!(queue.ready_returns(), 1 << 7);
        assert_eq!(k.commit_worker(4, 3, 0, run), Some((Some(41), 13)));
        assert_eq!(k.commit_worker(4, 3, 0, run), None);
        assert_eq!(k.worker_mask(4), 1);
        assert_eq!(k.tasks[3].thread_cpu_us, 54);
        assert_eq!(k.tasks[2].thread_cpu_us, 0);
        assert_eq!(k.selected_pid(), 3);
    }

    #[test]
    fn expired_claim_returns_only_the_original_interval_once() {
        let queue = crate::smp::YieldQueue::EMPTY;
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0]], 0);
        k.current = 2;
        let (timer, mut run) = k.prepare_worker(3, 2).unwrap();
        run.finish(10_000, false);
        queue.offer(1);
        let home = queue.steal(2).unwrap();
        assert_eq!(queue.ready_returns(), 0);
        assert!(run.resume(timer, 10_001).is_none());
        queue.publish_return(home);
        assert_eq!(queue.ready_returns(), 1 << home);
        assert_eq!(k.commit_worker(3, 2, home, run), Some((None, 10_000)));
        assert_eq!(k.worker_mask(3), 1 << home);
        assert!(k.commit_worker(3, 2, home, run).is_none());
        assert_eq!(k.tasks[2].thread_cpu_us, 10_000);
    }

    #[test]
    fn local_yield_charges_both_runs_and_only_the_second_against_the_new_slice() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0]], 0);
        k.current = 2;
        let (timer, mut run) = k.prepare_worker(3, 2).unwrap();
        run.finish(3000, false);
        let rest = run.resume(timer, 4000).unwrap();
        assert_eq!(rest.deadline(4000), 11000);
        assert!(k.commit_worker(3, 2, 0, run).is_none());
        run.finish(2000, true);
        assert_eq!(run.used, 2000);
        assert!(run.resume(rest, 7000).is_none());
        assert_eq!(k.tasks[2].thread_cpu_us, 0);
        assert_eq!(k.commit_worker(3, 2, 1, run), Some((Some(3000), 2000)));
        assert_eq!(k.tasks[2].thread_cpu_us, 5000);
        assert_eq!(k.worker_timer(3, 2).unwrap().deadline(0), 8000);
        assert!(k.commit_worker(3, 2, 1, run).is_none());
        assert!(k.commit_worker(3 + dcpu32_os_abi::MAX_TASKS as u32, 2, 1, run).is_none());
        assert_eq!(k.tasks[2].thread_cpu_us, 5000);
    }

    #[test]
    fn retired_irq_preserves_selection_registers_and_exactly_one_charge() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        k.tasks[3].frame.regs[0] = 77;
        k.tasks[3].yielded_locally = true;
        let (_, mut run) = k.prepare_worker(4, 3).unwrap();
        run.finish(352, true);
        assert_eq!(k.commit_worker_irq(4, 2, 1, run, 99), None);
        assert_eq!(k.commit_worker_irq(4, 3, 1, run, 44), Some((None, 352)));
        assert_eq!(k.commit_worker_irq(4, 3, 1, run, 99), None);
        assert_eq!(k.selected_pid(), 3);
        let (_, frame) = k.ordinary_peer().unwrap();
        assert_eq!((frame.pc, frame.regs[0]), (44, 77));
        assert_eq!(k.tasks[3].thread_cpu_us, 352);
        assert!(!k.tasks[3].yielded_locally);
    }

    #[test]
    fn cancelled_dispatch_cannot_replace_the_latest_worker_state() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0]], 0);
        k.current = 2;
        let (_, mut stale) = k.prepare_worker(3, 2).unwrap();
        stale.finish(500, true);
        let (_, mut active) = k.prepare_worker(3, 2).unwrap();
        assert!(k.commit_worker(3, 2, 1, stale).is_none());
        assert!(k.commit_worker(3, 2, 1, active).is_none());
        active.finish(0, false);
        assert!(k.commit_worker(3, 1, 1, active).is_none());
        assert_eq!(k.commit_worker(3, 2, 4, active), Some((None, 0)));
        assert!(k.commit_worker(3, 2, 1, active).is_none());
        assert_eq!(k.tasks[2].thread_cpu_us, 0);
        assert_eq!(k.worker_mask(3), 1 << 4);
    }

    #[test]
    fn worker_history_belongs_to_one_pid_generation() {
        let mut k = Kernel::new();
        k.start(&[[0; 3]; 3], 0);
        k.record_worker(3, 31, 1);
        assert_eq!(k.worker_mask(3), 1 << 31);
        let next = 3 + dcpu32_os_abi::MAX_TASKS as u32;
        k.record_worker(next, 1, 50);
        k.record_worker(3, 32, 50);
        assert_eq!(k.tasks[2].thread_cpu_us, 1);
        assert_eq!(k.worker_mask(3), 1 << 31);
        assert_eq!(k.worker_mask(next), 0);
        k.tasks[2].release();
        k.tasks[2].pid = next;
        k.tasks[2].state = super::super::State::Ready;
        k.record_worker(3, 1, 50);
        assert_eq!(k.tasks[2].thread_cpu_us, 0);
        assert_eq!(k.tasks[2].demand.estimate(10_000), 10_000);
        assert_eq!(k.worker_mask(next), 0);
    }

    fn deny(_: u32, _: u32, _: &[u8]) -> Result<(), u32> { Err(14) }

    #[test]
    fn worker_job_ids_match_dispatch_and_never_skip_filters() {
        use dcpu32_os_abi::{GETPGID, GETSID, SETPGID};
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 3;
        k.process_call(SETPGID, 0, 0);
        let expected = [GETPGID, GETSID].map(|op| {
            k.process_call(op, 0, 0);
            k.tasks[3].frame.payload()[0]
        });
        assert_ne!(expected[0], expected[1]);
        k.current = 2;
        assert_eq!(k.worker_job_ids(4, 3), Some(expected));
        assert_eq!(k.worker_job_ids(4, 2), None);
        assert_eq!(k.worker_job_ids(2, 1), None); // POSIX service
        k.tasks[3].filter = Some(0);
        assert_eq!(k.worker_job_ids(4, 3), None);
    }

    #[test]
    fn worker_clock_follows_running_intervals_through_migration() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        k.charge_totals(3, false, u64::from(u32::MAX));
        k.tasks[3].thread_cpu_us = 10;
        let (timer, mut run) = k.prepare_worker(4, 3).unwrap();
        assert_eq!(run.self_clock(0, 5), Some([4, 1, 4, 0]));
        assert_eq!(run.self_clock(CPU_CLOCK_THREAD, 5), Some([15, 0, 4, 0]));
        assert_eq!(run.self_clock(u32::MAX, 5), None);
        run.finish(7, false);
        assert_eq!(run.self_clock(0, 1), None);
        run.resume(timer, 90_000).unwrap();
        let process = run.self_clock(0, 6);
        let thread = run.self_clock(CPU_CLOCK_THREAD, 6);
        assert_eq!(process, Some([12, 1, 4, 0]));
        assert_eq!(thread, Some([23, 0, 4, 0]));
        run.finish(6, true);
        k.commit_worker(4, 3, 1, run).unwrap();
        for (kind, expected) in [(0, process), (CPU_CLOCK_THREAD, thread)] {
            k.cpu_clock_reply(3, 0, kind);
            assert_eq!(Some(k.tasks[3].frame.payload()), expected);
        }
        k.tasks[3].filter = Some(0);
        let (_, filtered) = k.prepare_worker(4, 3).unwrap();
        assert_eq!(filtered.self_clock(0, 1), None);
        assert_eq!(filtered.self_clock(CPU_CLOCK_THREAD, 1), None);
    }

    #[test]
    fn worker_timer_tracks_the_task_across_migration_and_respects_wall_time() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        k.tasks[3].nice = -5;
        let (pid, ctx) = k.ordinary_peer().unwrap();
        k.record_worker(pid, 1, 8000);
        assert_eq!(k.worker_timer(pid, ctx.root).unwrap().expected_us(), 11_334);
        assert_eq!(k.worker_timer(pid, ctx.root).unwrap().deadline(50000), 54000);
        assert_eq!(k.timer_deadline(50000), 60000);
        k.record_worker(pid, 3, 1000);
        assert_eq!(k.worker_timer(pid, ctx.root).unwrap().deadline(70000), 73000);
        assert_eq!(k.selected_pid(), 3);
        assert!(k.worker_timer(pid, 2).is_none());
        assert!(k.worker_timer(pid + dcpu32_os_abi::MAX_TASKS as u32, ctx.root).is_none());
        k.alarming = 1 << 2;
        k.alarm_time[2] = 71000;
        let timer = k.worker_timer(pid, ctx.root).unwrap();
        assert_eq!(timer.deadline(70000), 71000);
        assert_eq!(timer.deadline(72000), 71000);
    }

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
    fn batch_preview_never_wraps_twice_or_skips_an_eligible_service() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0], [4,0,0]], 0);
        k.current = 3;
        assert_eq!(k.ordinary_batch::<3>().unwrap().map(|t| t.0), [4,5,1]);
        assert!(k.ordinary_batch::<4>().is_none());
        let mut batch = [(0, Context::EMPTY); 7];
        assert_eq!(k.ordinary_prefix(&mut batch, &[]), 3);
        assert_eq!(batch.map(|t| t.0), [4,5,1,0,0,0,0]);
        k.tasks[1].stopped = true;
        assert_eq!(k.ordinary_batch::<4>().unwrap().map(|t| t.0), [4,5,1,3]);
        assert!(k.ordinary_batch::<5>().is_none());
        k.tasks[2].frame.root = 4;
        assert!(k.ordinary_batch::<3>().is_none());
        assert_eq!(k.selected_pid(), 4);
    }

    #[test]
    fn preview_stops_at_the_first_undelivered_trap_in_scheduler_order() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0], [4,0,0]], 0);
        k.current = 3;
        let mut batch = [(0, Context::EMPTY); 5];
        assert_eq!(k.ordinary_prefix(&mut batch, &[(1, 0)]), 2);
        assert_eq!(batch.map(|t| t.0), [4,5,0,0,0]);
        assert_eq!(k.ordinary_prefix(&mut batch, &[(1, 0), (5, 4)]), 1);
        assert_eq!(k.ordinary_prefix(&mut batch, &[(4, 3)]), 0);
        assert_eq!(k.ordinary_prefix(&mut batch, &[(5, 3), (4, 4)]), 3);
        assert_eq!(k.selected_pid(), 4);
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
