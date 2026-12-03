//! Adapt authenticated POSIX requests to the range-lock table.

use crate::{
    archive::BlockDevice,
    descriptors::OpenFile,
    lock::{
        Flock, FLOCK_BYTES, F_GETLK, F_OFD_GETLK, F_OFD_SETLK, F_OFD_SETLKW,
        F_RDLCK, F_SETLK, F_SETLKW, F_UNLCK, F_WRLCK, LOCK_HEADER,
    },
    record_locks::{Owner, Range, Record, RecordLocks},
    Message, EAGAIN, EBADF, EDEADLK, EINVAL, EOVERFLOW, SEEK_CUR, SEEK_END, SEEK_SET,
};
use dcpu32_os_abi::task_slot;

use super::Server;

#[derive(Clone, Copy)]
pub(super) struct LockWait {
    pub file: OpenFile,
    pub request: Record,
}

impl<D: BlockDevice> Server<'_, D> {
    pub(super) fn begin_lock(&mut self, slot: usize, endpoint: usize, input: usize, output: usize) -> Option<Message> {
        let caller = self.transfers[endpoint].endpoint;
        let mut frame = [0; LOCK_HEADER + FLOCK_BYTES];
        let result = (|| {
            if input != frame.len() || output != frame.len() {
                return Err(EINVAL);
            }
            (self.copy_input)(caller, &mut frame)?;
            let fd = u32::from_le_bytes(frame[..4].try_into().unwrap());
            let command = u32::from_le_bytes(frame[4..LOCK_HEADER].try_into().unwrap());
            let args = Flock::decode(frame[LOCK_HEADER..].try_into().unwrap());
            let query = matches!(command, F_GETLK | F_OFD_GETLK);
            if !query && !matches!(command, F_SETLK | F_SETLKW | F_OFD_SETLK | F_OFD_SETLKW) {
                return Err(EINVAL);
            }
            let ofd = matches!(command, F_OFD_GETLK | F_OFD_SETLK | F_OFD_SETLKW);
            if !matches!(args.l_type, F_RDLCK | F_WRLCK | F_UNLCK)
                || query && args.l_type == F_UNLCK || ofd && args.l_pid != 0
            {
                return Err(EINVAL);
            }

            let OpenFile::Filesystem(index) = self.processes[slot].descriptors.get(fd)? else {
                return Err(EBADF);
            };
            let file = *self.files.file(index);
            if file.fifo.is_some() {
                return Err(EBADF);
            }
            let key = file.node.locking_file().ok_or(EBADF)?;
            if !query && (args.l_type == F_RDLCK && !file.can_read()
                || args.l_type == F_WRLCK && !file.can_write())
            {
                return Err(EBADF);
            }
            let base = match args.l_whence as u32 {
                SEEK_SET => 0,
                SEEK_CUR => i64::try_from(file.offset).map_err(|_| EOVERFLOW)?,
                SEEK_END => self.fs.stat(file.node)?.st_size,
                _ => return Err(EINVAL),
            };
            let range = Range::normalize(base, args.l_start, args.l_len)?;
            let owner = if ofd { Owner::Description(index) } else { Owner::Process(self.processes[slot].pid) };
            let request = Record { file: key, owner, range, kind: args.l_type };

            if query {
                let answer = self.files.locks.conflicts(request).next().map_or(
                    Flock { l_type: F_UNLCK, ..args }, Record::flock,
                );
                (self.copy_caller)(caller, &answer.encode())?;
                return Ok(Some(FLOCK_BYTES as u32));
            }
            match self.files.locks.set(request) {
                Err(EAGAIN) if matches!(command, F_SETLKW | F_OFD_SETLKW) => {
                    if self.deadlocked(slot, request) {
                        return Err(EDEADLK);
                    }
                    let file = OpenFile::Filesystem(index);
                    self.files.retain(file);
                    self.transfers[endpoint].lock_wait = Some(LockWait { file, request });
                    self.pending_io |= 1 << endpoint;
                    Ok(None)
                }
                result => result.map(|()| Some(0)),
            }
        })();
        match result {
            Ok(Some(count)) => Some([0, count, 0, 0]),
            Ok(None) => None,
            Err(errno) => Some([errno, 0, 0, 0]),
        }
    }

    pub fn has_interruptible_wait(&self, caller: u32) -> bool {
        self.has_pending_poll(caller) || task_slot(caller).is_some_and(|slot| {
            let transfer = &self.transfers[slot];
            (transfer.endpoint == caller && (transfer.stream_deadline.is_some() || transfer.lock_wait.is_some()
                || transfer.internet_accept.is_some_and(|wait| wait.expires.is_some())))
                || self.message_queues.as_ref().and_then(|queues| queues.waiting(slot))
                    .is_some_and(|(endpoint, _)| endpoint == caller)
                || self.processes[slot].pid == caller
                && (self.terminal_drainers & (1 << slot) != 0
                    || self.processes[slot].socket_deadline.is_some()
                    || matches!(self.processes[slot].socket_wait,
                        Some(super::SocketWait::Connect(index)) if self.files.timed_connect(index)))
        })
    }

    fn deadlocked(&self, slot: usize, request: Record) -> bool {
        let mut pending = self.process_blockers(request);
        let mut visited = 0;
        while pending != 0 {
            let blocked_by = pending.trailing_zeros() as usize;
            let bit = 1 << blocked_by;
            if blocked_by == slot {
                return true;
            }
            pending &= !bit;
            visited |= bit;
            let process = self.processes[blocked_by].pid;
            for transfer in self.transfers.iter().filter(|transfer| transfer.process == process) {
                if let Some(wait) = transfer.lock_wait {
                    pending |= self.process_blockers(wait.request) & !visited;
                }
            }
        }
        false
    }

    fn process_blockers(&self, request: Record) -> u32 {
        self.files.locks.conflicts(request).fold(0, |mask, conflict| {
            // An OFD lock may be released through any alias, so it does
            // not imply that progress depends on one particular process.
            let Owner::Process(pid) = conflict.owner else { return mask; };
            match task_slot(pid) {
                Some(slot) if self.processes[slot].pid == pid => mask | (1 << slot),
                _ => mask,
            }
        })
    }
}

pub(super) fn resume(
    locks: &mut RecordLocks, request: Record, acknowledge: impl FnOnce() -> Result<(), u32>,
) -> Option<Message> {
    let result = locks.updated(request).and_then(|updated| {
        // The kernel rejects output to an interrupted deferred call.
        // Its acknowledgement makes granting the range safe to commit.
        acknowledge()?;
        *locks = updated;
        Ok(())
    });
    match result {
        Ok(()) => Some([0; 4]),
        Err(EAGAIN) => None,
        Err(errno) => Some([errno, 0, 0, 0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record_locks::LockFile;

    #[test]
    fn cancelled_reply_never_commits_the_range() {
        let mut locks = RecordLocks::new();
        let request = Record {
            file: LockFile { namespace: 1, inode: 2 },
            owner: Owner::Process(1),
            range: Range::normalize(0, 3, 4).unwrap(),
            kind: F_WRLCK,
        };
        assert_eq!(resume(&mut locks, request, || Err(EAGAIN)), None);
        assert!(locks.is_empty());
        assert_eq!(resume(&mut locks, request, || Ok(())), Some([0; 4]));
        assert!(!locks.is_empty());
    }

    #[test]
    fn exec_releases_process_locks_but_keeps_an_open_alias_lock() {
        use crate::{
            descriptors::{Descriptors, OpenFiles}, filesystem::{Node, OpenTarget}, tmpfs::TmpNode,
            O_CLOEXEC, O_RDWR,
        };

        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        descriptors.bind_console(0);
        let fd = descriptors.open(O_RDWR | O_CLOEXEC, &mut files, |_| {
            Ok(OpenTarget::File(Node::Tmp(TmpNode(0))))
        }).unwrap().fd;
        let alias = descriptors.dup(fd, &mut files).unwrap();
        let OpenFile::Filesystem(index) = descriptors.get(fd).unwrap() else { panic!("expected file") };
        let file = files.file(index).node.locking_file().unwrap();
        let owned = Record { file, owner: Owner::Process(1), range: Range::normalize(0, 0, 1).unwrap(), kind: F_WRLCK };
        let shared = Record { owner: Owner::Description(index), range: Range::normalize(0, 1, 1).unwrap(), ..owned };
        files.locks.set(owned).unwrap();
        files.locks.set(shared).unwrap();
        descriptors.close_on_exec(&mut files);

        assert!(matches!(descriptors.get(fd), Err(EBADF)));
        assert!(matches!(descriptors.get(alias), Ok(OpenFile::Filesystem(_))));
        let examiner = Record { owner: Owner::Process(2), ..owned };
        assert!(files.locks.conflicts(examiner).next().is_none());
        assert!(files.locks.conflicts(Record { range: shared.range, ..examiner }).next().is_some());
        descriptors.close(alias, &mut files).unwrap();
        assert!(files.locks.is_empty());
    }
}
