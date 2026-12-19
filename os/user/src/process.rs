//! Process scheduling and snapshots.
pub use dcpu32_os_abi::{process::ProcessStatus, MAX_TASKS};
pub use dcpu32_os_abi::process::{ProcessDetail, WaitChannel, ARGUMENT_BYTES, FLAG_ADOPTED, FLAG_EXECUTED, FLAG_STOPPED};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
use dcpu32_os_abi::process::{
    PROCFS_RECORD_BYTES, SNAPSHOT_PROCFS, SNAPSHOT_PROCFS_LOCAL, LONG_RECORD_BYTES, MEMORY_RECORD_BYTES, RECORD_BYTES, SNAPSHOT, SNAPSHOT_LONG, SNAPSHOT_WITH_GROUPS, SNAPSHOT_WITH_MEMORY,
    SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES,
};

#[cfg(target_arch = "dcpu32")]
pub fn control(option: u32, words: [u32; 4]) -> Result<u32, u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process_control::CALL, option, words);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

#[cfg(target_arch="dcpu32")]
pub fn cgroup_control(op:u32,group:u32,a:u32,b:u32)->Result<[u32;4],u32>{
    let r=crate::transport::invoke(dcpu32_os_abi::cgroup::CALL,op,[group,a,b,0]);
    if r.status==0 {Ok(r.words)}else{Err(r.words[0])}
}

#[cfg(target_arch = "dcpu32")]
pub fn caller_translate_ids(tid: u32, groups: u32, [a, b, c]: [u32; 3]) -> Result<[u32; 3], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::CALLER_TRANSLATE_IDS, tid, [groups, a, b, c]);
    let [a, b, c, _] = reply.words;
    if reply.status == 0 { Ok([a, b, c]) } else { Err(a) }
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_pid_namespace(op: u32, id: u32) -> Result<u32, u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_PID_NAMESPACE, op, [id, 0, 0, 0]);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

pub enum IdMapOp<'a> {
    Open(u32),
    Read(u32),
    Write(&'a [[u32; 3]]),
    SetGroups(bool),
    Close,
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_map_file(id: u32, op: IdMapOp<'_>) -> Result<[u32; 3], u32> {
    use dcpu32_os_abi::process::{id_map as abi, PROC_MAP_FILE};
    let words = match op {
        IdMapOp::Open(kind) => [abi::OPEN, kind, 0, 0],
        IdMapOp::Read(index) => [abi::READ, index, 0, 0],
        IdMapOp::Write(ranges) => [abi::WRITE, ranges.as_ptr() as u32, ranges.len() as u32, 0],
        IdMapOp::SetGroups(allow) => [abi::WRITE, u32::from(allow), 0, 0],
        IdMapOp::Close => [abi::CLOSE, 0, 0, 0],
    };
    let reply = crate::transport::invoke(PROC_MAP_FILE, id, words);
    let [a, b, c, _] = reply.words;
    if reply.status == 0 { Ok([a, b, c]) } else { Err(a) }
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_viewer() -> Result<u32, u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_VIEWER, 0, [0; 4]);
    if reply.status == 0 { Ok(reply.words[0]) } else { Err(reply.words[0]) }
}

#[cfg(target_arch = "dcpu32")]
pub fn memory_pages() -> Result<[u32; 2], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::MEMORY_PAGES, 0, [0; 4]);
    if reply.status == 0 { Ok([reply.words[0], reply.words[1]]) } else { Err(reply.words[0]) }
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_accounting(pid: u32) -> Result<dcpu32_os_abi::process::ProcessAccounting, u32> {
    let mut record = dcpu32_os_abi::process::ProcessAccounting::default();
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_ACCOUNTING, pid,
        [core::ptr::from_mut(&mut record) as u32, core::mem::size_of_val(&record) as u32, 0, 0]);
    if reply.status == 0 { Ok(record) } else { Err(reply.words[0]) }
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_map(pid: u32, page: u32) -> Result<[u32; 4], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_MAP, pid, [page, 0, 0, 0]);
    if reply.status == 0 { Ok(reply.words) } else { Err(reply.words[0]) }
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_mapping(pid: u32, page: u32) -> Result<[u32; 6], u32> {
    let mut backing = dcpu32_os_abi::process::MapBacking::default();
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_MAP, pid,
        [page, core::ptr::from_mut(&mut backing) as u32, 0, 0]);
    if reply.status != 0 { return Err(reply.words[0]); }
    let [start, end, flags, offset] = reply.words;
    Ok([start, end, flags, offset, backing.lease, backing.offset_high])
}

#[cfg(target_arch = "dcpu32")]
pub fn proc_cmdline(pid: u32, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
    let offset = u32::try_from(offset).unwrap_or(u32::MAX);
    let reply = crate::transport::invoke(dcpu32_os_abi::process::PROC_CMDLINE, pid,
        [output.as_mut_ptr() as u32, output.len() as u32, offset, 0]);
    if reply.status != 0 { return Err(reply.words[0]); }
    let count = reply.words[0] as usize;
    if count > output.len() { return Err(crate::EIO); }
    Ok(count)
}

/// Read the available prefix of the original argv with NUL separators.
/// The final argument may be incomplete. The returned length can be zero.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn arguments(pid: u32, output: &mut [u8]) -> Result<usize, u32> {
    use dcpu32_os_abi::process::READ_ARGUMENTS;

    let capacity = output.len().min(ARGUMENT_BYTES);
    let reply = crate::transport::invoke(
        READ_ARGUMENTS, pid, [output.as_mut_ptr() as u32, capacity as u32, 0, 0],
    );
    let length = reply.words[0] as usize;
    if reply.status != 0 {
        return Err(if length == 0 { crate::EIO } else { reply.words[0] });
    }
    if length > capacity {
        return Err(crate::EIO);
    }
    Ok(length)
}

#[cfg(target_arch = "dcpu32")]
pub fn procfs_snapshot(output: &mut [ProcessStatus], local_ids: bool) -> Result<usize, u32> {
    snapshot_inner(output, if local_ids { SNAPSHOT_PROCFS_LOCAL } else { SNAPSHOT_PROCFS }, PROCFS_RECORD_BYTES)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn snapshot(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_GROUPS, RECORD_BYTES)
}

pub use dcpu32_os_abi::process::{SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_SPORADIC};
use crate::stat::Timespec;
#[cfg(target_arch = "dcpu32")]
use dcpu32_os_abi::process::SporadicParams;

/// POSIX scheduling parameters for processes and threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct SchedParam {
    pub sched_priority: i32,
    pub sched_ss_low_priority: i32,
    pub sched_ss_repl_period: Timespec,
    pub sched_ss_init_budget: Timespec,
    pub sched_ss_max_repl: i32,
}

#[cfg(target_arch = "dcpu32")]
const _: () = {
    use core::mem::{align_of, offset_of, size_of};
    assert!(size_of::<SchedParam>() == 48 && align_of::<SchedParam>() == 8);
    assert!(offset_of!(SchedParam, sched_ss_low_priority) == 4);
    assert!(offset_of!(SchedParam, sched_ss_repl_period) == 8);
    assert!(offset_of!(SchedParam, sched_ss_init_budget) == 24);
    assert!(offset_of!(SchedParam, sched_ss_max_repl) == 40);
};

impl SchedParam {
    pub fn with_priority(sched_priority: i32) -> Self {
        Self { sched_priority, ..Self::default() }
    }

    #[cfg(target_arch = "dcpu32")]
    pub(crate) unsafe fn read_for_policy(param: *const Self, policy: i32) -> Self {
        // FIFO and RR callers may initialize only sched_priority. Even for
        // sporadic, the reserved words of C's timespec may be uninitialized.
        use core::ptr::addr_of;
        let mut result = Self::with_priority(unsafe { addr_of!((*param).sched_priority).read() });
        if policy == SCHED_SPORADIC {
            unsafe {
                result.sched_ss_low_priority = addr_of!((*param).sched_ss_low_priority).read();
                result.sched_ss_repl_period = Timespec::new(
                    addr_of!((*param).sched_ss_repl_period.tv_sec).read(),
                    addr_of!((*param).sched_ss_repl_period.tv_nsec).read(),
                );
                result.sched_ss_init_budget = Timespec::new(
                    addr_of!((*param).sched_ss_init_budget.tv_sec).read(),
                    addr_of!((*param).sched_ss_init_budget.tv_nsec).read(),
                );
                result.sched_ss_max_repl = addr_of!((*param).sched_ss_max_repl).read();
            }
        }
        result
    }

    #[cfg(target_arch = "dcpu32")]
    pub(crate) fn sporadic_wire(self) -> Result<SporadicParams, u32> {
        use crate::{time::to_micros, EINVAL};
        use dcpu32_os_abi::process::{SCHED_RT_MAX, SS_REPL_MAX};
        let period = self.sched_ss_repl_period;
        let budget = self.sched_ss_init_budget;
        let budget_us = to_micros(budget, true).map_err(|_| EINVAL)?;
        let period_us = to_micros(period, true).map_err(|_| EINVAL)?;
        let low_priority = u32::try_from(self.sched_ss_low_priority).map_err(|_| EINVAL)?;
        let max_replenishments = u32::try_from(self.sched_ss_max_repl).map_err(|_| EINVAL)?;
        if (budget.tv_sec, budget.tv_nsec) > (period.tv_sec, period.tv_nsec)
            || budget_us == 0 || !(1..=SCHED_RT_MAX).contains(&self.sched_priority)
            || !(1..self.sched_priority as u32).contains(&low_priority)
            || !(1..=SS_REPL_MAX).contains(&max_replenishments)
        {
            return Err(EINVAL);
        }
        Ok(SporadicParams {
            low_priority, max_replenishments, budget_us, period_us,
        })
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn scheduling_info(id: u32, op: u32, policy: i32, priority: i32, address: u32) -> Result<[u32; 4], u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::SCHEDULING_INFO, id, [op, policy as u32, priority as u32, address]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(reply.words),
        (_, 0) => Err(crate::ENOSYS),
        (_, error) => Err(error),
    }
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn process_scheduling(pid: i32) -> Result<[u32; 4], u32> {
    if pid < 0 { return Err(crate::ESRCH); }
    scheduling_info(pid as u32, dcpu32_os_abi::process::SCHED_PROCESS_GET, SCHED_OTHER, 0, 0)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn scheduling_parameters(id: u32, op: u32) -> Result<(i32, SchedParam), u32> {
    let mut buffer = [0; SporadicParams::BYTES];
    let words = scheduling_info(id, op, SCHED_OTHER, 0, buffer.as_mut_ptr() as u32)?;
    let policy = words[0] as i32;
    let mut params = SchedParam::with_priority(words[1] as i32);
    if policy == SCHED_SPORADIC {
        let wire = SporadicParams::decode(&buffer);
        params.sched_ss_low_priority = wire.low_priority as i32;
        params.sched_ss_max_repl = wire.max_replenishments as i32;
        params.sched_ss_repl_period = crate::time::from_micros(wire.period_us);
        params.sched_ss_init_budget = crate::time::from_micros(wire.budget_us);
    }
    Ok((policy, params))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn set_scheduling_parameters(id: u32, op: u32, policy: i32, param: SchedParam) -> Result<i32, u32> {
    let record = if policy == SCHED_SPORADIC { Some(param.sporadic_wire()?.encode()) } else { None };
    let address = record.as_ref().map_or(0, |bytes| bytes.as_ptr() as u32);
    scheduling_info(id, op, policy, param.sched_priority, address).map(|words| words[0] as i32)
}

/// Query the policy and parameters of a process. Zero selects the calling process.
#[cfg(target_arch = "dcpu32")]
pub fn scheduling(pid: i32) -> Result<(i32, SchedParam), u32> {
    if pid < 0 { return Err(crate::ESRCH); }
    scheduling_parameters(pid as u32, dcpu32_os_abi::process::SCHED_PROCESS_GET)
}

/// Change the parameters and optionally the policy, returning the previous policy.
#[cfg(target_arch = "dcpu32")]
pub fn set_scheduling(pid: i32, policy: Option<i32>, param: SchedParam) -> Result<i32, u32> {
    set_scheduling_with(pid, policy, |_| param)
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn set_scheduling_with(
    pid: i32, policy: Option<i32>, params: impl FnOnce(i32) -> SchedParam,
) -> Result<i32, u32> {
    use dcpu32_os_abi::process::{SCHED_PROCESS_PRIORITY, SCHED_PROCESS_SET};
    if pid < 0 { return Err(crate::ESRCH); }
    let (op, policy) = match policy {
        Some(policy) => (SCHED_PROCESS_SET, policy),
        None => (SCHED_PROCESS_PRIORITY, process_scheduling(pid)?[0] as i32),
    };
    set_scheduling_parameters(pid as u32, op, policy, params(policy))
}

/// Give the next runnable task a turn without arming a timer.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn sched_yield() -> Result<(), u32> {
    let reply = crate::transport::invoke(dcpu32_os_abi::process::SCHED_YIELD, 0, [0; 4]);
    match (reply.status, reply.words[0]) {
        (0, _) => Ok(()),
        (_, 0) => crate::time::nanosleep(crate::stat::Timespec::default(), None),
        (_, error) => Err(error),
    }
}

/// Include the mapped virtual address space size in each returned record.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn snapshot_with_memory(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_MEMORY, MEMORY_RECORD_BYTES)
}

/// Include the calendar timestamp recorded when the process was created.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn snapshot_with_start_time(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_WITH_START_TIME, START_TIME_RECORD_BYTES)
}

/// Include memory accounting, start times and scheduler wait categories.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn snapshot_long(output: &mut [ProcessStatus]) -> Result<usize, u32> {
    snapshot_inner(output, SNAPSHOT_LONG, LONG_RECORD_BYTES)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn snapshot_inner(output: &mut [ProcessStatus], version: u32, stride: usize) -> Result<usize, u32> {
    let mut bytes = [0; dcpu32_os_abi::process::SNAPSHOT_OUTPUT_MAX];
    let capacity = output.len().min(MAX_TASKS);
    let reply = crate::transport::invoke(
        SNAPSHOT, bytes.as_mut_ptr() as u32, [capacity as u32, version, 0, 0],
    );
    let count = reply.words[0] as usize;
    if reply.status != 0 {
        return Err(if count == 0 { crate::EIO } else { reply.words[0] });
    }
    if count > capacity || reply.words[1] != stride as u32 {
        return Err(crate::EIO);
    }
    for (row, encoded) in output[..count].iter_mut().zip(bytes.chunks_exact(stride)) {
        *row = match version {
            SNAPSHOT_WITH_MEMORY => ProcessStatus::decode_memory(encoded.try_into().unwrap()),
            SNAPSHOT_WITH_START_TIME => ProcessStatus::decode_start_time(encoded.try_into().unwrap()),
            SNAPSHOT_PROCFS | SNAPSHOT_PROCFS_LOCAL => ProcessStatus::decode_procfs(encoded.try_into().unwrap()),
            SNAPSHOT_LONG => ProcessStatus::decode_long(encoded.try_into().unwrap()),
            _ => ProcessStatus::decode(encoded.try_into().unwrap()),
        };
    }
    Ok(count)
}
