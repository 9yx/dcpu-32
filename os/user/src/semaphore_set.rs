//! XSI semaphore sets owned by the user-space POSIX service.
//!
//! The domain evaluates the complete operation array before publishing any
//! changes. The adapter supplies the authenticated caller and owns the IPC
//! wait, so the same domain runs independently in host tests.

pub use crate::sysv_ipc::{Caller, Permissions, EIDRM, IPC_CREAT, IPC_EXCL, IPC_PRIVATE};
use crate::{
    ipc_status::{Entry, Facility, FIRST_EVENT},
    sysv_ipc::{ALTER, READ},
    E2BIG, EAGAIN, EEXIST, EFBIG, EINVAL, ENOENT, ENOSPC, EPERM, ERANGE,
};
use dcpu32_os_abi::{task_slot, MAX_TASKS};

pub const SEMAPHORES_MAX: usize = 16;
pub const OPERATIONS_MAX: usize = 32;
pub const VALUE_MAX: u16 = i16::MAX as u16;
const SETS_MAX: usize = 8;
const ADJUSTMENT_MAX: i32 = i16::MAX as i32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SemaphoreOperation {
    pub index: u16,
    pub delta: i16,
    pub nowait: bool,
    pub undo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitFor {
    Increase,
    Zero,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OperationResult {
    Complete,
    Blocked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct SetStatus {
    pub permissions: Permissions,
    pub count: u32,
    pub operation_time: i64,
    pub change_time: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SemaphoreStatus {
    pub value: u16,
    pub last_operator: i32,
    pub waiting_for_increase: u32,
    pub waiting_for_zero: u32,
}

#[derive(Clone, Copy)]
struct Wait {
    endpoint: u32,
    pid: i32,
    id: i32,
    index: u16,
    reason: WaitFor,
}

#[derive(Clone, Copy)]
struct Undo {
    pid: i32,
    values: [i16; SEMAPHORES_MAX],
}

impl Undo {
    const EMPTY: Self = Self { pid: 0, values: [0; SEMAPHORES_MAX] };
}

struct Set {
    id: i32,
    key: i32,
    status: SetStatus,
    operated: bool,
    values: [u16; SEMAPHORES_MAX],
    operators: [i32; SEMAPHORES_MAX],
    undo: [Undo; MAX_TASKS],
}

pub struct SemaphoreSets {
    sets: [Option<Set>; SETS_MAX],
    waits: [Option<Wait>; MAX_TASKS],
    last_id: i32,
}

impl SemaphoreSets {
    pub const fn new() -> Self {
        Self { sets: [const { None }; SETS_MAX], waits: [None; MAX_TASKS], last_id: 0 }
    }

    pub fn get(&mut self, key: i32, count: usize, flags: u32, caller: Caller) -> Result<i32, u32> {
        if key != IPC_PRIVATE {
            if let Some(set) = self.sets.iter().flatten().find(|set| set.key == key) {
                if flags & (IPC_CREAT | IPC_EXCL) == IPC_CREAT | IPC_EXCL {
                    return Err(EEXIST);
                }
                set.status.permissions.require_requested(caller, flags)?;
                if count > set.status.count as usize {
                    return Err(EINVAL);
                }
                return Ok(set.id);
            }
            if flags & IPC_CREAT == 0 {
                return Err(ENOENT);
            }
        }
        if !(1..=SEMAPHORES_MAX).contains(&count) {
            return Err(EINVAL);
        }
        let slot = self.sets.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.last_id.checked_add(1).ok_or(ENOSPC)?;
        *slot = Some(Set {
            id,
            key,
            status: SetStatus {
                permissions: Permissions::new(caller, flags),
                count: count as u32,
                operation_time: 0,
                change_time: caller.now,
            },
            operated: false,
            values: [0; SEMAPHORES_MAX],
            operators: [0; SEMAPHORES_MAX],
            undo: [Undo::EMPTY; MAX_TASKS],
        });
        self.last_id = id;
        Ok(id)
    }

    pub fn status(&self, id: i32, caller: Caller) -> Result<SetStatus, u32> {
        let set = self.set(id)?;
        set.status.permissions.require(caller, READ)?;
        Ok(set.status)
    }

    pub(crate) fn report(&self, caller: Caller, mut emit: impl FnMut(Entry)) -> bool {
        for set in self.sets.iter().flatten() {
            let status = set.status;
            if !status.permissions.can_report(caller) { continue; }
            emit(Entry {
                facility: Facility::Semaphore, id: set.id, key: set.key, permissions: status.permissions,
                flags: if set.operated { FIRST_EVENT } else { 0 },
                outstanding_bytes: 0, count: status.count, limit: 0,
                pids: [0; 2], times: [status.operation_time, 0],
                change_time: status.change_time,
            });
        }
        self.last_id != 0
    }

    pub fn semaphore_status(&self, id: i32, index: usize, caller: Caller) -> Result<SemaphoreStatus, u32> {
        let set = self.set(id)?;
        set.status.permissions.require(caller, READ)?;
        if index >= set.status.count as usize {
            return Err(EINVAL);
        }
        let mut status = SemaphoreStatus {
            value: set.values[index],
            last_operator: set.operators[index],
            waiting_for_increase: 0,
            waiting_for_zero: 0,
        };
        for wait in self.waits.iter().flatten().filter(|wait| wait.id == id && wait.index as usize == index) {
            match wait.reason {
                WaitFor::Increase => status.waiting_for_increase += 1,
                WaitFor::Zero => status.waiting_for_zero += 1,
            }
        }
        Ok(status)
    }

    pub fn values(&self, id: i32, caller: Caller) -> Result<&[u16], u32> {
        let set = self.set(id)?;
        set.status.permissions.require(caller, READ)?;
        Ok(&set.values[..set.status.count as usize])
    }

    pub(crate) fn alter_count(&self, id: i32, caller: Caller) -> Result<usize, u32> {
        let set = self.set(id)?;
        set.status.permissions.require(caller, ALTER)?;
        Ok(set.status.count as usize)
    }

    pub fn set_value(&mut self, id: i32, index: usize, value: u16, caller: Caller) -> Result<(), u32> {
        let set = self.set_mut(id)?;
        set.status.permissions.require(caller, ALTER)?;
        if index >= set.status.count as usize {
            return Err(EINVAL);
        }
        set.replace_values(index, &[value], caller.now)
    }

    pub fn set_values(&mut self, id: i32, values: &[u16], caller: Caller) -> Result<(), u32> {
        let set = self.set_mut(id)?;
        set.status.permissions.require(caller, ALTER)?;
        if values.len() != set.status.count as usize {
            return Err(EINVAL);
        }
        set.replace_values(0, values, caller.now)
    }

    pub fn set_permissions(&mut self, id: i32, owner: u32, group: u32, mode: u32, caller: Caller) -> Result<(), u32> {
        let set = self.set_mut(id)?;
        if !set.status.permissions.can_administer(caller) {
            return Err(EPERM);
        }
        set.status.permissions.owner = owner;
        set.status.permissions.group = group;
        set.status.permissions.mode = mode & 0o777;
        set.status.change_time = caller.now;
        Ok(())
    }

    pub fn remove(&mut self, id: i32, caller: Caller) -> Result<(), u32> {
        let slot = self.set_index(id)?;
        if !self.sets[slot].as_ref().unwrap().status.permissions.can_administer(caller) {
            return Err(EPERM);
        }
        self.sets[slot] = None;
        Ok(())
    }

    pub fn operate(
        &mut self, id: i32, operations: &[SemaphoreOperation], caller: Caller,
        confirm: impl FnOnce() -> Result<(), u32>,
    ) -> Result<OperationResult, u32> {
        self.operate_for(caller.pid as u32, id, operations, caller, |commit| {
            if commit { confirm() } else { Ok(()) }
        })
    }

    /// The endpoint owns its wait, while the process owns its undo adjustments.
    /// The ready callback runs before reporting an error or committing a batch.
    pub(crate) fn operate_for(
        &mut self, endpoint: u32, id: i32, operations: &[SemaphoreOperation], caller: Caller,
        confirm: impl FnOnce(bool) -> Result<(), u32>,
    ) -> Result<OperationResult, u32> {
        let process = process_slot(caller.pid).ok_or(EINVAL)?;
        let waiter = task_slot(endpoint).ok_or(EINVAL)?;
        let previously_waiting = self.waits[waiter].is_some_and(|wait| {
            wait.endpoint == endpoint && wait.pid == caller.pid && wait.id == id
        });
        let result = (|| {
            let slot = self.set_index(id).map_err(|errno| if previously_waiting { EIDRM } else { errno })?;
            let set = self.sets[slot].as_ref().unwrap();
            let adjustment = set.undo[process];
            let mut undo = if adjustment.pid == caller.pid { adjustment.values } else { Undo::EMPTY.values };
            let mut values = set.values;
            let wait = set.evaluate(caller, operations, &mut values, &mut undo)?;
            Ok::<_, u32>((slot, values, undo, wait))
        })();

        if let Ok((_, _, _, Some((index, reason)))) = result {
            self.waits[waiter] = Some(Wait { endpoint, pid: caller.pid, id, index, reason });
            return Ok(OperationResult::Blocked);
        }

        // Cancellation can win before the batch is published, even once ready.
        if let Err(errno) = confirm(result.is_ok()) {
            if errno != EAGAIN {
                self.waits[waiter] = None;
            }
            return Err(errno);
        }
        self.waits[waiter] = None;
        let (slot, values, undo, _) = result?;
        let set = self.sets[slot].as_mut().unwrap();
        set.values = values;
        set.undo[process] = Undo { pid: caller.pid, values: undo };
        for operation in operations {
            set.operators[operation.index as usize] = caller.pid;
        }
        set.operated = true;
        set.status.operation_time = caller.now;
        Ok(OperationResult::Complete)
    }

    pub fn cancel(&mut self, pid: i32) -> bool {
        u32::try_from(pid).is_ok_and(|endpoint| self.cancel_endpoint(endpoint))
    }

    pub(crate) fn cancel_endpoint(&mut self, endpoint: u32) -> bool {
        let Some(slot) = task_slot(endpoint) else { return false; };
        if self.waits[slot].is_some_and(|wait| wait.endpoint == endpoint) {
            self.waits[slot] = None;
            return true;
        }
        false
    }

    pub fn process_exited(&mut self, pid: i32) {
        for wait in &mut self.waits {
            if wait.is_some_and(|wait| wait.pid == pid) {
                *wait = None;
            }
        }
        let Some(slot) = process_slot(pid) else { return };
        for set in self.sets.iter_mut().flatten() {
            if set.undo[slot].pid != pid {
                continue;
            }
            let undo = core::mem::replace(&mut set.undo[slot], Undo::EMPTY);
            for (value, adjustment) in set.values.iter_mut().zip(undo.values) {
                let adjusted = i32::from(*value) + i32::from(adjustment);
                *value = adjusted.clamp(0, i32::from(VALUE_MAX)) as u16;
            }
        }
    }

    fn set_index(&self, id: i32) -> Result<usize, u32> {
        self.sets.iter().position(|set| set.as_ref().is_some_and(|set| set.id == id)).ok_or(EINVAL)
    }

    fn set(&self, id: i32) -> Result<&Set, u32> {
        Ok(self.sets[self.set_index(id)?].as_ref().unwrap())
    }

    fn set_mut(&mut self, id: i32) -> Result<&mut Set, u32> {
        let index = self.set_index(id)?;
        Ok(self.sets[index].as_mut().unwrap())
    }
}

impl Default for SemaphoreSets {
    fn default() -> Self {
        Self::new()
    }
}

impl Set {
    fn replace_values(&mut self, start: usize, values: &[u16], now: i64) -> Result<(), u32> {
        if values.iter().any(|&value| value > VALUE_MAX) {
            return Err(ERANGE);
        }
        let range = start..start + values.len();
        self.values[range.clone()].copy_from_slice(values);
        for undo in &mut self.undo {
            undo.values[range.clone()].fill(0);
        }
        self.status.change_time = now;
        Ok(())
    }

    fn evaluate(
        &self, caller: Caller, operations: &[SemaphoreOperation],
        values: &mut [u16; SEMAPHORES_MAX], undo: &mut [i16; SEMAPHORES_MAX],
    ) -> Result<Option<(u16, WaitFor)>, u32> {
        if operations.is_empty() {
            return Err(EINVAL);
        }
        if operations.len() > OPERATIONS_MAX {
            return Err(E2BIG);
        }
        let mut rights = 0;
        for operation in operations {
            if u32::from(operation.index) >= self.status.count {
                return Err(EFBIG);
            }
            rights |= if operation.delta == 0 { READ } else { ALTER };
        }
        self.status.permissions.require(caller, rights)?;
        for operation in operations {
            let index = operation.index as usize;
            let next = i32::from(values[index]) + i32::from(operation.delta);
            let reason = match operation.delta {
                0 if next != 0 => Some(WaitFor::Zero),
                ..=-1 if next < 0 => Some(WaitFor::Increase),
                _ => None,
            };
            if let Some(reason) = reason {
                if operation.nowait {
                    return Err(EAGAIN);
                }
                return Ok(Some((operation.index, reason)));
            }
            if next > i32::from(VALUE_MAX) {
                return Err(ERANGE);
            }
            if operation.undo {
                let adjusted = i32::from(undo[index]) - i32::from(operation.delta);
                if !(-ADJUSTMENT_MAX..=ADJUSTMENT_MAX).contains(&adjusted) {
                    return Err(ERANGE);
                }
                undo[index] = adjusted as i16;
            }
            values[index] = next as u16;
        }
        Ok(None)
    }
}

fn process_slot(pid: i32) -> Option<usize> {
    u32::try_from(pid).ok().and_then(task_slot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{EACCES, EIO};

    const OWNER: Caller = Caller { pid: 3, effective_uid: 1000, privileged: false, effective_gid: 200, now: 101 };
    const MEMBER: Caller = Caller { pid: 4, effective_uid: 1001, privileged: false, effective_gid: 200, now: 102 };

    const fn op(index: u16, delta: i16) -> SemaphoreOperation {
        SemaphoreOperation { index, delta, nowait: false, undo: false }
    }

    #[test]
    fn key_lookup_and_control_check_rights_and_keep_ids_distinct() {
        let mut sets = SemaphoreSets::new();
        assert_eq!(sets.get(1, 0, IPC_CREAT, OWNER), Err(EINVAL));
        let id = sets.get(1, 1, IPC_CREAT | 0o640, OWNER).unwrap();
        assert_eq!(sets.get(1, 0, 0o400, MEMBER), Ok(id));
        assert_eq!(sets.get(1, 0, 0o200, MEMBER), Err(EACCES));
        assert_eq!(sets.get(1, 2, 0, OWNER), Err(EINVAL));
        assert_eq!(sets.get(1, 0, IPC_CREAT | IPC_EXCL, OWNER), Err(EEXIST));
        assert_eq!(sets.values(id, MEMBER), Ok(&[0][..]));
        assert_eq!(sets.status(id, OWNER).unwrap().operation_time, 0);
        assert_eq!(sets.set_value(id, 0, 1, MEMBER), Err(EACCES));
        assert_eq!(sets.remove(id, MEMBER), Err(EPERM));
        assert_eq!(sets.remove(id, OWNER), Ok(()));
        assert_ne!(sets.get(1, 1, IPC_CREAT, OWNER), Ok(id));
        assert_eq!(sets.status(id, OWNER), Err(EINVAL));
    }

    #[test]
    fn operation_array_uses_order_but_parks_only_the_blocking_operation() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 2, 0o660, OWNER).unwrap();
        let add = SemaphoreOperation { undo: true, ..op(0, 2) };
        let take = op(1, -1);
        let batch = [add, take, op(0, -2)];
        assert_eq!(sets.operate(id, &batch, MEMBER, || panic!("blocked operation")),
            Ok(OperationResult::Blocked));
        assert_eq!(sets.values(id, OWNER), Ok(&[0, 0][..]));
        assert_eq!(sets.status(id, OWNER).unwrap().operation_time, 0);
        assert_eq!(sets.semaphore_status(id, 0, OWNER).unwrap().waiting_for_increase, 0);
        assert_eq!(sets.semaphore_status(id, 1, OWNER).unwrap().waiting_for_increase, 1);
        assert_eq!(sets.set_value(id, 1, 1, OWNER), Ok(()));
        assert_eq!(sets.operate(id, &batch, MEMBER, || Ok(())), Ok(OperationResult::Complete));
        assert_eq!(sets.values(id, OWNER), Ok(&[0, 0][..]));
        assert_eq!(sets.status(id, OWNER).unwrap().operation_time, MEMBER.now);
        let status = sets.semaphore_status(id, 1, OWNER).unwrap();
        assert_eq!((status.last_operator, status.waiting_for_increase), (MEMBER.pid, 0));
    }

    #[test]
    fn validates_all_operations_before_waiting() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 2, 0o640, OWNER).unwrap();
        sets.set_value(id, 0, 1, OWNER).unwrap();
        assert_eq!(sets.operate(id, &[op(0, 0), op(2, 0)], OWNER, || Ok(())), Err(EFBIG));
        assert_eq!(sets.operate(id, &[op(0, 0), op(1, 1)], MEMBER, || Ok(())), Err(EACCES));
        let status = sets.semaphore_status(id, 0, OWNER).unwrap();
        assert_eq!((status.value, status.waiting_for_zero, status.last_operator), (1, 0, 0));
    }

    #[test]
    fn failure_or_cancel_never_publishes_values_or_undo() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 2, 0o660, OWNER).unwrap();
        sets.set_value(id, 0, 1, OWNER).unwrap();
        let take = SemaphoreOperation { undo: true, ..op(0, -1) };
        let wait = op(1, -1);
        assert_eq!(sets.operate(id, &[take, SemaphoreOperation { nowait: true, ..wait }], MEMBER, || Ok(())),
            Err(EAGAIN));
        assert_eq!(sets.operate(id, &[take, op(9, 0)], MEMBER, || Ok(())), Err(EFBIG));
        assert_eq!(sets.operate(id, &[take, wait], MEMBER, || Ok(())), Ok(OperationResult::Blocked));
        sets.set_value(id, 1, 1, OWNER).unwrap();
        assert_eq!(sets.operate(id, &[take, wait], MEMBER, || Err(EAGAIN)), Err(EAGAIN));
        assert!(sets.cancel(MEMBER.pid));
        assert_eq!(sets.semaphore_status(id, 1, OWNER).unwrap().waiting_for_increase, 0);
        sets.process_exited(MEMBER.pid);
        assert_eq!(sets.values(id, OWNER), Ok(&[1, 1][..]));
        sets.set_value(id, 1, 0, OWNER).unwrap();
        assert_eq!(sets.operate(id, &[take, wait], MEMBER, || Ok(())), Ok(OperationResult::Blocked));
        sets.set_value(id, 1, 1, OWNER).unwrap();
        assert_eq!(sets.operate(id, &[take, wait], MEMBER, || Err(EIO)), Err(EIO));
        assert_eq!(sets.semaphore_status(id, 1, OWNER).unwrap().waiting_for_increase, 0);
        assert_eq!(sets.values(id, OWNER), Ok(&[1, 1][..]));
    }

    #[test]
    fn removing_set_distinguishes_parked_client_from_new_request() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 1, 0o660, OWNER).unwrap();
        sets.set_value(id, 0, 1, OWNER).unwrap();
        let wait = [op(0, 0)];
        assert_eq!(sets.operate(id, &wait, MEMBER, || Ok(())), Ok(OperationResult::Blocked));
        assert_eq!(sets.semaphore_status(id, 0, OWNER).unwrap().waiting_for_zero, 1);
        sets.remove(id, OWNER).unwrap();
        assert_eq!(sets.operate(id, &wait, OWNER, || Ok(())), Err(EINVAL));
        assert_eq!(sets.operate(id, &wait, MEMBER, || Ok(())), Err(EIDRM));
        assert!(!sets.cancel(MEMBER.pid));
    }

    #[test]
    fn control_resets_undo_and_exit_applies_only_the_exiting_pid() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 3, 0o660, OWNER).unwrap();
        sets.set_values(id, &[2, 2, 2], OWNER).unwrap();
        let decrement = [0, 1, 2].map(|index| SemaphoreOperation { undo: true, ..op(index, -1) });
        for caller in [OWNER, MEMBER] {
            assert_eq!(sets.operate(id, &decrement, caller, || Ok(())), Ok(OperationResult::Complete));
        }
        sets.set_value(id, 1, 4, OWNER).unwrap();
        sets.process_exited(OWNER.pid + MAX_TASKS as i32);
        assert_eq!(sets.values(id, MEMBER), Ok(&[0, 4, 0][..]));
        sets.process_exited(OWNER.pid);
        assert_eq!(sets.values(id, MEMBER), Ok(&[1, 4, 1][..]));
        sets.set_values(id, &[5, 6, 7], MEMBER).unwrap();
        sets.process_exited(MEMBER.pid);
        assert_eq!(sets.values(id, OWNER), Ok(&[5, 6, 7][..]));
    }

    #[test]
    fn value_and_undo_limits_leave_the_whole_array_unchanged() {
        let mut sets = SemaphoreSets::new();
        let id = sets.get(IPC_PRIVATE, 2, 0o660, OWNER).unwrap();
        let raise = SemaphoreOperation { undo: true, ..op(1, VALUE_MAX as i16) };
        sets.operate(id, &[raise], OWNER, || Ok(())).unwrap();
        assert_eq!(sets.operate(id, &[op(0, 1), op(1, 1)], OWNER, || Ok(())), Err(ERANGE));
        sets.operate(id, &[op(1, -(VALUE_MAX as i16))], MEMBER, || Ok(())).unwrap();
        assert_eq!(sets.operate(id, &[op(0, 1), SemaphoreOperation { undo: true, ..op(1, 1) }], OWNER, || Ok(())),
            Err(ERANGE));
        assert_eq!(sets.set_values(id, &[1, VALUE_MAX + 1], OWNER), Err(ERANGE));
        assert_eq!(sets.values(id, OWNER), Ok(&[0, 0][..]));
        sets.process_exited(OWNER.pid);
        assert_eq!(sets.values(id, MEMBER), Ok(&[0, 0][..]));
    }
}
