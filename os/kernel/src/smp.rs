//! CPU placement policy independent of task tables and platform topology.
/// CPU sets supplied by the dispatcher. Only the hard set is mandatory.
#[derive(Clone, Copy)]
pub struct CpuAffinity {
    pub hard: u32,
    pub preferred: u32,
}

impl CpuAffinity {
    fn effective(self, available: u32) -> u32 {
        let allowed = available & self.hard;
        let preferred = allowed & self.preferred;
        if preferred != 0 { preferred } else { allowed }
    }

    pub fn target(self, available: u32) -> Option<usize> {
        let mask = self.effective(available);
        (mask != 0).then(|| mask.trailing_zeros() as usize)
    }

    pub fn pair(available: u32, tasks: [Self; 2]) -> Option<[usize; 2]> {
        Self::place(available, &tasks)
    }

    /// One CPU per task in queue order. N is the caller's lane capacity.
    /// Only the first tasks.len() lanes are occupied. Never drop a task to
    /// honor a preference, even if a chain of migrations is required.
    pub fn place<const N: usize>(available: u32, tasks: &[Self]) -> Option<[usize; N]> {
        if tasks.len() > N || tasks.len() > available.count_ones() as usize { return None; }
        let mut allowed = [0; N];
        let mut assigned = [0; N];
        for (i, task) in tasks.iter().enumerate() {
            allowed[i] = available & task.hard;
            if !relocate(i, &allowed, &mut assigned) { return None; }
        }
        // Tighten masks in queue order. Earlier preferences remain fixed
        // as sets, so later tasks can still move a peer within its set.
        for (i, task) in tasks.iter().enumerate() {
            let hard = allowed[i];
            allowed[i] = task.effective(available);
            if allowed[i] & assigned[i] == 0 && !relocate(i, &allowed, &mut assigned) {
                allowed[i] = hard;
            }
        }
        Some(assigned.map(|bit| bit.trailing_zeros() as usize))
    }
}

/// Grow the set of reachable CPUs backwards from free CPUs. Every recorded
/// move leads to an earlier layer, so a failed search changes no assignments
/// and a successful path needs neither recursion nor a heap.
fn relocate<const N: usize>(task: usize, allowed: &[u32; N], assigned: &mut [u32; N]) -> bool {
    let mut reachable = !assigned.iter().fold(0, |mask, cpu| mask | cpu) | assigned[task];
    let mut via = [0; N];
    while allowed[task] & reachable == 0 {
        let mut more = 0;
        for (i, &cpu) in assigned.iter().enumerate() {
            if cpu != 0 && cpu & reachable == 0 && allowed[i] & reachable != 0 {
                via[i] = 1 << (allowed[i] & reachable).trailing_zeros();
                more |= cpu;
            }
        }
        if more == 0 { return false; }
        reachable |= more;
    }
    let mut next = task;
    let mut target = 1 << (allowed[task] & reachable).trailing_zeros();
    loop {
        let displaced = assigned.iter().position(|&bit| bit == target);
        assigned[next] = target;
        let Some(i) = displaced else { return true; };
        next = i;
        target = via[i];
    }
}

use core::sync::atomic::{AtomicU32, Ordering};

/// CPU demand follows a thread across migrations. A timer may have cut
/// a burst short for an alarm or a shared grant, so bank it until a trap
/// closes the burst or a full nominal quantum has been observed.
#[derive(Clone, Copy)]
pub(crate) struct Demand {
    peak: u32,
    bank: u32,
}

impl Demand {
    pub const EMPTY: Self = Self { peak: 0, bank: 0 };

    pub fn estimate(self, period: u32) -> u32 {
        if self.peak == 0 { period } else { self.peak.max(self.bank).min(period) }
    }

    pub fn observe(&mut self, elapsed: u32, interrupted: bool, period: u32) {
        self.bank = self.bank.saturating_add(elapsed).min(period);
        if interrupted && self.bank < period { return; }
        let sample = core::mem::take(&mut self.bank).max(1);
        let old = self.estimate(period);
        // Follow peaks immediately. Decay by 1/4 of the gap, scaled
        // by the fraction of a period observed (at least 1/16).
        self.peak = if sample >= old { sample } else {
            let span = sample.max(period / 16);
            let drop = u64::from(old - sample) * u64::from(span) / (4 * u64::from(period));
            old - (drop as u32).max(1)
        };
    }
}

/// Placement and CPU-time grants for ordinary jobs beyond the first wave.
/// The dispatcher supplies one timer per job, first the running lanes in
/// CPU assignment order and then the pending jobs in FIFO order.
pub struct QueuePlan {
    masks: [u32; 8],
    pub limited: u32,
    pub redirected: u32,
}

impl QueuePlan {
    pub fn balance(cpus: &[usize], preferences: &[u32], timers: &mut [crate::time::DispatchTimer]) -> Self {
        assert_eq!(timers.len(), cpus.len() + preferences.len());
        assert!(preferences.len() <= 32);
        let mut masks = [0u32; 8];
        let mut total = [0u64; 8];
        let mut demand = [0u64; 8];
        let mut period = [0u32; 8];
        for (&cpu, timer) in cpus.iter().zip(timers.iter()) {
            assert!(cpu < 8 && total[cpu] == 0 && timer.weight() != 0);
            total[cpu] = u64::from(timer.weight());
            demand[cpu] = u64::from(timer.expected_us());
            period[cpu] = timer.weight();
        }
        // All participating lanes can drain work before joining.
        // Prefer locality only among equally loaded lanes.
        let mut redirected = 0;
        for (job, &preferred) in preferences.iter().enumerate() {
            let cpu = cpus.iter().copied()
                .min_by_key(|&cpu| (demand[cpu], preferred & (1 << cpu) == 0)).unwrap();
            if preferred & (1 << cpu) == 0 && cpus.iter().any(|&p| preferred & (1 << p) != 0) {
                redirected += 1;
            }
            let timer = timers[cpus.len() + job];
            let weight = timer.weight();
            assert!(weight != 0);
            masks[cpu] |= 1 << job;
            total[cpu] += u64::from(weight);
            demand[cpu] += u64::from(timer.expected_us());
            period[cpu] = period[cpu].max(weight);
        }
        // One normal period per CPU, split by runnable weight. A task
        // stolen after publication keeps its grant and original deadline.
        let mut limited = 0;
        for (lane, &cpu) in cpus.iter().enumerate() {
            if masks[cpu] == 0 { continue; }
            let jobs = (0..preferences.len()).filter(|&i| masks[cpu] & (1 << i) != 0)
                .map(|i| cpus.len() + i);
            for index in core::iter::once(lane).chain(jobs) {
                let timer = &mut timers[index];
                let share = u64::from(period[cpu]) * u64::from(timer.weight()) / total[cpu];
                limited += u32::from(timer.limit(share.max(1) as u32));
            }
        }
        Self { masks, limited, redirected }
    }
}

/// One byte each for detached offers, irrevocable claims and final returns.
/// All three grow monotonically until every participant has joined.
pub struct YieldQueue(AtomicU32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum YieldSource {
    Peer(usize),
    Job(usize),
}

impl YieldQueue {
    pub const EMPTY: Self = Self(AtomicU32::new(0));

    pub fn offer(&self, index: usize) {
        assert!(index < 8);
        self.0.fetch_or(1 << index, Ordering::Release);
    }

    pub fn steal(&self, cpu: usize) -> Option<usize> {
        assert!(cpu < 8);
        self.steal_except(1 << cpu)
    }

    /// Reserve a detached peer for a sleeping worker in the current group.
    /// A finished worker might have rejected entry or still have a private
    /// frame. Require a published return before reusing its execution slot.
    pub fn redispatch(&self, idle: u8, first: u32, jobs: &Self,
                      owner: impl Fn(usize) -> usize) -> Option<(usize, YieldSource)> {
        let eligible = idle & self.ready_returns() & !1;
        if eligible == 0 { return None; }
        let first = first & 7;
        let next = |mask: u8| ((mask.rotate_right(first).trailing_zeros() + first) & 7) as usize;
        // Read job ownership only after acquiring its offer. A competing
        // worker may win the claim but cannot change the original owner.
        let mut pending = Self::available(jobs.0.load(Ordering::Acquire));
        while pending != 0 {
            let job = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let targets = eligible & !(1 << owner(job));
            if targets != 0 && jobs.steal_except(!(1 << job)).is_some() {
                return Some((next(targets), YieldSource::Job(job)));
            }
        }
        let target = next(eligible);
        self.steal_except(1 | (1 << target)).map(|source| (target, YieldSource::Peer(source)))
    }

    fn available(state: u32) -> u8 { (state & !(state >> 8) & !(state >> 16)) as u8 }

    /// Only the final owner may publish, after its last frame access.
    /// A claim whose grant expired returns the unchanged yield trap.
    pub fn publish_return(&self, index: usize) {
        assert!(index < 8);
        let bit = 1 << index;
        let prev = self.0.fetch_or(bit << 16, Ordering::Release);
        debug_assert_eq!(prev & (bit << 16), 0);
        debug_assert!(prev & bit == 0 || prev & (bit << 8) != 0);
    }

    /// Only a release from the final owner makes a frame readable before
    /// join. A CPU can still be running other tasks at that point.
    pub fn ready_returns(&self) -> u8 {
        (self.0.load(Ordering::Acquire) >> 16) as u8
    }

    /// Backlog indices name jobs, not CPUs. A lane can have executed
    /// several of them and must not reclaim any of its own yields.
    pub fn steal_except(&self, executed: u8) -> Option<usize> {
        let mut state = self.0.load(Ordering::Acquire);
        loop {
            let ready = Self::available(state) & !executed;
            if ready == 0 { return None; }
            let source = ready.trailing_zeros();
            let claim = 1 << (source + 8);
            state = self.0.fetch_or(claim, Ordering::AcqRel);
            if state & claim == 0 { return Some(source as usize); }
        }
    }

    /// Consume one of at most eight offers per round. Publish even an
    /// expired claim before the caller can poll for more work.
    pub fn run_one_except(&self, executed: u8, run: impl FnOnce(usize)) -> bool {
        let Some(index) = self.steal_except(executed) else { return false; };
        run(index);
        self.publish_return(index);
        true
    }

    /// Only between dispatches, after acquiring every completion.
    pub fn clear(&self) { self.0.store(0, Ordering::Release); }
}

#[test]
fn redispatch_requires_retirement_and_competes_with_live_workers() {
    let queue = YieldQueue::EMPTY;
    let jobs = YieldQueue::EMPTY;
    let dispatch = |idle| queue.redispatch(idle, 0, &jobs, |_| unreachable!());
    queue.offer(3);
    assert_eq!(dispatch(0xfe), None);
    queue.publish_return(2);
    assert_eq!(dispatch(0xfa), None);
    assert_eq!(dispatch(0x04), Some((2, YieldSource::Peer(3))));
    assert_eq!(queue.steal(1), None);
    assert_eq!(queue.ready_returns(), 4);
    queue.publish_return(3);
    for _ in 0..64 {
        queue.clear();
        queue.publish_return(2);
        queue.offer(7);
        std::thread::scope(|s| {
            let worker = s.spawn(|| queue.steal(1));
            let assigned = dispatch(4);
            assert!(matches!((assigned, worker.join().unwrap()),
                (Some((2, YieldSource::Peer(7))), None) | (None, Some(7))));
        });
        queue.publish_return(7);
        assert_eq!(queue.ready_returns(), 0x84);
    }
}

#[test]
fn rotate_over_every_idle_subset_excluding_original_job_cpu() {
    let peers = YieldQueue::EMPTY;
    for cpu in 1..8 { peers.publish_return(cpu); }
    let jobs = YieldQueue::EMPTY;
    for idle in 0..=u8::MAX {
        for owner in 0..8 {
            let allowed = idle & !1 & !(1 << owner);
            let mut used = 0u8;
            let mut first = 0;
            for _ in 0..allowed.count_ones().max(1) {
                jobs.clear();
                jobs.offer(0);
                let result = peers.redispatch(idle, first, &jobs, |_| owner);
                if allowed == 0 {
                    assert_eq!(result, None);
                    assert_eq!(jobs.steal_except(0), Some(0));
                } else {
                    let (cpu, source) = result.unwrap();
                    assert_eq!(source, YieldSource::Job(0));
                    assert_eq!(jobs.steal_except(0), None);
                    used |= 1 << cpu;
                    first = cpu as u32 + 1;
                }
                jobs.publish_return(0);
            }
            assert_eq!(used, allowed);
        }
    }
}

#[test]
fn draining_releases_each_claim_before_taking_the_next() {
    let queue = YieldQueue::EMPTY;
    for i in [0, 1, 3, 5, 7] { queue.offer(i); }
    let mut done = 0u8;
    while queue.run_one_except(0x09, |i| {
        assert_eq!(queue.ready_returns(), done);
        assert_eq!(done & (1 << i), 0);
        done |= 1 << i;
        if i == 1 { queue.offer(6); }
    }) {}
    assert_eq!(done, 0xe2);
    assert_eq!(queue.ready_returns(), done);
    while queue.run_one_except(0, |i| assert!(i == 0 || i == 3)) {}
    assert_eq!(queue.ready_returns(), 0xeb);
}

#[test]
fn direct_and_migrated_returns_require_separate_releases() {
    let queue = YieldQueue::EMPTY;
    queue.offer(3);
    queue.offer(7);
    assert_eq!(queue.ready_returns(), 0);
    queue.publish_return(1);
    assert_eq!(queue.ready_returns(), 0x02);
    assert_eq!(queue.steal(1), Some(3));
    queue.publish_return(2);
    assert_eq!(queue.ready_returns(), 0x06);
    assert_eq!(queue.steal(2), Some(7));
    assert_eq!(queue.ready_returns(), 0x06);
    queue.publish_return(7);
    assert_eq!(queue.ready_returns(), 0x86);
    queue.publish_return(3);
    assert_eq!(queue.ready_returns(), 0x8e);
    assert_eq!(queue.steal(1), None);
    queue.clear();
    assert_eq!(queue.ready_returns(), 0);
}

#[test]
fn returned_frame_is_visible_while_its_source_is_still_busy() {
    let queue = YieldQueue::EMPTY;
    let data = AtomicU32::new(0);
    let start = std::time::Instant::now();
    let wait = || {
        assert!(start.elapsed().as_secs() < 5, "handoff timed out");
        std::thread::yield_now();
    };
    std::thread::scope(|s| {
        let owner = s.spawn(|| {
            data.store(41, Ordering::Relaxed);
            queue.offer(3);
        while queue.ready_returns() == 0 { wait(); }
            assert_eq!(data.load(Ordering::Relaxed), 42);
        });
        while queue.steal(1).is_none() { wait(); }
        assert_eq!(data.load(Ordering::Relaxed), 41);
        assert_eq!(queue.ready_returns(), 0);
        data.store(42, Ordering::Relaxed);
        queue.publish_return(3);
        owner.join().unwrap();
    });
}

#[test]
fn backlog_claim_excludes_every_job_run_by_the_thief() {
    let queue = YieldQueue::EMPTY;
    for i in [0, 3, 7] { queue.offer(i); }
    assert_eq!(queue.steal_except(0b00001001), Some(7));
    assert_eq!(queue.steal_except(0b00001001), None);
    assert_eq!(queue.steal_except(0b10000000), Some(0));
    assert_eq!(queue.steal_except(0), Some(3));
    assert_eq!(queue.steal_except(0), None);
}

#[test]
fn yield_offers_are_single_use_and_never_return_to_the_source() {
    let queue = YieldQueue::EMPTY;
    queue.offer(3);
    assert_eq!(queue.steal(3), None);
    assert_eq!(queue.steal(1), Some(3));
    queue.offer(3);
    assert_eq!(queue.steal(2), None);
    queue.offer(7);
    queue.clear();
    assert_eq!(queue.steal(1), None);
    queue.offer(3);
    assert_eq!(queue.steal(2), Some(3));
}

#[test]
fn concurrent_yield_handoff_publishes_frames_to_one_thief_each() {
    let queue = YieldQueue::EMPTY;
    let frames = [const { AtomicU32::new(0) }; 8];
    for generation in 1..=32 {
        let mut claimed = Vec::new();
        std::thread::scope(|scope| {
            let workers: Vec<_> = (1..8).map(|cpu| scope.spawn({
                let (queue, frames) = (&queue, &frames);
                move || {
                    frames[cpu].store(generation, Ordering::Relaxed);
                    queue.offer(cpu);
                    let source = queue.steal(cpu)?;
                    assert_ne!(source, cpu);
                    assert_eq!(frames[source].load(Ordering::Relaxed), generation);
                    Some(source)
                }
            })).collect();
            for worker in workers { claimed.extend(worker.join().unwrap()); }
        });
        claimed.extend(std::iter::from_fn(|| queue.steal(0)));
        claimed.sort_unstable();
        assert_eq!(claimed, (1..8).collect::<Vec<_>>());
        queue.clear();
    }
}

/// Initial ready set for one dispatch, separate from yielded frames.
/// Each bit names a disjoint job, never a reusable PID or a task pointer.
pub struct RunQueues {
    queues: [AtomicU32; 8],
}

impl RunQueues {
    pub const EMPTY: Self = Self { queues: [const { AtomicU32::new(0) }; 8] };

    pub fn publish(&self, plan: &QueuePlan) {
        for (queue, mask) in self.queues.iter().zip(plan.masks) {
            queue.store(mask, Ordering::Release);
        }
    }

    pub fn clear(&self) {
        for queue in &self.queues { queue.store(0, Ordering::Release); }
    }

    /// Take the oldest local job, then steal from the tail of a peer.
    /// No bits are added during consumption, so fetch_and cannot suffer ABA.
    pub fn take(&self, cpu: usize) -> Option<usize> {
        for offset in 0..8 {
            let queue = &self.queues[(cpu + offset) % 8];
            let mut mask = queue.load(Ordering::Acquire);
            while mask != 0 {
                let job = if offset == 0 { mask.trailing_zeros() } else { 31 - mask.leading_zeros() };
                let bit = 1 << job;
                mask = queue.fetch_and(!bit, Ordering::AcqRel);
                if mask & bit != 0 { return Some(job as usize); }
            }
        }
        None
    }
}

#[test]
fn interrupted_bursts_accumulate_and_short_calls_decay_slowly() {
    let mut demand = Demand::EMPTY;
    demand.observe(1, false, 10_000);
    assert_eq!(demand.estimate(10_000), 9844);
    demand.observe(5000, true, 10_000);
    assert_eq!(demand.estimate(10_000), 9844);
    demand.observe(5000, true, 10_000);
    assert_eq!(demand.estimate(10_000), 10_000);
    demand.observe(5000, false, 10_000);
    assert_eq!(demand.estimate(10_000), 9375);
    demand.observe(9900, false, 10_000);
    assert_eq!(demand.estimate(10_000), 9900);
    assert_eq!(demand.estimate(4000), 4000);
}

#[test]
fn measured_load_overrides_affinity_without_changing_nice_shares() {
    use crate::time::DispatchTimer;
    let mut timers = [DispatchTimer::new(0, u32::MAX, 10_000); 4];
    timers[1] = timers[1].with_demand(2000);
    let plan = QueuePlan::balance(&[0,1], &[1,2], &mut timers);
    assert_eq!(plan.masks[..2], [2,1]);
    assert_eq!(plan.redirected, 2);
    assert_eq!(timers.map(|t| t.deadline(0)), [5000; 4]);
}

#[test]
fn local_fifo_and_remote_tail_respect_the_dispatch_boundary() {
    let ready = RunQueues::EMPTY;
    ready.publish(&QueuePlan { masks: [0, 7, 8, 0, 0, 0, 0, 0], limited: 0, redirected: 0 });
    assert_eq!(ready.take(1), Some(0));
    assert_eq!(ready.take(2), Some(3));
    assert_eq!(ready.take(2), Some(2));
    assert_eq!(ready.take(1), Some(1));
    assert_eq!(ready.take(2), None);
    ready.publish(&QueuePlan { masks: [0, 0, 1, 0, 0, 0, 0, 0], limited: 0, redirected: 0 });
    ready.clear();
    assert_eq!(ready.take(1), None);
}

#[test]
fn concurrent_steals_assign_each_job_once() {
    let ready = RunQueues::EMPTY;
    let start = std::sync::Barrier::new(8);
    for _ in 0..32 {
        ready.publish(&QueuePlan { masks: [0, u32::MAX, 0, 0, 0, 0, 0, 0], limited: 0, redirected: 0 });
        let mut jobs = Vec::new();
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..8).map(|cpu| scope.spawn({
                let (ready, start) = (&ready, &start);
                move || {
                    start.wait();
                    std::iter::from_fn(|| ready.take(cpu)).collect::<Vec<_>>()
                }
            })).collect();
            for worker in workers { jobs.extend(worker.join().unwrap()); }
        });
        jobs.sort_unstable();
        assert_eq!(jobs, (0..32).collect::<Vec<_>>());
    }
}

#[test]
fn boot_lane_shares_its_budget_and_can_steal_after_its_own_queue() {
    use crate::time::DispatchTimer;
    let mut timers = [DispatchTimer::new(0, u32::MAX, 10_000); 5];
    let plan = QueuePlan::balance(&[0,1,2], &[1,4], &mut timers);
    assert_eq!(timers.map(|t| t.deadline(0)), [5000,10000,5000,5000,5000]);
    let ready = RunQueues::EMPTY;
    ready.publish(&plan);
    assert_eq!(ready.take(0), Some(0));
    assert_eq!(ready.take(0), Some(1));
    assert_eq!(ready.take(2), None);
}

#[test]
fn busy_lanes_share_time_and_idle_lanes_keep_their_grant() {
    use crate::time::DispatchTimer;
    let mut timers = [DispatchTimer::new(0, u32::MAX, 10_000); 9];
    let plan = QueuePlan::balance(&[0,1,2,3,4,5,6,7], &[4], &mut timers);
    assert_eq!(plan.masks[2], 1);
    assert_eq!(plan.limited, 2);
    assert_eq!(timers.map(|t| t.deadline(0)), [10000,10000,5000,10000,10000,10000,10000,10000,5000]);
}

#[test]
fn weights_ignore_early_cpu_and_wall_alarms_and_respect_both_caps() {
    use crate::time::DispatchTimer;
    let mut timers = [
        DispatchTimer::new(0, u32::MAX, 1_000).weighted(12_000),
        DispatchTimer::new(0, u32::MAX, 8_000),
        DispatchTimer::new(0, 200, 8_000),
    ];
    let plan = QueuePlan::balance(&[1], &[0,0], &mut timers);
    assert_eq!(plan.limited, 2);
    assert_eq!(timers.map(|t| t.deadline(100)), [1100, 3528, 200]);
}

#[test]
fn contested_preference_cannot_pile_work_onto_one_cpu() {
    use crate::time::DispatchTimer;
    let mut timers = [DispatchTimer::new(0, u32::MAX, 10_000); 9];
    let plan = QueuePlan::balance(&[1,2,3], &[2; 6], &mut timers);
    assert_eq!(plan.masks.map(u32::count_ones), [0,2,2,2,0,0,0,0]);
    assert_eq!(timers.map(|t| t.deadline(0)), [3333; 9]);
}
