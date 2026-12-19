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
