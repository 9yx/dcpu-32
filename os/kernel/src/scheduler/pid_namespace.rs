//! A process has one PID in each namespace from the root to its own.
//! Namespace identities are generation-tagged IPC endpoints of their init processes.
use super::{task_slot, Kernel, Task, EAGAIN, MAX_TASKS};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Children {
    Current,
    AwaitingInit,
    WithInit(u32),
}

#[derive(Clone, Copy)]
struct Entry {
    init: u32,
    pid: u32,
}

#[derive(Clone, Copy)]
pub(super) struct PidPath {
    private: [Entry; MAX_TASKS],
    depth: usize,
}

impl PidPath {
    pub(super) const ROOT: Self = Self {
        private: [Entry { init: 0, pid: 0 }; MAX_TASKS],
        depth: 0,
    };

    pub(super) fn init(&self) -> Option<u32> {
        self.entries().last().map(|entry| entry.init)
    }

    pub(super) fn depth(&self) -> usize {
        self.depth
    }

    pub(super) fn is_private_init(&self, process: u32) -> bool {
        self.init() == Some(process)
    }

    fn number_in(&self, viewer: &Self, endpoint: u32) -> u32 {
        let Some(namespace) = viewer.entries().last() else { return endpoint };
        self.entries().get(viewer.depth - 1).filter(|entry| entry.init == namespace.init)
            .map_or(0, |entry| entry.pid)
    }

    fn entries(&self) -> &[Entry] {
        &self.private[..self.depth]
    }
}

impl Task {
    pub(super) fn may_create_pid_namespace(&self) -> bool {
        self.sets().effective & (1 << dcpu32_os_abi::capability::SYS_ADMIN) != 0
    }
}

impl Kernel {
    pub(super) fn visible_process_id(&self, viewer: usize, target: u32) -> u32 {
        let path = &self.tasks[self.tasks[viewer].leader_slot()].pid_path;
        if path.depth == 0 { return target; }
        let Some(slot) = task_slot(target) else { return 0 };
        let task = &self.tasks[slot];
        if task.pid != target || task.process_id != target {
            return 0;
        }
        task.pid_path.number_in(path, target)
    }

    pub(super) fn visible_tid(&self, viewer: usize, slot: usize) -> u32 {
        self.tasks[slot].pid_path.number_in(&self.tasks[self.tasks[viewer].leader_slot()].pid_path, self.tasks[slot].pid)
    }

    pub(super) fn resolve_tid(&self, viewer: usize, tid: u32) -> Option<usize> {
        if tid == 0 { return None; }
        if self.tasks[self.tasks[viewer].leader_slot()].pid_path.depth == 0 {
            return task_slot(tid).filter(|&slot| self.tasks[slot].pid == tid && self.tasks[slot].alive());
        }
        (0..self.slot_end).find(|&slot| self.tasks[slot].alive() && self.visible_tid(viewer, slot) == tid)
    }

    // A group or session can outlive its leader and its original task slot.
    pub(super) fn visible_job_id(&self, viewer: usize, endpoint: u32) -> u32 {
        let visible = self.visible_process_id(viewer, endpoint);
        if visible != 0 || endpoint == 0 { return visible; }
        let path = &self.tasks[self.tasks[viewer].leader_slot()].pid_path;
        self.retired_jobs.iter().find(|(id, _)| *id == endpoint)
            .map_or(0, |(_, job)| job.number_in(path, endpoint))
    }

    pub(super) fn resolve_group(&self, viewer: usize, local: u32) -> Option<u32> {
        if local == 0 { return None; }
        if self.tasks[self.tasks[viewer].leader_slot()].pid_path.depth == 0 { return Some(local); }
        self.tasks[..self.slot_end].iter().filter(|task| super::process::listed(task))
            .map(|task| task.membership.group)
            .find(|&group| self.visible_job_id(viewer, group) == local)
    }

    pub(super) fn retain_job_id(&mut self, slot: usize) {
        let leader = &self.tasks[slot];
        let endpoint = leader.pid;
        if leader.pid_path.depth == 0 { return; }
        let tasks = &self.tasks[..self.slot_end];
        let referenced = |id| tasks.iter().any(|task|
            task.pid != endpoint && task.state != super::State::Dead && task.membership.contains(id));
        if !referenced(endpoint) { return; }
        // Each surviving task references at most two job IDs.
        let record = self.retired_jobs.iter_mut().find(|(id, _)| *id == 0 || !referenced(*id))
            .expect("bounded by surviving group and session memberships");
        *record = (endpoint, leader.pid_path);
    }

    pub(super) fn resolve_process_id(&self, viewer: usize, pid: u32) -> Option<u32> {
        if pid == 0 { return None; }
        if self.tasks[self.tasks[viewer].leader_slot()].pid_path.depth == 0 {
            return Some(pid);
        }
        self.tasks[..self.slot_end].iter()
            .find(|task| super::process::listed(task) && self.visible_process_id(viewer, task.pid) == pid)
            .map(|task| task.pid)
    }

    pub(super) fn visible_process_slot(&self, viewer: usize, pid: u32) -> Option<usize> {
        self.resolve_process_id(viewer, pid).and_then(|endpoint| self.process_slot(endpoint))
    }

    pub(super) fn unshare_caller_pid_namespace(&mut self) {
        use super::{SERVER, EINVAL, EPERM};
        let Some(slot) = self.transaction_owner() else { return };
        let task = &self.tasks[slot];
        let error = if !task.may_create_pid_namespace() {
            Some(EPERM)
        } else if task.children_pid_namespace != Children::Current
            || self.tasks[..self.slot_end].iter().enumerate().any(|(i, other)|
                i != slot && other.process_id == task.process_id && other.alive()) {
            Some(EINVAL)
        } else if task.pid_path.depth == MAX_TASKS {
            Some(28) // ENOSPC
        } else { None };
        if let Some(errno) = error {
            self.tasks[SERVER].error(errno);
        } else {
            self.tasks[slot].children_pid_namespace = Children::AwaitingInit;
            self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
        }
    }

    pub(super) fn setns_caller_pid_namespace(&mut self, endpoint: u32, saved_gid: u32) {
        use super::{SERVER, EINVAL, EPERM, ESRCH};
        use dcpu32_os_abi::capability::SYS_ADMIN;
        let Some(caller) = self.transaction_owner() else { return };
        let Some(target) = self.process_slot(endpoint).filter(|&slot| self.tasks[slot].alive()) else {
            return self.tasks[SERVER].error(ESRCH);
        };
        let task = &self.tasks[caller];
        let path = &self.tasks[target].pid_path;
        let init = path.init();
        let owner = init.map_or(0, |id| self.tasks[task_slot(id).unwrap()].pid_namespace_owner);
        if !task.may_create_pid_namespace() || !self.capable_in(caller, owner, SYS_ADMIN)
            || !self.may_read_pidfd_namespaces(caller, target, saved_gid) {
            return self.tasks[SERVER].error(EPERM);
        }
        if path.number_in(&task.pid_path, endpoint) == 0 {
            return self.tasks[SERVER].error(EINVAL);
        }
        self.tasks[caller].children_pid_namespace = if init == task.pid_path.init() {
            Children::Current
        } else {
            Children::WithInit(init.unwrap())
        };
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn fork_namespace_parent(&self, parent: usize, new_pid: bool) -> Result<(usize, bool), u32> {
        use Children::*;
        match self.tasks[parent].children_pid_namespace {
            Current => Ok((self.tasks[parent].leader_slot(), new_pid)),
            _ if new_pid => Err(super::EINVAL),
            AwaitingInit => Ok((self.tasks[parent].leader_slot(), true)),
            WithInit(endpoint) => {
                let slot = task_slot(endpoint).unwrap();
                if self.tasks[slot].pid == endpoint && self.tasks[slot].alive() {
                    Ok((slot, false))
                } else {
                    Err(12) // ENOMEM: this namespace no longer accepts new children.
                }
            }
        }
    }

    pub(super) fn child_pid_path(&self, parent: usize, endpoint: u32, new_namespace: bool)
        -> Result<PidPath, u32>
    {
        let mut path = self.tasks[parent].pid_path;
        for entry in &mut path.private[..path.depth] {
            let init = &self.tasks[task_slot(entry.init).unwrap()];
            if init.pid != entry.init || !init.alive() {
                return Err(12); // ENOMEM when the namespace init has exited.
            }
            if init.next_namespace_pid > i32::MAX as u32 {
                return Err(EAGAIN);
            }
            entry.pid = init.next_namespace_pid;
        }
        if new_namespace {
            let entry = path.private.get_mut(path.depth).ok_or(28u32)?; // ENOSPC
            *entry = Entry { init: endpoint, pid: 1 };
            path.depth += 1;
        }
        Ok(path)
    }

    // Only advance the counters after the address space was copied successfully.
    pub(super) fn consume_namespace_pids(&mut self, parent: usize) {
        for index in 0..self.tasks[parent].pid_path.depth {
            let init = self.tasks[parent].pid_path.private[index].init;
            self.tasks[task_slot(init).unwrap()].next_namespace_pid += 1;
        }
    }
}
