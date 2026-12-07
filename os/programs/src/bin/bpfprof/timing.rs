//! Durations of completed guest syscall and scheduling intervals.
use alloc::{collections::BTreeMap, format, string::String, vec::Vec};
use core::cmp::Reverse;
use dcpu32_programs::io::write_all;
use dcpu32_user::{cpu_profile::{Sample, EVENT_IN_PROGRESS, EVENT_POSIX, EVENT_PREEMPT, PARTIAL}, request_name};

#[derive(Default)]
struct Durations {
    count: u64,
    system: u64,
    ipc: u64,
    ready: u64,
    blocked: u64,
}

impl Durations {
    fn record(&mut self, sample: &Sample) {
        let micros = |[lo, hi]: [u32; 2]| u64::from(lo) | (u64::from(hi) << 32);
        self.count += 1;
        self.system = self.system.saturating_add(micros(sample.system_us));
        self.ipc = self.ipc.saturating_add(micros(sample.ipc_us));
        self.ready = self.ready.saturating_add(micros(sample.ready_us));
        self.blocked = self.blocked.saturating_add(micros(sample.blocked_us));
    }

    fn elapsed(&self) -> u64 {
        self.system.saturating_add(self.ipc).saturating_add(self.ready).saturating_add(self.blocked)
    }

    fn row(&self, label: &str) -> Result<(), u32> {
        write_all(2, format!("{} {} {} {} {} {} {label}\n", self.count, self.elapsed(),
                            self.system, self.ipc, self.ready, self.blocked).as_bytes())
    }
}

fn operation(event: u32, op: u32) -> String {
    let label = match event & !PARTIAL {
        EVENT_POSIX => format!("{}({op})", request_name(op).unwrap_or("POSIX")),
        EVENT_PREEMPT => String::from("PREEMPT"),
        EVENT_IN_PROGRESS => String::from("IN_PROGRESS"),
        _ => format!("{}({op})", dcpu32_user::cpu_profile::trap_name(op).unwrap_or("TRAP")),
    };
    if event & PARTIAL != 0 { format!("{label}[partial]") } else { label }
}

#[derive(Default)]
pub(super) struct TimingReport {
    operations: BTreeMap<(u32, u32), Durations>,
    stacks: BTreeMap<(u32, u32, u32, String), Durations>,
}
impl TimingReport {
    pub(super) fn record(&mut self, sample: &Sample, stack: &str) {
        let op = dcpu32_user::cpu_profile::profile_operation(sample);
        self.operations.entry((sample.event, op)).or_default().record(sample);
        self.stacks.entry((sample.tid, sample.event, op, String::from(stack)))
            .or_default().record(sample);
    }

    pub(super) fn keys(&self) -> usize { self.operations.len() }

    pub(super) fn matches(&self, event: u32, op: u32, values: [u64; 5]) -> bool {
        self.operations.get(&(event, op)).is_some_and(|d|
            values == [d.count, d.system, d.ipc, d.ready, d.blocked])
    }

    pub(super) fn write(&self) -> Result<(), u32> {
        if self.operations.is_empty() { return Ok(()); }
        write_all(2, b"COUNT ELAPSED_US SYSTEM_US IPC_WAIT_US READY_US BLOCKED_US OPERATION\n")?;
        let mut operations: Vec<_> = self.operations.iter().collect();
        operations.sort_by_key(|(key, totals)| (Reverse(totals.elapsed()), **key));
        for (&(event, op), totals) in operations { totals.row(&operation(event, op))?; }
        write_all(2, b"COUNT ELAPSED_US SYSTEM_US IPC_WAIT_US READY_US BLOCKED_US TID OPERATION ROOT;...;LEAF\n")?;
        for ((tid, event, op, stack), totals) in &self.stacks {
            totals.row(&format!("{tid} {} {stack}", operation(*event, *op)))?;
        }
        Ok(())
    }
}
