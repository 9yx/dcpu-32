//! A table is stored in one of its members' task slots. Thread slots already
//! have descriptor storage reserved for a future process, so splitting uses no heap.
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct Member {
    pub(super) tid: u32,
    pub(super) process: u32,
    pub(super) table: usize,
}

pub(super) struct FdGroups {
    pub(super) members: [Member; MAX_TASKS],
    // During synchronous dispatch the selected table occupies the process slot.
    pub(super) swapped: Option<(usize, usize)>,
}

impl FdGroups {
    pub(super) const fn new() -> Self {
        Self {
            members: [Member {
                tid: 0,
                process: 0,
                table: 0,
            }; MAX_TASKS],
            swapped: None,
        }
    }

    pub(super) fn register(&mut self, tid: u32, process: u32, table: usize) {
        self.members[task_slot(tid).unwrap()] = Member {
            tid,
            process,
            table,
        };
    }

    pub(super) fn logical(&self, tid: u32, process: u32) -> usize {
        let member = self.members[task_slot(tid).unwrap()];
        if member.tid == tid && member.process == process {
            member.table
        } else {
            task_slot(process).unwrap()
        }
    }

    fn physical(&self, table: usize) -> usize {
        match self.swapped {
            Some((a, b)) if table == a => b,
            Some((a, b)) if table == b => a,
            _ => table,
        }
    }

    pub(super) fn storage(&self, tid: u32, process: u32) -> usize {
        self.physical(self.logical(tid, process))
    }

    pub(super) fn for_process(&self, process: u32) -> dcpu32_os_abi::process::TaskMask {
        let mut mask = 0;
        for m in self
            .members
            .iter()
            .filter(|m| m.process == process && m.tid != 0)
        {
            mask |= 1 << self.physical(m.table);
        }
        if mask == 0 {
            mask = 1 << self.physical(task_slot(process).unwrap());
        }
        mask
    }
}

impl<D: BlockDevice> Server<'_, D> {
    fn swap_fd_storage(&mut self, a: usize, b: usize) {
        if a != b {
            let [a, b] = self.processes.get_disjoint_mut([a, b]).unwrap();
            a.descriptors.swap_table(&mut b.descriptors);
        }
    }

    pub(super) fn activate_fds(&mut self, tid: u32, process: u32) {
        let (Some(t), Some(p)) = (task_slot(tid), task_slot(process)) else {
            return;
        };
        if self.fd_groups.members[t].tid != tid {
            self.fd_groups.register(tid, process, p);
        }
        let table = self.fd_groups.logical(tid, process);
        if p != table {
            self.swap_fd_storage(p, table);
            self.fd_groups.swapped = Some((p, table));
        }
        self.processes[p].descriptors.set_caller(process);
    }

    pub(super) fn restore_fds(&mut self) {
        if let Some((a, b)) = self.fd_groups.swapped.take() {
            self.swap_fd_storage(a, b);
        }
    }

    pub(super) fn start_fd_member(&mut self, parent: u32, child: u32, process: u32) {
        let table = self.fd_groups.logical(parent, process);
        self.fd_groups.register(parent, process, table);
        self.fd_groups.register(child, process, table);
    }

    pub(super) fn unshare_fds(&mut self, tid: u32, process: u32) {
        self.restore_fds();
        let slot = task_slot(tid).unwrap();
        let table = self.fd_groups.logical(tid, process);
        if let Some(peer) =
            self.fd_groups.members.iter().position(|m| {
                m.tid != 0 && m.tid != tid && m.table == table
            })
        {
            let mut copy = self.processes[table].descriptors.unshared(&mut self.files);
            if slot == table {
                self.swap_fd_storage(slot, peer);
                for m in &mut self.fd_groups.members {
                    if m.tid != 0 && m.table == table {
                        m.table = peer;
                    }
                }
            }
            self.processes[slot].descriptors.swap_table(&mut copy);
            self.fd_groups.register(tid, process, slot);

        }
        self.activate_fds(tid, process);
    }

    pub(super) fn exit_fd_member(&mut self, tid: u32, process: u32) {
        let Some(slot) = task_slot(tid) else {
            return;
        };
        let member = self.fd_groups.members[slot];
        if member.tid != tid || member.process != process {
            return;
        }
        // The last thread runs process-exit handlers after THREAD_EXIT returns.
        if !self
            .fd_groups
            .members
            .iter()
            .any(|m| m.process == process && m.tid != tid)
        {
            return;
        }
        self.remove_fd_member(slot);
        self.finish_file_releases();
    }
    fn remove_fd_member(&mut self,slot:usize) {
        let member=core::mem::take(&mut self.fd_groups.members[slot]);
        if member.table!=slot {return;}
        if let Some(peer)=self.fd_groups.members.iter().position(|m|m.tid!=0 && m.table==slot){
            self.swap_fd_storage(slot,peer);
            for m in &mut self.fd_groups.members {if m.tid!=0 && m.table==slot {m.table=peer;}}
        } else {
            self.processes[slot].descriptors.set_caller(member.process);
            self.processes[slot].descriptors.close_slots(&mut self.files);
        }
    }
    pub(super) fn reset_fd_members(&mut self, pid: u32, survivor: Option<u32>) {
        if let Some(tid) = survivor {
            // Exec creates a private table before honoring FD_CLOEXEC.
            self.unshare_fds(tid, pid);
            self.restore_fds();
        }
        for slot in 0..MAX_TASKS {
            let member = self.fd_groups.members[slot];
            if member.process == pid && Some(member.tid) != survivor {
                self.remove_fd_member(slot);
            }
        }
        if let Some(tid) = survivor {
            let slot = task_slot(pid).unwrap();
            if tid != pid {
                let table = self.fd_groups.logical(tid, pid);
                self.swap_fd_storage(slot, table);
                self.fd_groups.members[task_slot(tid).unwrap()] = Member::default();
                self.fd_groups.register(pid, pid, slot);
            }
            self.processes[slot].descriptors.set_caller(pid);
            self.processes[slot].descriptors.close_on_exec(&mut self.files);
        }
    }
}
