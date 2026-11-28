use crate::{
    archive::{Archive, BlockDevice, NoDisk},
    descriptors::{Descriptors, OpenFile, OpenFiles},
    exec::ExecTransfer,
    pathname::Pathname,
    protocol::*,
    terminal::Terminal,
    termios::{Termios, TCSADRAIN, TCSAFLUSH, TCSANOW},
    EBADF, EINVAL, ENOTTY, EOVERFLOW, ESPIPE, SEEK_CUR, SEEK_END, SEEK_SET,
};
use dcpu32_os_abi::{task_slot, MAX_TASKS, SERVER_SLOT};

const ENOSYS: u32 = 38;

struct ProcessFiles {
    pid: u32,
    descriptors: Descriptors,
    pathname: Pathname,
    exec: ExecTransfer,
}

impl ProcessFiles {
    const fn new() -> Self {
        Self {
            pid: 0,
            descriptors: Descriptors::new(),
            pathname: Pathname::new(),
            exec: ExecTransfer::new(),
        }
    }
}

/// The kernel authenticates the caller. Descriptors and incomplete pathname
/// requests belong to that process. Terminal attributes belong to the device.
pub struct Server<'a, D: BlockDevice = NoDisk> {
    processes: [ProcessFiles; MAX_TASKS],
    files: OpenFiles,
    fork_caller: fn(u32) -> Result<u32, u32>,
    exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
    image: &'a mut [u8],
    terminal: Terminal,
    archive: Archive<D>,
}

impl Server<'static, NoDisk> {
    pub const fn new() -> Self {
        Self::with_disk(NoDisk, |_| Err(ENOSYS))
    }
}

impl<'a, D: BlockDevice> Server<'a, D> {
    pub const fn with_disk(disk: D, fork_caller: fn(u32) -> Result<u32, u32>) -> Self {
        Self::with_process_ops(disk, fork_caller, |_, _, _| Err(ENOSYS), &mut [])
    }

    pub const fn with_process_ops(
        disk: D,
        fork_caller: fn(u32) -> Result<u32, u32>,
        exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
        image: &'a mut [u8],
    ) -> Self {
        Self {
            exec_caller,
            image,
            processes: [const { ProcessFiles::new() }; MAX_TASKS],
            files: OpenFiles::new(),
            fork_caller,
            terminal: Terminal::new(),
            archive: Archive::new(disk),
        }
    }

    /// The UART adapter supplies the byte operations. The receive port blocks
    /// on the first byte and polls for additional bytes in the same read.
    pub fn dispatch(
        &mut self,
        caller: u32,
        request: Message,
        put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        let Some(slot) = task_slot(caller).filter(|&slot| slot != SERVER_SLOT) else {
            return [EINVAL, 0, 0, 0];
        };
        let process = &mut self.processes[slot];
        // Boot tasks have the first PID in their slot; later generations can
        // only enter service after fork has installed their inherited table.
        if process.pid == 0 && caller == slot as u32 + 1 {
            process.pid = caller;
        }
        if process.pid != caller {
            return [EINVAL, 0, 0, 0];
        }
        if request[0] == FORK {
            return match self.fork(slot, caller) {
                Ok(child) => [0, child, 0, 0],
                Err(errno) => [errno, 0, 0, 0],
            };
        }
        let mut request_context = Request {
            files: &mut self.files,
            descriptors: &mut process.descriptors,
            pathname: &mut process.pathname,
            exec: &mut process.exec,
            exec_caller: self.exec_caller,
            image: self.image,
            terminal: &mut self.terminal,
            archive: &mut self.archive,
        };
        request_context.dispatch(caller, request, put, get)
    }

    fn fork(&mut self, parent: usize, caller: u32) -> Result<u32, u32> {
        let child = (self.fork_caller)(caller)?;
        let slot = task_slot(child).ok_or(EINVAL)?;
        if slot == SERVER_SLOT || slot == parent || child <= self.processes[slot].pid {
            return Err(EINVAL);
        }
        let descriptors = self.processes[parent].descriptors.inherited(&mut self.files);
        let old = &mut self.processes[slot];
        old.descriptors.close_all(&mut self.files);
        old.pid = child;
        old.descriptors = descriptors;
        old.pathname = Pathname::new();
        old.exec.reset();
        Ok(child)
    }
}

/// A request can modify only its caller's file table and shared devices.
struct Request<'a, D: BlockDevice> {
    files: &'a mut OpenFiles,
    descriptors: &'a mut Descriptors,
    pathname: &'a mut Pathname,
    exec: &'a mut ExecTransfer,
    exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
    image: &'a mut [u8],
    terminal: &'a mut Terminal,
    archive: &'a mut Archive<D>,
}

impl<D: BlockDevice> Request<'_, D> {
    fn dispatch(
        &mut self,
        caller: u32,
        request: Message,
        mut put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        let [header, fd, lo, hi] = request;
        let count = (header >> 16) as usize;
        let result = match header & 0xffff {
            WRITE => self.descriptors.get(fd).and_then(|file| {
                if count > INLINE {
                    return Err(EINVAL);
                }
                match file {
                    OpenFile::ConsoleOutput => {
                        let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                        for i in 0..count {
                            put(bytes[i / 4][i % 4]);
                        }
                    }
                    OpenFile::ConsoleInput | OpenFile::Regular(_) => return Err(EBADF),
                }
                Ok(count as u32)
            }),
            GETPID => Ok(caller),
            CLOSE => self.descriptors.close(fd, self.files),
            DUP => self.descriptors.dup(fd, self.files),
            DUP2 => self.descriptors.dup2(fd, lo, self.files),
            READ => return self.read(fd, count, put, get),
            OPEN_BEGIN => {
                self.exec.reset();
                self.pathname.begin(count, fd)
            }
            EXEC_BEGIN => {
                self.exec.reset();
                self.pathname.begin(count, crate::O_RDONLY)
                    .and_then(|_| self.exec.begin(fd as usize))
                    .map(|_| 0)
            }
            op @ (OPEN_CHUNK | EXEC_PATH | EXEC_ARGS) => {
                let mut bytes = [0; INLINE];
                bytes[..4].copy_from_slice(&lo.to_le_bytes());
                bytes[4..].copy_from_slice(&hi.to_le_bytes());
                if count == 0 || count > INLINE {
                    Err(EINVAL)
                } else {
                    self.chunk(caller, op, fd as usize, &bytes[..count])
                }
            }
            LSEEK => {
                let offset = (u64::from(lo) | (u64::from(hi) << 32)) as i64;
                return match self.seek(fd, offset, count as u32) {
                    Ok(offset) => [0, offset as u32, (offset >> 32) as u32, 0],
                    Err(errno) => [errno, 0, 0, 0],
                };
            }
            TCGETATTR => {
                if let Err(errno) = self.check_terminal(fd) {
                    return [errno, 0, 0, 0];
                }
                let (flags, chars) = self.terminal.attrs.encode();
                return [0, flags, chars, 0];
            }
            TCSETATTR => self.set_attrs(fd, count as u32, lo, hi, get),
            _ => Err(ENOSYS),
        };
        if result.is_err() && matches!(header & 0xffff, EXEC_BEGIN | EXEC_PATH | EXEC_ARGS | OPEN_CHUNK) {
            self.exec.reset();
            *self.pathname = Pathname::new();
        }
        match result {
            Ok(value) => [0, value, 0, 0],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn chunk(&mut self, caller: u32, op: u32, offset: usize, bytes: &[u8]) -> Result<u32, u32> {
        if (op != OPEN_CHUNK) != self.exec.active() {
            return Err(EINVAL);
        }
        if op == EXEC_ARGS {
            let prepared = self.exec.append(offset, bytes, self.archive, self.image, |elf, args| {
                (self.exec_caller)(caller, elf, args)
            })?;
            if prepared {
                self.descriptors.close_on_exec(self.files);
                self.exec.reset();
            }
            return Ok(0);
        }
        match self.pathname.append(offset, bytes, self.archive)? {
            Some(file) if op == EXEC_PATH => self.exec.set_file(file).map(|_| 0),
            Some(file) => self.descriptors.open(file, self.pathname.cloexec, self.files),
            None => Ok(0),
        }
    }

    fn read(
        &mut self,
        fd: u32,
        count: usize,
        put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        if count > INLINE {
            return [EINVAL, 0, 0, 0];
        }
        let mut bytes = [0; INLINE];
        let output = &mut bytes[..count];
        let result = self.descriptors.get(fd).and_then(|file| match file {
            OpenFile::ConsoleInput => self.terminal.read(output, put, get).map(|count| count as u32),
            OpenFile::ConsoleOutput => Err(EBADF),
            OpenFile::Regular(index) => {
                let regular = self.files.regular(index);
                let read = self.archive.read(regular.file, regular.offset, output)?;
                regular.offset += read as u64;
                Ok(read as u32 | READ_REGULAR)
            }
        });
        match result {
            Ok(count) => [
                0,
                count,
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
                u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            ],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn seek(&mut self, fd: u32, offset: i64, whence: u32) -> Result<i64, u32> {
        let OpenFile::Regular(index) = self.descriptors.get(fd)? else {
            return Err(ESPIPE);
        };
        let file = self.files.regular(index);
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => file.offset,
            SEEK_END => file.file.size,
            _ => return Err(EINVAL),
        };
        let base = i64::try_from(base).map_err(|_| EOVERFLOW)?;
        let next = base.checked_add(offset).ok_or(EOVERFLOW)?;
        if next < 0 {
            return Err(EINVAL);
        }
        file.offset = next as u64;
        Ok(next)
    }

    fn check_terminal(&self, fd: u32) -> Result<(), u32> {
        match self.descriptors.get(fd)? {
            OpenFile::Regular(_) => Err(ENOTTY),
            _ => Ok(()),
        }
    }

    fn set_attrs(
        &mut self,
        fd: u32,
        action: u32,
        flags: u32,
        chars: u32,
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Result<u32, u32> {
        self.check_terminal(fd)?;
        match action {
            TCSANOW | TCSADRAIN => (),
            TCSAFLUSH => {
                while get(false)?.is_some() {}
                self.terminal.discard();
            }
            _ => return Err(EINVAL),
        }
        self.terminal.attrs = Termios::decode(flags, chars);
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EMFILE;

    #[test]
    fn interleaved_path_requests_and_descriptors_are_process_local() {
        let mut server = Server::new();
        let mut call = |pid, message| server.dispatch(pid, message, |_| panic!(), |_| panic!());
        let begin = [OPEN_BEGIN | 2 << 16, 0, 0, 0];
        let first = [OPEN_CHUNK | 1 << 16, 0, u32::from(b'a'), 0];
        let last = [OPEN_CHUNK | 1 << 16, 1, u32::from(b'b'), 0];
        assert_eq!(call(1, begin), [0; 4]);
        assert_eq!(call(1, first), [0; 4]);
        assert_eq!(call(3, begin), [0; 4]);
        assert_eq!(call(3, first), [0; 4]);
        assert_eq!(call(1, last)[0], crate::ENOENT);
        assert_eq!(call(3, last)[0], crate::ENOENT);
        for pid in [1, 3] {
            assert_eq!(call(pid, [CLOSE, 1, 0, 0]), [0; 4]);
            assert_eq!(call(pid, [DUP, 2, 0, 0]), [0, 1, 0, 0]);
        }
    }

    #[test]
    fn flush_discards_both_the_pending_line_and_unread_device_bytes() {
        let mut server = Server::new();
        let mut line = b"ok\n".iter().copied();
        let reply = server.dispatch(1, [READ | 1 << 16, 0, 0, 0], |_| {}, |_| Ok(line.next()));
        assert_eq!(reply, [0, 1, u32::from(b'o'), 0]);

        let mut queued = [0xff].into_iter();
        let (_, chars) = Termios::INITIAL.encode();
        let reply = server.dispatch(
            1,
            [TCSETATTR | TCSAFLUSH << 16, 0, 0x8000_0000, chars],
            |_| panic!(),
            |block| {
                assert!(!block);
                Ok(queued.next())
            },
        );
        assert_eq!(reply, [0; 4]);
        assert_eq!(
            server.dispatch(1, [TCGETATTR, 2, 0, 0], |_| panic!(), |_| panic!()),
            [0, 0, chars, 0]
        );
        let reply = server.dispatch(1, [READ | 1 << 16, 0, 0, 0], |_| panic!(), |block| {
            assert!(block);
            Ok(Some(b'X'))
        });
        assert_eq!(reply, [0, 1, u32::from(b'X'), 0]);
    }

    #[test]
    fn server_checks_length_and_returns_authenticated_pid() {
        let mut server = Server::new();
        let invalid = server.dispatch(7, [WRITE | 9 << 16, 1, 0, 0], |_| panic!(), |_| panic!());
        assert_eq!(invalid[0], EINVAL);
        assert_eq!(
            server.dispatch(7, [GETPID, 99, 0, 0], |_| panic!(), |_| panic!()),
            [0, 7, 0, 0]
        );
    }

    #[test]
    fn descriptor_limit_and_lowest_free_slot() {
        let mut server = Server::new();
        let mut call = |op, fd, target| {
            server.dispatch(1, [op, fd, target, 0], |_| panic!(), |_| panic!())
        };
        for fd in 3..32 {
            assert_eq!(call(DUP, 2, 0), [0, fd, 0, 0]);
        }
        assert_eq!(call(DUP, 2, 0), [EMFILE, 0, 0, 0]);
        assert_eq!(call(DUP, u32::MAX, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(CLOSE, 8, 0), [0; 4]);
        assert_eq!(call(DUP, 2, 0), [0, 8, 0, 0]);
    }

    #[test]
    fn dup2_checks_both_descriptors_and_only_replaces_a_valid_target_request() {
        let mut server = Server::new();
        let mut call = |op, fd, target| {
            server.dispatch(1, [op, fd, target, 0], |_| panic!(), |_| panic!())
        };
        assert_eq!(call(DUP2, 2, 2), [0, 2, 0, 0]);
        assert_eq!(call(DUP2, 1, 2), [0, 2, 0, 0]);
        assert_eq!(call(DUP2, 1, 32), [EBADF, 0, 0, 0]);
        assert_eq!(call(DUP2, u32::MAX, 2), [EBADF, 0, 0, 0]);
        assert_eq!(call(CLOSE, 1, 0), [0; 4]);
        assert_eq!(call(CLOSE, 1, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(WRITE, 1, 0), [EBADF, 0, 0, 0]);
        assert_eq!(call(WRITE, 2, 0), [0; 4]);
    }

    #[test]
    fn read_blocks_only_for_the_first_byte_and_honors_descriptor_mode() {
        let mut server = Server::new();
        let mut read = |size: u32, fd| {
            server.dispatch(1, [READ | (size << 16), fd, 0, 0], |_| panic!(), |_| panic!())
        };
        assert_eq!(read(0u32, 0), [0; 4]);
        assert_eq!(read(1, 1), [EBADF, 0, 0, 0]);
        server.terminal.attrs.c_lflag = 0;
        server.terminal.attrs.c_iflag = 0;
        let mut input = [(true, Some(0xff)), (false, Some(0)), (false, None)].into_iter();
        let reply = server.dispatch(1, [READ | 8 << 16, 0, 0, 0], |_| panic!(), |block| {
            let (expected, byte) = input.next().unwrap();
            assert_eq!(block, expected);
            Ok(byte)
        });
        assert_eq!(reply, [0, 2, 0xff, 0]);
        assert!(input.next().is_none());
    }
}
