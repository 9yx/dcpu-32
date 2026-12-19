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

/// Finite ready set for one dispatch. The coordinator publishes all jobs
/// before releasing workers and refills only after every worker has joined.
/// Each bit names a disjoint job, never a reusable PID or a task pointer.
pub struct RunQueues {
    queues: [AtomicU32; 8],
}

impl RunQueues {
    pub const EMPTY: Self = Self { queues: [const { AtomicU32::new(0) }; 8] };

    /// All jobs have the same hard mask. Keep the last CPU when possible,
    /// balancing new jobs across the shortest queues.
    pub fn publish(&self, active: u8, preferences: &[u32]) {
        assert!(preferences.len() <= 32 && (active != 0 || preferences.is_empty()));
        let mut masks = [0u32; 8];
        for (job, &preferred) in preferences.iter().enumerate() {
            let local = preferred & u32::from(active);
            let allowed = if local != 0 { local } else { u32::from(active) };
            let cpu = (0..8).filter(|i| allowed & (1 << i) != 0)
                .min_by_key(|&i| masks[i].count_ones()).unwrap();
            masks[cpu] |= 1 << job;
        }
        for (queue, mask) in self.queues.iter().zip(masks) {
            queue.store(mask, Ordering::Release);
        }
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
fn local_fifo_and_remote_tail_respect_the_dispatch_boundary() {
    let ready = RunQueues::EMPTY;
    ready.publish(6, &[2, 2, 2, 8]);
    assert_eq!(ready.take(1), Some(0));
    assert_eq!(ready.take(2), Some(3));
    assert_eq!(ready.take(2), Some(2));
    assert_eq!(ready.take(1), Some(1));
    assert_eq!(ready.take(2), None);
    ready.publish(6, &[4]);
    ready.publish(0, &[]);
    assert_eq!(ready.take(1), None);
}

#[test]
fn concurrent_steals_assign_each_job_once() {
    let ready = RunQueues::EMPTY;
    let start = std::sync::Barrier::new(7);
    for _ in 0..32 {
        ready.publish(0xfe, &[2; 32]);
        let mut jobs = Vec::new();
        std::thread::scope(|scope| {
            let workers: Vec<_> = (1..8).map(|cpu| scope.spawn({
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
