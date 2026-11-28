//! Process groups, sessions and group-aware waits. Task identities outlive
//! image replacement and are stored independently of the syscall registers.
use super::{task_slot, Kernel, State, Task, ECHILD, EINVAL};
use dcpu32_os_abi::{GETPGID, GETPPID, GETSID, SETPGID, SETSID, WNOHANG};

const EPERM: u32 = 1;
const ESRCH: u32 = 3;
const EACCES: u32 = 13;

#[derive(Clone, Copy)]
pub(super) struct Membership {
    group: u32,
    session: u32,
}

impl Membership {
    pub(super) const fn new(leader: u32) -> Self {
        Self { group: leader, session: leader }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WaitTarget {
    All,
    Process(u32),
    Group(u32),
}

impl WaitTarget {
    pub(super) fn new(pid: i32, caller: &Task) -> Self {
        match pid {
            -1 => Self::All,
            0 => Self::Group(caller.membership.group),
            pid if pid > 0 => Self::Process(pid as u32),
            pid => Self::Group(pid.unsigned_abs()),
        }
    }

    pub(super) fn matches(self, task: &Task) -> bool {
        match self {
            Self::All => true,
            Self::Process(pid) => task.pid == pid,
            Self::Group(group) => task.membership.group == group,
        }
    }
}

pub(super) fn listed(task: &Task) -> bool {
    !matches!(task.state, State::Dead | State::ForkPending)
}

impl Kernel {
    fn process_slot(&self, pid: u32) -> Option<usize> {
        task_slot(pid).filter(|&slot| {
            !self.is_service(slot) && self.tasks[slot].pid == pid && listed(&self.tasks[slot])
        })
    }

    fn group_members(&self, group: u32) -> impl Iterator<Item = &Task> {
        self.tasks.iter().filter(move |task| listed(task) && task.membership.group == group)
    }

    fn process_id_slot(&self, pid: u32) -> Result<usize, u32> {
        if pid == 0 {
            Ok(self.current)
        } else {
            self.process_slot(pid).ok_or(ESRCH)
        }
    }

    fn set_group(&mut self, pid: u32, group: u32) -> Result<u32, u32> {
        if group > i32::MAX as u32 {
            return Err(EINVAL);
        }
        let slot = self.process_id_slot(pid)?;
        let caller = &self.tasks[self.current];
        let target = &self.tasks[slot];
        if slot != self.current {
            if target.parent != caller.pid {
                return Err(ESRCH);
            }
            if target.executed {
                return Err(EACCES);
            }
        }
        if target.membership.session == target.pid || target.membership.session != caller.membership.session {
            return Err(EPERM);
        }
        let group = if group == 0 { target.pid } else { group };
        if group != target.pid
            && !self.group_members(group).any(|task| task.membership.session == caller.membership.session)
        {
            return Err(EPERM);
        }
        let parent = target.parent;
        self.tasks[slot].membership.group = group;
        self.check_waiting_parent(parent);
        Ok(0)
    }

    fn create_session(&mut self) -> Result<u32, u32> {
        let pid = self.tasks[self.current].pid;
        let parent = self.tasks[self.current].parent;
        if self.group_members(pid).next().is_some() {
            return Err(EPERM);
        }
        self.tasks[self.current].membership = Membership::new(pid);
        self.check_waiting_parent(parent);
        Ok(pid)
    }

    pub(super) fn process_call(&mut self, op: u32, pid: u32, group: u32) {
        let result = match op {
            GETPPID => Ok(self.tasks[self.current].parent),
            GETPGID => self.process_id_slot(pid).map(|slot| self.tasks[slot].membership.group),
            GETSID => self.process_id_slot(pid).map(|slot| self.tasks[slot].membership.session),
            SETPGID => self.set_group(pid, group),
            SETSID => self.create_session(),
            _ => unreachable!(),
        };
        match result {
            Ok(value) => self.tasks[self.current].frame.complete(0, 0, [value, 0, 0, 0]),
            Err(errno) => self.tasks[self.current].error(errno),
        }
    }

    pub(super) fn waitpid(&mut self, pid: i32, options: u32) {
        let parent = self.current;
        if options & !WNOHANG != 0 {
            self.tasks[parent].error(EINVAL);
            return;
        }
        let task = &self.tasks[parent];
        let want = WaitTarget::new(pid, task);
        let mut children = false;
        for (slot, child) in self.tasks.iter().enumerate() {
            if child.parent != task.pid || !listed(child) || !want.matches(child) {
                continue;
            }
            if let State::Zombie(status) = child.state {
                self.reap(parent, slot, status);
                return;
            }
            children = true;
        }
        if !children {
            self.tasks[parent].error(ECHILD);
        } else if options & WNOHANG != 0 {
            self.tasks[parent].frame.complete(0, 0, [0; 4]);
        } else {
            self.tasks[parent].state = State::WaitingChild(want);
        }
    }

    fn check_waiting_parent(&mut self, pid: u32) {
        let Some(slot) = self.process_slot(pid) else { return; };
        let State::WaitingChild(want @ WaitTarget::Group(_)) = self.tasks[slot].state else { return; };
        if !self.tasks.iter().any(|child| child.parent == pid && listed(child) && want.matches(child)) {
            self.tasks[slot].error(ECHILD);
        }
    }
}
