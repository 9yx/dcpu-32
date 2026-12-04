use super::*;
use crate::filesystem::proc_links::Target;

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn capture_proc_links(&mut self, caller: u32, viewer: u32) {
        let Some(v) = task_slot(viewer) else { return };
        self.fs.proc_links.current = true;
        let creds = self.processes[v].credentials;
        for (i, member) in self.fd_groups.members.iter().enumerate() {
            let row = &mut self.fs.proc_links.rows[i];
            row.tid = 0;
            if member.tid == 0 {
                continue;
            }
            let Some(p) = task_slot(member.process) else {
                continue;
            };
            let proc = &self.processes[p];
            if !proc.alive || proc.pid != member.process {
                continue;
            }
            let tid = if member.tid == viewer {
                caller
            } else {
                member.tid
            };
            let storage = self.fd_groups.storage(tid, member.process);
            row.tid = member.tid;
            row.allowed = member.process == viewer
                || creds.privileged()
                || (proc
                    .credentials
                    .user
                    .values()
                    .iter()
                    .all(|&id| id == creds.user.effective)
                    && proc
                        .credentials
                        .group
                        .values()
                        .iter()
                        .all(|&id| id == creds.group.effective));
            row.mask = 0;
            row.exe = proc.image.map_or(Target::Missing, Target::file);
            for (fd, entry) in row.fds.iter_mut().enumerate() {
                *entry = match self.processes[storage].descriptors.get(fd as u32) {
                    Err(_) => Target::Missing,
                    Ok(file) => {
                        row.mask |= 1 << fd;
                        match file {
                            OpenFile::Console(..) => Target::Console,
                            OpenFile::Pipe(i, _) => Target::Pipe(i),
                            OpenFile::Socket(i) => Target::Socket(i),
                            OpenFile::Filesystem(i) => {
                                let f = self.files.file_ref(i);
                                if let Some(fifo)=f.fifo.filter(|_|matches!(f.node,Node::Remote(stat,None) if stat.st_mode & S_IFMT==S_IFIFO)){Target::Pipe(fifo.queue)}
                            else if let Some(id)=f.linux {Target::Anonymous(self.linux.proc_name(id))}
                            else{Target::file(f.node)}
                            }
                        }
                    }
                };
            }
        }
    }
}
