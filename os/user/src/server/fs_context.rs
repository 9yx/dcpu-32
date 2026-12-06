//! Working directory and creation mask are one shared Linux FS context.
use super::*;

impl<D: BlockDevice> Server<'_, D> {
    fn swap_fs(&mut self, a: usize, b: usize) {
        if a != b {
            let [a, b] = self.processes.get_disjoint_mut([a, b]).unwrap();
            core::mem::swap(&mut a.cwd, &mut b.cwd);
            core::mem::swap(&mut a.credentials.mask, &mut b.credentials.mask);
        }
    }
    pub(super) fn activate_fs(&mut self, tid: u32, pid: u32) {
        let (Some(t), Some(p)) = (task_slot(tid), task_slot(pid)) else {
            return;
        };
        if self.fs_groups.members[t].tid != tid {
            self.fs_groups.register(tid, pid, p);
        }
        let table = self.fs_groups.logical(tid, pid);
        if table != p {
            self.swap_fs(p, table);
            self.fs_groups.swapped = Some((p, table));
        }
    }
    pub(super) fn restore_fs(&mut self) {
        if let Some((a, b)) = self.fs_groups.swapped.take() {
            self.swap_fs(a, b);
        }
    }
    pub(super) fn start_fs_member(&mut self, parent: u32, child: u32, pid: u32) {
        let table = self.fs_groups.logical(parent, pid);
        self.fs_groups.register(parent, pid, table);
        self.fs_groups.register(child, pid, table);
    }
    pub(super) fn require_private_fs(&self, tid: u32, pid: u32) -> Result<(), u32> {
        let table = self.fs_groups.logical(tid, pid);
        if self.fs_groups.members.iter().any(|member|
            member.tid != 0 && member.tid != tid && member.table == table
        ) {
            return Err(EINVAL);
        }
        Ok(())
    }

    pub(super) fn unshare_fs(&mut self, tid: u32, pid: u32) {
        self.restore_fs();
        let slot = task_slot(tid).unwrap();
        let table = self.fs_groups.logical(tid, pid);
        if let Some(peer) = self
            .fs_groups
            .members
            .iter()
            .position(|m| m.tid != 0 && m.tid != tid && m.table == table)
        {
            let cwd = self.processes[table].cwd;
            if let Some(handle) = cwd.remote() {
                self.fs.retain_cwd(handle);
            }
            let mask = self.processes[table].credentials.mask;
            if table == slot {
                self.swap_fs(slot, peer);
                for m in &mut self.fs_groups.members {
                    if m.tid != 0 && m.table == table {
                        m.table = peer;
                    }
                }
            }
            self.processes[slot].cwd = cwd;
            self.processes[slot].credentials.mask = mask;
            self.fs_groups.register(tid, pid, slot);
        }
        self.activate_fs(tid, pid);
    }
    fn release_fs(&mut self, slot: usize) {
        let cwd = core::mem::replace(&mut self.processes[slot].cwd, WorkingDirectory::ROOT);
        if let Some(handle) = cwd.remote() {
            self.fs.release_remote(handle);
        }
    }
    pub(super) fn exit_fs_member(&mut self, tid: u32, pid: u32) {
        let Some(slot) = task_slot(tid) else {
            return;
        };
        let member = self.fs_groups.members[slot];
        if member.tid != tid
            || member.process != pid
            || !self
                .fs_groups
                .members
                .iter()
                .any(|m| m.process == pid && m.tid != tid)
        {
            return;
        }
        self.remove_fs_member(slot);
    }
    fn remove_fs_member(&mut self, slot:usize) {
        let member=core::mem::take(&mut self.fs_groups.members[slot]);
        if member.table!=slot {return;}
        if let Some(peer)=self.fs_groups.members.iter().position(|m|m.tid!=0 && m.table==slot){
            self.swap_fs(slot,peer);
            for m in &mut self.fs_groups.members {if m.tid!=0 && m.table==slot {m.table=peer;}}
        }else{self.release_fs(slot);}
    }
    pub(super) fn reset_fs_members(&mut self, pid: u32, survivor: Option<u32>) {
        let worker = survivor.filter(|&tid| tid != pid);
        if let Some(tid) = worker {
            self.unshare_fs(tid, pid);
            self.restore_fs();
        }
        for slot in 0..MAX_TASKS {
            let member = self.fs_groups.members[slot];
            if member.process == pid && Some(member.tid) != survivor {
                self.remove_fs_member(slot);
            }
        }
        if let Some(tid) = worker {
            let slot = task_slot(pid).unwrap();
            let table = self.fs_groups.logical(tid, pid);
            self.swap_fs(slot, table);
            self.fs_groups.members[task_slot(tid).unwrap()] = Default::default();
            self.fs_groups.register(pid, pid, slot);
        }
    }
}
