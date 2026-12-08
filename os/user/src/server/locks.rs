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
        self.rings.waiting(caller) || self.linux.waiting(caller) || self.has_pending_poll(caller) || task_slot(caller).is_some_and(|slot| {
            let transfer = &self.transfers[slot];
            (transfer.endpoint == caller && (transfer.stream_deadline.is_some() || transfer.file_wait.is_some() || transfer.lock_wait.is_some()
                || self.terminal_drainers & (1 << slot) != 0
                || transfer.internet_wait.is_some_and(|wait| wait.expires.is_some())
                || matches!(transfer.socket_wait,
                    Some(super::SocketWait::Connect(index)) if self.files.timed_connect(index))))
                || self.message_queues.as_ref().and_then(|queues| queues.waiting(slot))
                    .is_some_and(|(endpoint, _)| endpoint == caller)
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

    fn process_blockers(&self, request: Record) -> dcpu32_os_abi::process::TaskMask {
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
    fn deferred_record_lock_waits_for_budget_and_acknowledgement() {
        use crate::protocol::{FILE_LOCK, FORK, OPEN_BEGIN, OPEN_CHUNK};
        use crate::{O_CREAT, O_RDWR};
        use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};

        static FD: AtomicU32 = AtomicU32::new(0);
        static UNLOCK: AtomicBool = AtomicBool::new(false);
        static ADMITTED: AtomicBool = AtomicBool::new(false);
        static INTERRUPTED: AtomicBool = AtomicBool::new(false);
        static SELECTIONS: AtomicU32 = AtomicU32::new(0);
        static RELEASES: AtomicU32 = AtomicU32::new(0);
        static ACKS: AtomicU32 = AtomicU32::new(0);
        let mut ram = [0; crate::tmpfs::FILE_BYTES];
        let mut server = Server::with_disk(crate::archive::NoDisk, |_, _| Ok(3))
            .with_tmpfs(&mut ram)
            .with_input_copy(|pid, input| {
                let (command, kind) = match pid {
                    1 if UNLOCK.load(Relaxed) => (F_SETLK, F_UNLCK),
                    1 => (F_SETLK, F_WRLCK),
                    3 => (F_SETLKW, F_WRLCK),
                    _ => unreachable!(),
                };
                let request = Flock {
                    l_type: kind, l_whence: SEEK_SET as i16, l_start: 2, l_len: 4, l_pid: 0,
                };
                input[..4].copy_from_slice(&FD.load(Relaxed).to_le_bytes());
                input[4..LOCK_HEADER].copy_from_slice(&command.to_le_bytes());
                input[LOCK_HEADER..].copy_from_slice(&request.encode());
                Ok(())
            })
            .with_buffer_copy(|pid, bytes| {
                assert_eq!((pid, bytes), (3, &[0][..]));
                ACKS.fetch_add(1, Relaxed);
                if INTERRUPTED.load(Relaxed) { Err(EAGAIN) } else { Ok(()) }
            })
            .with_deferred_cpu_client(|pid| {
                if pid == 0 {
                    RELEASES.fetch_add(1, Relaxed);
                    return true;
                }
                assert_eq!(pid, 3);
                SELECTIONS.fetch_add(1, Relaxed);
                ADMITTED.load(Relaxed)
            });
        let call = |server: &mut Server<'_, crate::archive::NoDisk>, pid, request| {
            server.request(pid, request, |_| unreachable!(), |_| unreachable!())
        };
        let open = [OPEN_BEGIN | 6 << 16, O_CREAT | O_RDWR, 0o600, 0];
        let path = [OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"), u32::from_le_bytes(*b"/l\0\0")];
        assert_eq!(call(&mut server, 1, open), Some([0; 4]));
        let Some([0, fd, 0, 0]) = call(&mut server, 1, path) else { panic!("unable to open /tmp/l") };
        FD.store(fd, Relaxed);
        let size = (LOCK_HEADER + FLOCK_BYTES) as u32;
        let request = [FILE_LOCK, size, 0, size];
        assert_eq!(call(&mut server, 1, request), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        assert_eq!(call(&mut server, 3, request), None);

        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 0);
        UNLOCK.store(true, Relaxed);
        assert_eq!(call(&mut server, 1, request), Some([0; 4]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTIONS.load(Relaxed), 1);
        assert_eq!(ACKS.load(Relaxed), 0);
        assert!(server.files.locks.is_empty());

        ADMITTED.store(true, Relaxed);
        INTERRUPTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(RELEASES.load(Relaxed), 1);
        assert_eq!(ACKS.load(Relaxed), 1);
        assert!(server.files.locks.is_empty());

        INTERRUPTED.store(false, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [0; 4])));
        assert_eq!(ACKS.load(Relaxed), 2);
        assert!(!server.files.locks.is_empty());
    }

    #[test]
    fn exec_releases_process_locks_but_keeps_an_open_alias_lock() {
        use crate::{
            descriptors::{Descriptors, OpenFiles}, filesystem::{Node, OpenTarget}, tmpfs::TmpNode,
            O_CLOEXEC, O_RDWR,
        };

        let mut files = OpenFiles::new();
        let mut descriptors = Descriptors::new();
        descriptors.bind_console(0, &mut files);
        let fd = descriptors.open(O_RDWR | O_CLOEXEC, &mut files, |_, _| {
            Ok(OpenTarget::File(Node::temporary(TmpNode(0))))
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
