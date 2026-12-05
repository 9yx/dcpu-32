//! Hierarchical CPU bandwidth. Task membership uses compact slots, external
//! IDs include a generation so stale 9P fids cannot select a new group.
use super::{BufferOperation, Kernel};
use dcpu32_os_abi::cgroup::*;
const EINVAL: u32 = 22;
#[derive(Clone, Copy)]
struct Group {
    id: u32,
    parent: u8,
    quota: u32,
    period: u32,
    left: u32,
    end: u64,
    throttles: u32,
    used: u64,
}
impl Group {
    const EMPTY: Self = Self {
        id: 0,
        parent: 0,
        quota: MAX,
        period: 100_000,
        left: MAX,
        end: 0,
        throttles: 0,
        used: 0,
    };
}
pub(super) struct Groups {
    groups: [Group; GROUPS],
    live: u32,
    limited: u32,
    next: u32,
}
impl Groups {
    pub(super) const fn new() -> Self {
        Self {
            groups: [Group::EMPTY; GROUPS],
            live: 1,
            limited: 0,
            next: 0,
        }
    }
    fn resolve(&self, id: u32) -> Result<usize, u32> {
        let i = id as usize % GROUPS;
        if self.live & (1 << i) != 0 && self.groups[i].id == id {
            Ok(i)
        } else {
            Err(2)
        }
    }
    fn join(&mut self, parent: usize) -> Result<(usize, u32), u32> {
        let i = (!self.live).trailing_zeros() as usize;
        if i >= GROUPS {
            return Err(28);
        }
        self.next = self.next.checked_add(GROUPS as u32).ok_or(75u32)?;
        let id = self.next + i as u32;
        self.groups[i] = Group {
            id,
            parent: parent as u8,
            ..Group::EMPTY
        };
        self.live |= 1 << i;
        Ok((i, id))
    }
    pub(super) fn timed(&self) -> bool {
        self.limited != 0
    }
    fn ancestors(&self, mut i: usize, mut f: impl FnMut(&Group)) {
        while i != 0 {
            let g = &self.groups[i];
            f(g);
            i = g.parent as usize;
        }
    }
    pub(super) fn left(&self, i: u8) -> u32 {
        if i == 0 || self.limited == 0 {
            return MAX;
        }
        let mut n = MAX;
        self.ancestors(i as usize, |g| n = n.min(g.left));
        n
    }
    pub(super) fn refresh(&mut self, now: u64) {
        let mut bits = self.limited;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let g = &mut self.groups[i];
            if now >= g.end {
                let p = u64::from(g.period);
                g.end = now.saturating_add(p - (now - g.end) % p);
                g.left = g.quota;
            }
        }
    }
    pub(super) fn charge(&mut self, mut i: u8, elapsed: u64) {
        self.groups[0].used = self.groups[0].used.saturating_add(elapsed);
        while i != 0 {
            let g = &mut self.groups[i as usize];
            g.used = g.used.saturating_add(elapsed);
            if g.quota != MAX {
                let before = g.left;
                g.left = g.left.saturating_sub(elapsed.min(u32::MAX as u64) as u32);
                if before != 0 && g.left == 0 {
                    g.throttles = g.throttles.saturating_add(1);
                }
            }
            i = g.parent;
        }
    }
    pub(super) fn deadline(&self, now: u64) -> Option<u64> {
        let mut bits = self.limited;
        let mut earliest = None;
        while bits != 0 {
            let i = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            let g = self.groups[i];
            if g.left == 0 {
                let d = g.end.saturating_sub(now).max(1);
                earliest = Some(earliest.map_or(d, |v: u64| v.min(d)));
            }
        }
        earliest
    }
}
impl Kernel {
    pub(super) fn cgroup_slot(&self, slot: usize) -> u8 {
        dcpu32_os_abi::task_slot(self.tasks[slot].process_id).map_or(0, |s| self.tasks[s].cgroup)
    }
    pub fn sample_group_clock(&self) -> bool {self.groups.timed() && self.billing_group()!=0}
    pub fn billing_group(&self) -> u8 {
        let mut slot = self.current;
        for _ in 0..2 {
            let Some(owner) = self.reply_owner[slot] else {
                break;
            };
            slot = owner
        }
        self.cgroup_slot(slot)
    }
    pub(super) fn eligible(&self, slot: usize) -> bool {
        self.tasks[slot].runnable()
            && (!self.groups.timed() || self.groups.left(self.cgroup_slot(slot)) != 0)
    }
    pub(super) fn group_quantum(&self, quantum: u32) -> u32 {
        if !self.groups.timed() {
            return quantum;
        }
        let left = self.groups.left(self.cgroup_slot(self.current));
        if left == 0 {
            quantum
        } else {
            quantum.min(left)
        }
    }
    pub(super) fn cgroup_call(
        &mut self,
        caller: usize,
        op: u32,
        req: [u32; 4],
        mut transfer: impl FnMut(BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let result = (|| {
            let [group, a, b, _] = req;
            let i = self.groups.resolve(group)?;
            let viewer = self.proc_viewer(caller)?;
            if matches!(op, CREATE | REMOVE | MOVE | CPU_SET | MEMORY_SET)
                && self.tasks[viewer].user_ids.effective != 0
            {
                return Err(1);
            }
            let mut out = [0; 4];
            match op {
                CREATE => {
                    let (slot, id) = self.groups.join(i)?;
                    if let Err(e) = transfer(BufferOperation::CgroupMemory {
                        op,
                        slot,
                        parent: i,
                        arg: 0,
                        output: &mut out,
                    }) {
                        self.groups.live &= !(1 << slot);
                        return Err(e);
                    }
                    out[0] = id;
                }
                REMOVE => {
                    if i == 0 {
                        return Err(16);
                    }
                    if (1..GROUPS).any(|s| {
                        self.groups.live & (1 << s) != 0
                            && self.groups.groups[s].parent as usize == i
                    }) || self
                        .tasks
                        .iter()
                        .any(|t| t.alive() && t.pid == t.process_id && t.cgroup as usize == i)
                    {
                        return Err(16);
                    }
                    transfer(BufferOperation::CgroupMemory {
                        op,
                        slot: i,
                        parent: self.groups.groups[i].parent as usize,
                        arg: 0,
                        output: &mut out,
                    })?;
                    self.groups.live &= !(1 << i);
                    self.groups.limited &= !(1 << i);
                }
                MOVE => {
                    let slot = if a == 0 {
                        self.tasks[viewer].leader_slot()
                    } else {
                        self.visible_process_slot(viewer, a).ok_or(super::ESRCH)?
                    };
                    if self.is_service(slot) {
                        return Err(1);
                    }
                    self.tasks[slot].cgroup = i as u8;
                }
                MEMBER => {
                    for (j, pid) in out.iter_mut().enumerate() {
                        if let Some(slot) = (a as usize).checked_add(j) {
                            if let Some(t) = self.tasks.get(slot).filter(|t| {
                                t.alive()
                                    && t.pid == t.process_id
                                    && t.cgroup as usize == i
                                    && !self.is_service(slot)
                            }) {
                                *pid = self.visible_process_id(viewer, t.pid);
                            }
                        }
                    }
                }
                CPU_STAT => {
                    let g = self.groups.groups[i];
                    out = [g.used as u32, (g.used >> 32) as u32, g.throttles, 0];
                }
                CPU_SET => {
                    if i == 0 || !(1_000..=1_000_000).contains(&b) || a < 1_000 {
                        return Err(EINVAL);
                    }
                    let g = &mut self.groups.groups[i];
                    g.quota = a;
                    g.period = b;
                    g.left = a;
                    g.end = self.clock_elapsed.saturating_add(b as u64);
                    if a == MAX {
                        self.groups.limited &= !(1 << i)
                    } else {
                        self.groups.limited |= 1 << i
                    }
                }
                CPU_GET => {
                    let g = self.groups.groups[i];
                    out = [g.quota, g.period, g.throttles, 0];
                }
                MEMORY_SET | MEMORY_GET => {
                    if i == 0 && op == MEMORY_SET {
                        return Err(EINVAL);
                    }
                    transfer(BufferOperation::CgroupMemory {
                        op,
                        slot: i,
                        parent: 0,
                        arg: a,
                        output: &mut out,
                    })?;
                }
                _ => return Err(EINVAL),
            }
            Ok(out)
        })();
        match result {
            Ok(out) => self.tasks[caller].frame.complete(0, 0, out),
            Err(e) => self.tasks[caller].error(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_siblings_share_one_budget_and_expiry_reopens_period() {
        let mut groups = Groups::new();
        let (parent, _) = groups.join(0).unwrap();
        let (a, _) = groups.join(parent).unwrap();
        let (b, _) = groups.join(parent).unwrap();
        groups.limited = 1 << parent;
        let g = &mut groups.groups[parent];
        g.quota = 1100;
        g.left = 1100;
        g.period = 5000;
        g.end = 5000;
        groups.charge(a as u8, 700);
        assert_eq!(groups.left(b as u8), 400);
        groups.charge(b as u8, 400);
        assert_eq!(groups.left(a as u8), 0);
        assert_eq!(groups.groups[parent].throttles, 1);
        assert_eq!(groups.left(0), MAX);
        groups.refresh(4999);
        assert_eq!(groups.deadline(4999), Some(1));
        groups.refresh(5000);
        assert_eq!(groups.left(a as u8), 1100);
        assert_eq!(groups.left(b as u8), 1100);
        assert_eq!(groups.groups[parent].used, 1100);
    }
}
