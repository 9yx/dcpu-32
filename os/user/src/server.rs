use crate::{
    archive::{BlockDevice, NoDisk},
    config::{path_value, validate_path_variable, PathObject, PATH_CONF_UNAVAILABLE, PC_SYNC_IO},
    credentials::{Credentials, FileAccess, EXECUTE},
    descriptors::{Descriptors, FifoOpenWait, FileDescription, OpenFile, OpenFiles},
    dirent::{self, DIRENT_BYTES, DT_FORCE_TYPE, DT_UNKNOWN, LEGACY_DIRENT_BYTES},
    exec::{ExecStaging, ExecTransfer},
    filesystem::{FileSystem, Node, RemoteObject, SpecialFile},
    pathname::{self, AbsolutePath, FinalLink, Pathname, SearchBase, WorkingDirectory},
    pipe::End,
    pty::PtyControl,
    socket::{socket_type, SocketKind, UnixAddress, ADDRESS_BYTES, DATAGRAM_METADATA_MAX, DATAGRAM_PREFIX,
        MSG_NOSIGNAL, SCM_MAX_FD, SOCKET_FLAGS},
    protocol::*,
    resource::{FileSizeLimit, Rlimit, RLIMIT_FSIZE, RLIMIT_NOFILE},
    stat::{Stat, TimeUpdate, Timespec, STAT_BYTES, S_IFCHR, S_IFIFO, S_IFMT, S_IFSOCK},
    terminal::Terminal,
    termios::{
        TerminalOutputLine, Termios, WinSize, FLOW_FLAGS, READ_CONTROLS_PRESENT, TCIFLUSH, TCIOFF, TCIOFLUSH,
        TCION, TCOFLUSH, TCOOFF, TCOON, TCSADRAIN, TCSAFLUSH,
        TCSANOW, TOSTOP,
    },
    AT_EACCESS, AT_FDCWD, AT_REMOVEDIR, AT_SYMLINK_FOLLOW, AT_SYMLINK_NOFOLLOW, EACCES, EBADF, EINVAL,
    EIO, ENAMETOOLONG, ENOENT, ENOSYS, ENOTDIR, ENOTTY, ENXIO, EOVERFLOW, EPERM, ERANGE, ESPIPE,
    F_SETFL, NGROUPS_MAX, O_ACCMODE, O_APPEND, O_CLOEXEC, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, O_RSYNC, O_SEARCH, O_TRUNC,
    R_OK, SEEK_CUR, SEEK_DATA, SEEK_END, SEEK_HOLE, SEEK_SET,
    W_OK, X_OK,
};
use crate::tmpfs::TmpPins;
use dcpu32_os_abi::{task_slot, MAX_TASKS, SERVER_SLOT};
use dcpu32_os_abi::process::TaskMask;
#[cfg(test)]
use dcpu32_os_abi::signal::RESTART_DEFERRED;
use dcpu32_os_abi::signal::{SIGPIPE, SIGTTIN, SIGTTOU, SIGWINCH, SIGXFSZ};
pub use crate::filesystem::{ArchivePort, LookupMetadata, RemoteHandle};

mod ipc_snapshot;
mod linux_fd;
mod io_uring;
mod uts;
mod fs_context;
mod file_transfer;
mod route_socket;
mod memfd;
mod proc_links;
mod fd_groups;
mod file_usage;
mod locks;
mod message_queues;
pub use message_queues::MessageQueueService;
mod semaphore_sets;
pub use semaphore_sets::SemaphoreSetService;
mod shared_memory;
pub use shared_memory::SharedMemoryService;
mod named_queues;
pub use named_queues::{NamedQueueService, QueueSignal};
mod file_mapping;
mod named_semaphores;
mod network;
pub use network::{InternetSocket, MulticastGroup, NetworkPort};
pub(crate) use network::STREAM_BYTES;
mod pipe_io;
mod poll;
mod terminal_io;
use poll::PollRequest;
use pipe_io::{PipeRequest, PipeState};
use terminal_io::{check_pty_change, discard_terminal_input, OutputWait, TerminalAttrs, TerminalDrain, TerminalRead, TerminalWrite};


/// Whether a reply should deliver SIGPIPE to its caller.
pub fn signals_broken_pipe(words: Message) -> bool {
    words[0] == crate::EPIPE && words[2] != NO_SIGPIPE
}

/// A signal generated as a result of a POSIX service request.
pub fn signal_for_reply(words: Message) -> Option<i32> {
    if signals_broken_pipe(words) {
        Some(SIGPIPE)
    } else if words[0] == crate::EFBIG && words[2] == FILE_SIZE_SIGNAL {
        Some(SIGXFSZ)
    } else {
        None
    }
}

#[derive(Clone, Copy)]
enum SocketWait {
    Accept(usize, AcceptRequest),
    Connect(usize),
}

impl SocketWait {
    fn file(self) -> OpenFile {
        match self {
            Self::Accept(index, _) | Self::Connect(index) => OpenFile::Socket(index),
        }
    }
}

#[derive(Clone, Copy)]
struct AcceptRequest {
    size: usize,
    flags: u32,
}

#[derive(Clone, Copy)]
struct ProcessTrace {
    slot: usize,
    program_id: u32,
    uid: u32,
    gid: u32,
}

struct ProcessFiles {
    trace: Option<ProcessTrace>,
    image:Option<Node>,
    pid: u32,
    alive: bool,
    descriptors: Descriptors,
    file_size: Rlimit,
    cwd: WorkingDirectory,
    credentials: Credentials,
}

impl ProcessFiles {
    const fn new() -> Self {
        Self {
            trace: None,
            image:None,
            pid: 0,
            alive: false,
            descriptors: Descriptors::new(),
            file_size: Rlimit::UNLIMITED,
            cwd: WorkingDirectory::ROOT,
            credentials: Credentials::BOOT,
        }
    }
}

#[derive(Clone, Copy)]
enum InternetOperation {
    Accept(AcceptRequest),
    Connect,
    Stream(network::StreamRequest),
    Datagram(network::DatagramRequest),
}

impl InternetOperation {
    fn readiness_mask(self) -> Option<i16> {
        use crate::poll::{POLLERR, POLLHUP, POLLOUT, READ_EVENTS};
        let events = match self {
            Self::Accept(_) | Self::Stream(network::StreamRequest::Receive { .. })
            | Self::Datagram(network::DatagramRequest::Receive { .. }) => READ_EVENTS,
            Self::Stream(network::StreamRequest::Send { .. }) => POLLOUT,
            Self::Connect | Self::Datagram(network::DatagramRequest::Send { .. }) => return None,
        };
        Some(events | POLLERR | POLLHUP)
    }

    fn pending_errno(self) -> u32 {
        match self {
            Self::Accept(_) | Self::Stream(_) | Self::Datagram(_) => crate::EAGAIN,
            Self::Connect => crate::EINPROGRESS,
        }
    }
}

#[derive(Clone, Copy)]
struct InternetWait {
    file: OpenFile,
    handle: u8,
    operation: InternetOperation,
    retry_at: u64,
    expires: Option<u64>,
}

const INTERNET_POLL_US: u64 = 1000;

struct TaskTransfer {
    endpoint: u32,
    process: u32,
    pathname: Pathname,
    exec: ExecTransfer,
    fifo_wait: Option<FifoOpenWait>,
    file_wait: Option<file_transfer::Pending>,
    lock_wait: Option<locks::LockWait>,
    pipe: PipeState,
    stream_deadline: Option<u64>,
    internet_wait: Option<InternetWait>,
    socket_wait: Option<SocketWait>,
    terminal_write: Option<TerminalWrite>,
    terminal_drain: Option<TerminalDrain>,
}

impl TaskTransfer {
    const fn new() -> Self {
        Self {
            endpoint: 0, process: 0, pathname: Pathname::new(), exec: ExecTransfer::new(),
            fifo_wait: None, file_wait: None, lock_wait: None, pipe: PipeState::new(), stream_deadline: None, internet_wait: None, socket_wait: None, terminal_write: None,
            terminal_drain: None,
        }
    }

    fn reset<D: BlockDevice>(&mut self, fs: &mut FileSystem<'_, D>, files: &mut OpenFiles) {
        self.endpoint = 0;
        self.process = 0;
        self.pathname = Pathname::new();
        self.exec.reset(fs);
        self.pipe.reset(files);
        self.stream_deadline = None;
        self.clear_internet_wait(files);
        self.clear_socket_wait(files);
        self.terminal_write = None;
        if let Some(wait) = self.terminal_drain.take() {
            wait.release(files);
        }
        if let Some(wait) = self.file_wait.take() { wait.release(files); }
        if let Some(wait) = self.fifo_wait.take() {
            wait.cancel(files);
        }
        self.clear_lock_wait(files);
    }

    fn clear_internet_wait(&mut self, files: &mut OpenFiles) -> bool {
        let Some(wait) = self.internet_wait.take() else { return false; };
        files.release_io(wait.file);
        true
    }

    fn clear_socket_wait(&mut self, files: &mut OpenFiles) -> bool {
        let Some(wait) = self.socket_wait.take() else { return false; };
        files.release_io(wait.file());
        self.stream_deadline = None;
        true
    }

    fn clear_lock_wait(&mut self, files: &mut OpenFiles) -> bool {
        let Some(wait) = self.lock_wait.take() else { return false };
        files.release_io(wait.file);
        true
    }
}

pub enum UserNamespaceTarget {
    File(u32),
    Process { endpoint: u32, saved_gid: u32, include_pid: bool },
}

pub enum PidNamespaceSelection {
    New,
    Process { endpoint: u32, saved_gid: u32 },
    File(u32),
}

/// Descriptors and working directories belong to the process.
/// Multipart transfers belong to the authenticated task.
pub struct Server<'a, D: BlockDevice = NoDisk> {
    linux: linux_fd::LinuxFds,
    rings: io_uring::Rings,
    uts: uts::UtsNamespaces,
    processes: [ProcessFiles; MAX_TASKS],
    fd_groups: fd_groups::FdGroups,
    fs_groups: fd_groups::FdGroups,
    transfers: [TaskTransfer; MAX_TASKS],
    files: OpenFiles,
    fork_caller: fn(u32, Message) -> Result<u32, u32>,
    exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
    exec_staging: ExecStaging,
    publish_mapping: file_mapping::Publish,
    map_shared: file_mapping::MapShared,
    borrow_shared: file_mapping::BorrowShared,
    borrow_keep_available: file_mapping::BorrowShared,
    borrow_selected: file_mapping::BorrowShared,
    borrowed_page_usage: fn(u32, u32) -> Result<u64, u32>,
    borrowed_region: fn(u32, u32, u32, u64) -> Result<[u32; 3], u32>,
    shared_leases: file_mapping::SharedLeases,
    acknowledge_write_times: fn(u64) -> Result<(), u32>,
    released_write_times: fn(u64) -> Result<u64, u32>,
    writable_mapping_leases: fn(u64) -> Result<u64, u32>,
    active_write_times: fn(u64) -> Result<u64, u32>,
    mapped_write_range: fn(u32) -> Result<core::ops::Range<u32>, u32>,
    mapping_write_deadline: Option<u64>,
    pending_mapping_releases: u64,
    mapping_release_deadline: Option<u64>,
    copy_caller: fn(u32, &[u8]) -> Result<(), u32>,
    deferred_cpu_client: fn(u32) -> bool,
    copy_input: fn(u32, &mut [u8]) -> Result<(), u32>,
    vector_offset: fn(u32, bool) -> Result<i64, u32>,
    foreground: fn(u32, u32) -> Result<u32, u32>,
    terminal_control: fn(u32, Message) -> Result<Message, u32>,
    terminal_session: fn(u32) -> Result<u32, u32>,
    terminal_signal: fn(i32) -> bool,
    terminal_readers: fn(TaskMask) -> (TaskMask, TaskMask),
    terminal_access: fn(u32, i32) -> Result<(), u32>,
    terminal_output_line: fn(TerminalOutputLine, bool) -> Result<(), u32>,
    terminal_uart_config: fn(u32),
    terminal_events: fn(bool) -> Result<(u32, u32), u32>,
    scratch: &'a mut [u8],
    terminal: Terminal,
    terminal_epoch: Option<u64>,
    network: Option<&'a mut dyn NetworkPort>,
    fs: FileSystem<'a, D>,
    next_pending: usize,
    pending_io: TaskMask,
    pending_fifo: TaskMask,
    message_queues: Option<&'a mut MessageQueueService>,
    semaphore_sets: Option<&'a mut SemaphoreSetService>,
    shared_memory: Option<&'a mut SharedMemoryService>,
    named_queues: Option<&'a mut NamedQueueService>,
    shared_exec_prepared: Option<u32>,
    terminal_waiters: TaskMask,
    terminal_writers: TaskMask,
    terminal_drainers: TaskMask,
    terminal_reads: [TerminalRead; MAX_TASKS],
    polls: [PollRequest; MAX_TASKS],
    poll_waiters: TaskMask,
    terminal_pollers: TaskMask,
    poll_clock: fn() -> Result<u64, u32>,
    translate_ids: fn(u32, u32, [u32; 3]) -> Result<[u32; 3], u32>,
    file_caps: Option<crate::credentials::FileCaps>,
    identity_check: fn(u32, u32, bool, u32) -> bool,
    unshare_user_namespace: fn(u32, bool) -> Result<(), u32>,
    join_user_namespace: fn(u32, UserNamespaceTarget) -> Result<(), u32>,
    select_pid_namespace: fn(u32, PidNamespaceSelection) -> Result<(), u32>,
    capability_check: fn(u32, u32, u32) -> bool,
    may_exec_setid: fn(u32, u32, u32) -> bool,
}

impl Server<'static, NoDisk> {
    pub const fn new() -> Self {
        Self::with_disk(NoDisk, |_, _| Err(ENOSYS))
    }
}

impl<'a, D: BlockDevice> Server<'a, D> {
    pub const fn with_disk(disk: D, fork_caller: fn(u32, Message) -> Result<u32, u32>) -> Self {
        Self::with_process_ops(disk, fork_caller, |_, _, _| Err(ENOSYS), &mut [])
    }

    pub const fn with_process_ops(
        disk: D,
        fork_caller: fn(u32, Message) -> Result<u32, u32>,
        exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
        scratch: &'a mut [u8],
    ) -> Self {
        Self {
            exec_caller,
            exec_staging: |_, _| Err(crate::ENOMEM),
            publish_mapping: |_, _, _| Err(ENOSYS),
            map_shared: |_, _, _| Err(ENOSYS),
            borrow_shared: |_, _, _, _| Err(ENOSYS),
            borrow_keep_available: |_, _, _, _| Err(ENOSYS),
            borrow_selected: |_, _, _, _| Err(ENOSYS),
            borrowed_page_usage: |_, _| Err(ENOSYS),
            borrowed_region: |_, _, _, _| Err(ENOSYS),
            shared_leases: |_, _, _, _| Err(ENOSYS),
            acknowledge_write_times: |_| Err(ENOSYS),
            released_write_times: |_| Err(ENOSYS),
            writable_mapping_leases: |_| Err(crate::ENOTSUP),
            active_write_times: |_| Err(ENOSYS),
            mapped_write_range: |_| Err(ENOSYS),
            mapping_write_deadline: None,
            pending_mapping_releases: 0,
            mapping_release_deadline: None,
            copy_caller: |_, _| Err(ENOSYS),
            deferred_cpu_client: |_| true,
            copy_input: |_, _| Err(ENOSYS),
            vector_offset: |_, _| Err(ENOSYS),
            foreground: |_, _| Err(ENOSYS),
            terminal_control: |_, _| Err(ENOSYS),
            terminal_session: |_| Err(ENOSYS),
            terminal_signal: |_| false,
            terminal_readers: |waiters| (waiters, 0),
            terminal_access: |_, _| Ok(()),
            terminal_output_line: |_, _| Err(crate::EOPNOTSUPP),
            terminal_uart_config: |_| {},
            terminal_events: |_| Err(crate::EOPNOTSUPP),
            scratch,
            linux: linux_fd::LinuxFds::new(),
            rings: io_uring::Rings::new(),
            uts: uts::UtsNamespaces::new(),
            processes: [const { ProcessFiles::new() }; MAX_TASKS],
            fd_groups: fd_groups::FdGroups::new(),
            fs_groups: fd_groups::FdGroups::new(),
            transfers: [const { TaskTransfer::new() }; MAX_TASKS],
            files: OpenFiles::new(),
            fork_caller,
            terminal: Terminal::new(),
            terminal_epoch: None,
            network: None,
            fs: FileSystem::new(disk),
            next_pending: 0,
            pending_io: 0,
            pending_fifo: 0,
            message_queues: None,
            semaphore_sets: None,
            shared_memory: None,
            named_queues: None,
            shared_exec_prepared: None,
            terminal_waiters: 0,
            terminal_writers: 0,
            terminal_drainers: 0,
            terminal_reads: [TerminalRead::EMPTY; MAX_TASKS],
            polls: [const { PollRequest::new() }; MAX_TASKS],
            poll_waiters: 0,
            terminal_pollers: 0,
            poll_clock: || Err(ENOSYS),
            translate_ids: |_, _, ids| Ok(ids),
            file_caps: None,
            identity_check: |_, _, _, euid| euid == 0,
            unshare_user_namespace: |_, _| Err(ENOSYS),
            join_user_namespace: |_, _| Err(ENOSYS),
            select_pid_namespace: |_, _| Err(ENOSYS),
            capability_check: |_, _, euid| euid == 0,
            may_exec_setid: |_, _, _| true,
        }
    }

    pub const fn with_exec_staging(mut self, stage: ExecStaging) -> Self {
        self.exec_staging = stage;
        self
    }

    pub const fn with_deferred_cpu_client(mut self, client: fn(u32) -> bool) -> Self {
        self.deferred_cpu_client = client;
        self
    }

    pub const fn with_buffer_copy(mut self, copy: fn(u32, &[u8]) -> Result<(), u32>) -> Self {
        self.copy_caller = copy;
        self
    }

    pub const fn with_input_copy(mut self, copy: fn(u32, &mut [u8]) -> Result<(), u32>) -> Self {
        self.copy_input = copy;
        self
    }

    pub const fn with_vector_offset(mut self, offset: fn(u32, bool) -> Result<i64, u32>) -> Self {
        self.vector_offset = offset;
        self
    }

    pub const fn with_terminal_foreground(mut self, foreground: fn(u32, u32) -> Result<u32, u32>) -> Self {
        self.foreground = foreground;
        self
    }

    pub const fn with_terminal_control(mut self, control: fn(u32, Message) -> Result<Message, u32>) -> Self {
        self.terminal_control = control;
        self
    }

    pub const fn with_pty_events(mut self, deliver: fn(u32, u32)) -> Self {
        self.fs.set_pty_events(deliver);
        self
    }

    pub const fn with_terminal_session(mut self, session: fn(u32) -> Result<u32, u32>) -> Self {
        self.terminal_session = session;
        self
    }

    pub const fn with_terminal_signal(mut self, signal: fn(i32) -> bool) -> Self {
        self.terminal_signal = signal;
        self
    }

    pub const fn with_terminal_uart_config(mut self, set: fn(u32)) -> Self {
        self.terminal_uart_config = set;
        self
    }

    pub const fn with_terminal_events(mut self, status: fn(bool) -> Result<(u32, u32), u32>) -> Self {
        self.terminal_events = status;
        self
    }

    pub const fn with_terminal_output_line(mut self, set_line: fn(TerminalOutputLine, bool) -> Result<(), u32>) -> Self {
        self.terminal_output_line = set_line;
        self
    }

    pub const fn with_terminal_access(
        mut self, access: fn(u32, i32) -> Result<(), u32>,
        readers: fn(TaskMask) -> (TaskMask, TaskMask),
    ) -> Self {
        self.terminal_access = access;
        self.terminal_readers = readers;
        self
    }

    pub fn with_tmpfs(mut self, ram: &'a mut [u8]) -> Self {
        self.fs.set_tmpfs(ram);
        self
    }

    pub fn install_shared_tmpfs(&mut self, ram: crate::SharedTmpRam) -> Result<(), u32> {
        self.fs.install_shared_tmpfs(ram)
    }

    pub const fn with_clock(mut self, clock: fn() -> Result<Timespec, u32>) -> Self {
        self.fs.set_clock(clock);
        self
    }

    pub fn install_message_queues(&mut self, queues: &'a mut MessageQueueService) {
        self.message_queues = Some(queues);
    }

    pub fn install_semaphore_sets(&mut self, sets: &'a mut SemaphoreSetService) {
        self.semaphore_sets = Some(sets);
    }

    pub fn install_shared_memory(&mut self, service: &'a mut SharedMemoryService) {
        self.shared_memory = Some(service);
    }

    pub fn install_named_queues(&mut self, service: &'a mut NamedQueueService) {
        self.named_queues = Some(service);
    }

    pub fn deliver_queue_notifications(&mut self) -> Result<(), u32> {
        self.named_queues.as_mut().map_or(Ok(()), |queues| queues.deliver_notifications())
    }

    pub fn next_queue_notification_reply(&mut self) -> Option<(u32, Message)> {
        self.named_queues.as_mut()?.next_thread_notification()
    }

    /// Publish lifecycle changes after the kernel accepts the prepared reply.
    pub fn complete_shared_memory_reply(&mut self, caller: u32, process: u32, request: Message, reply: Message) -> Result<(), u32> {
        let exec = self.shared_exec_prepared.take() == Some(caller);
        if reply[0] == 0 {
            if exec {
                self.reset_process_transfers(process);
                self.reset_fd_members(process, Some(caller));
                self.reset_fs_members(process, Some(caller));
                if caller != process {
                    self.uts.inherit(caller, process, process);
                    self.fs.mounts.inherit(caller, process, process);
                }
                self.uts.reset(process, true);
                self.fs.mounts.reset(process, true);
                self.finish_file_releases();
            }
            if let Some(queues) = &mut self.named_queues {
                let slot = task_slot(process).ok_or(EINVAL)?;
                if request[0] == FORK {
                    queues.inherit(slot, task_slot(reply[1]).ok_or(EINVAL)?)?;
                } else if exec {
                    queues.close_all(slot, process);
                }
            }
        }
        let Some(service) = &mut self.shared_memory else { return Ok(()) };
        if reply[0] == 0 {
            if request[0] == FORK {
                service.inherit(process, reply[1], request[1] & crate::linux_process::CLONE_VM != 0)?;
            } else if exec {
                let slot = task_slot(process).ok_or(EINVAL)?;
                service.address_space_released(process, self.processes[slot].credentials);
            }
        }
        Ok(())
    }

    pub const fn with_exec_privilege_check(mut self, check: fn(u32, u32, u32) -> bool) -> Self {
        self.may_exec_setid = check;
        self
    }

    pub const fn with_translate_ids(mut self, translate: fn(u32, u32, [u32; 3]) -> Result<[u32; 3], u32>) -> Self {
        self.translate_ids = translate;
        self
    }

    pub const fn with_file_caps(mut self, check: fn(u32, u32, u32, bool) -> u32) -> Self {
        self.file_caps = Some(check);
        self
    }

    pub const fn with_identity_check(mut self, check: fn(u32, u32, bool, u32) -> bool) -> Self {
        self.identity_check = check;
        self
    }

    pub const fn with_user_namespace_unshare(mut self, unshare: fn(u32, bool) -> Result<(), u32>) -> Self {
        self.unshare_user_namespace = unshare;
        self
    }

    pub const fn with_user_namespace_join(mut self, join: fn(u32, UserNamespaceTarget) -> Result<(), u32>) -> Self {
        self.join_user_namespace = join;
        self
    }

    pub const fn with_pid_namespace(mut self, select: fn(u32, PidNamespaceSelection) -> Result<(), u32>) -> Self {
        self.select_pid_namespace = select;
        self
    }

    pub const fn with_capability_check(mut self, check: fn(u32, u32, u32) -> bool) -> Self {
        self.capability_check = check;
        self
    }

    pub const fn with_poll_clock(mut self, clock: fn() -> Result<u64, u32>) -> Self {
        self.poll_clock = clock;
        self
    }

    pub const fn with_archive(mut self, archive: &'a mut dyn ArchivePort) -> Self {
        self.fs.set_archive(archive);
        self
    }

    pub fn install_network_files(&mut self, mounts: [&'a mut dyn crate::filesystem::ArchivePort; dcpu32_os_abi::NETWORK_NAMESPACES]) {
        self.fs.networks = mounts.map(Some);
    }
    pub fn install_network(&mut self, network: &'a mut dyn NetworkPort) {
        self.network = Some(network);
    }

    pub fn mount_devices(&mut self, devices: &'a mut dyn ArchivePort) -> Result<(), u32> {
        self.mount_devices_from(devices, dcpu32_os_abi::GRAPHICS_PID)
    }

    /// The kernel borrows /dev pages from the task hosting this 9P export.
    pub fn mount_devices_from(&mut self, devices: &'a mut dyn ArchivePort, page_owner: u32) -> Result<(), u32> {
        let console = self.fs.set_devices(devices, page_owner)?;
        self.files.mount_boot_console(console);
        self.terminal_epoch = None;
        Ok(())
    }

    /// Reply to an authenticated call or defer it until device input is ready.
    pub fn request(
        &mut self,
        caller: u32,
        request: Message,
        put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        self.request_for_process(caller, caller, request, put, get)
    }

    /// Handle a call whose endpoint and process ID were supplied by the kernel.
    pub fn request_for_process(
        &mut self,
        caller: u32,
        process: u32,
        request: Message,
        mut put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        self.shared_exec_prepared = None;
        self.fs.begin_request();
        self.fs.network_group = self.uts.network(caller);
        if let Some(network) = &mut self.network { network.select_namespace(self.fs.network_group); }
        self.terminal.service_output(&mut put);
        if matches!(request[0] & 0xffff, LINUX_EPOLL_FETCH | POLL) && self.linux.epolls_active() {
            self.refresh_linux(&mut put);
        }
        self.activate_fds(caller, process);
        self.activate_fs(caller,process);
        self.fs.mounts.current = self.fs.mounts.group(caller);
        let old_root = (request[0] == PIVOT_ROOT).then(|| self.fs.mounts.tree().root());
        let reply=match self.prepare_sysname(caller,process,request) {
            Ok(group)=>{
                let result=self.dispatch_request(caller,process,request,&mut put,get);
                if let Some(group)=group.filter(|_|result.is_some_and(|r|r[0]==0)){self.commit_sysname(group);}
                result
            },
            Err(errno)=>Some([errno,0,0,0]),
        };
        self.restore_fds();
        self.restore_fs();
        if self.fs.mounts.has_anchors() && matches!(request[0], BIND_MOUNT | PIVOT_ROOT | UTS_SETNS | UTS_UNSHARE | CLOSE) {
            let mut cursor = 0;
            while let Some(handle) = self.fs.mounts.release_unused(&self.files, &mut cursor) {
                self.fs.release_remote(handle);
            }
        }
        if let Some(old) = old_root.filter(|_| reply.is_some_and(|r| r[0] == 0)) {
            let new = self.fs.mounts.tree().root();
            let directory = self.fs.mounts.anchor(new.directory).expect("committed mount anchor").in_mount(new.mount);
            for member in self.fs_groups.members {
                if member.tid == 0 || self.fs.mounts.group(member.tid) != self.fs.mounts.current { continue; }
                let cwd = &mut self.processes[member.table].cwd;
                if cwd.mount == old.mount && pathname::mounts::DirectoryId::of(cwd.node()) == old.directory {
                    if let Some(handle) = directory.remote() { self.fs.retain_cwd(handle); }
                    if let Some(handle) = cwd.remote() { self.fs.release_remote(handle); }
                    *cwd = directory;
                }
            }
        }
        self.terminal.service_output(&mut put);
        self.finish_file_releases();
        self.refresh_linux(&mut put);
        reply
    }

    fn finish_file_releases(&mut self) {
        self.sweep_rings();
        self.files.collect_socket_rights();
        self.close_released_files();
        self.release_unused_networks();
    }

    fn close_released_files(&mut self) {
        let control = self.terminal_control;
        self.fs.close_pty_masters(self.files.take_closed_pty_masters(), |id| {
            let _ = control(0, [dcpu32_os_abi::terminal::HANGUP, id, 0, 0]);
        });
        self.files.drain_closed_tmp(|i| self.fs.close_tmp_notice(i));
        let released = core::mem::take(&mut self.files.released_tmp_nodes);
        if released != 0 {
            self.fs.release_memfds(released & !self.files.tmp_pins().ordinary_files());
        }
        self.fs.close_released(self.files.take_closed_remote());
        let mut closed = self.files.take_closed_network();
        if let Some(network) = &mut self.network {
            while closed != 0 {
                network.close(closed.trailing_zeros() as u8);
                closed &= closed - 1;
            }
        }
    }

    /// UID-only publication for older platform adapters.
    pub fn reply_user_ids(&self, caller: u32, request: Message, reply: Message) -> Option<[u32; 3]> {
        if matches!(request[0] & 0xffff, SETGID | SETEGID | SETRESGID | SETREGID) {
            return None;
        }
        self.reply_credentials(caller, request, reply).map(|ids| ids.user)
    }

    /// Snapshot to publish before a successful credential-changing call resumes.
    pub fn reply_credentials(&self, caller: u32, request: Message, reply: Message) -> Option<dcpu32_os_abi::process::CredentialIds> {
        self.reply_credentials_for_process(caller, caller, request, reply)
    }

    /// The process and caller identities come from the authenticated IPC event.
    pub fn reply_credentials_for_process(
        &self, caller: u32, process: u32, request: Message, reply: Message,
    ) -> Option<dcpu32_os_abi::process::CredentialIds> {
        let operation = request[0] & 0xffff;
        if caller != process && (!matches!(operation, EXEC_ARGS | FEXECVE)
            || self.shared_exec_prepared != Some(caller))
        {
            return None;
        }
        if reply[0] != 0 || !matches!(operation,
            SETUID | SETEUID | SETREUID | SETRESUID | SETGID | SETEGID | SETREGID | SETRESGID | EXEC_ARGS | FEXECVE
        ) {
            return None;
        }
        let state = &self.processes[task_slot(process)?];
        (state.pid == process).then(|| state.credentials.ids())
    }

    fn dispatch_request(
        &mut self, caller: u32, process_id: u32, request: Message, put: impl FnMut(u8),
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Option<Message> {
        let Some(slot) = task_slot(process_id).filter(|&slot| slot != SERVER_SLOT) else {
            return Some([EINVAL, 0, 0, 0]);
        };
        let Some(endpoint_slot) = task_slot(caller).filter(|&slot| slot != SERVER_SLOT) else {
            return Some([EINVAL, 0, 0, 0]);
        };
        // Allocation and free-space accounting both need the references
        // held by pending executable reads and working directories.
        let operation = request[0] & 0xffff;
        let process_pins = if matches!(operation, MKDIR_PATH | MKDIRAT | MKSPECIALAT | MKNOD_DEVICE_AT | OPENAT
            | MEMFD_CREATE | TMPFILE | SHM_OPEN | SEM_OPEN | MQ_OPEN | SYMLINKAT | SOCKET_BIND | STATVFS_FETCH | FSTATVFS)
            || (operation == OPEN_CHUNK && self.transfers[endpoint_slot].endpoint == caller
                && self.transfers[endpoint_slot].process == process_id
                && self.transfers[endpoint_slot].pathname.flags & O_CREAT != 0)
        {
            self.processes.iter().zip(&self.transfers).fold(self.fs.mounts.tmp_pins(), |pins, (process, transfer)| {
                pins | transfer.exec.tmp_pin() | process.cwd.tmp_pin() | process.image.map_or(TmpPins::EMPTY, Node::tmp_pin)
            })
        } else {
            TmpPins::EMPTY
        };
        // A path may traverse an ordinary symlink into procfs. Refresh the view
        // before resolution, including nested lookups on behalf of *at calls.
        let resolve_path = match operation {
            OPEN_CHUNK | EXEC_PATH | CHDIR_PATH | UNLINK_PATH | MKDIR_PATH | RMDIR_PATH => {
                self.transfers[endpoint_slot].pathname.completes(
                    operation, request[1] as usize, (request[0] >> 16) as usize,
                )
            }
            OPENAT | MKDIRAT | MKSPECIALAT | MKNOD_DEVICE_AT | UNLINKAT | REMOVE | CHMODAT
            | FACCESSAT | FCHOWNAT | TRUNCATE | UTIMENSAT | TMPFILE | SHM_OPEN | SHM_UNLINK | TYPED_MEM_OPEN
            | SEM_OPEN | SEM_UNLINK | MQ_OPEN | MQ_UNLINK | BIND_MOUNT | PIVOT_ROOT | RENAME | LINK | RENAMEAT | LINKAT
            | SYMLINKAT | READLINKAT_FETCH | STAT_FETCH | FSTATAT_FETCH | STATVFS_FETCH
            | PATHCONF_FETCH | REALPATH | GETDENTS | GETDENTS_WIDE | EXEC_ARGS | FEXECVE
            | INOTIFY_ADD | FILE_USAGE | SOCKET_BIND | SOCKET_CONNECT => true,
            _ => false,
        };
        self.processes[slot].credentials.file_authority = self.file_caps.map(|check| (caller, check));
        if resolve_path {
            self.capture_proc_links(caller, process_id);
        }
        let process = &mut self.processes[slot];
        // Boot tasks have the first PID in their slot; later generations can
        // only enter service after fork has installed their inherited table.
        if process.pid == 0 && process_id == slot as u32 + 1 {
            process.pid = process_id;
            process.alive = true;
            process.descriptors.bind_console(slot, &mut self.files);
        }
        if process.pid != process_id {
            return Some([EINVAL, 0, 0, 0]);
        }
        if let Some(trace) = process.trace {
            if trace.uid != process.credentials.user.effective || trace.gid != process.credentials.group.effective
                || !self.files.trace_request(trace.slot, trace.program_id, process_id, caller, operation)
            {
                process.trace = None;
            }
        }
        if matches!(operation, SECCOMP_LISTEN | SECCOMP_RECV | SECCOMP_RESPOND | SECCOMP_ID_VALID | SECCOMP_ADDFD) {
            return match self.seccomp_request(slot, caller, request) {
                Ok(Some(v)) => Some([0,v,0,0]), Ok(None) => None, Err(e) => Some([e,0,0,0]),
            };
        }
        if matches!(operation, URING_BIND | URING_OP) {
            return match self.uring_request(slot,caller,request) { Ok(Some(v))=>Some([0,v,0,0]),Ok(None)=>None,Err(e)=>Some([e,0,0,0]) };
        }
        if matches!(operation, UTS_UNSHARE | UTS_SETNS | UTS_UNAME | UTS_SETHOSTNAME) {
            let result=self.uts_request(caller,process_id,slot,request);
            return Some(result.map_or_else(|e|[e,0,0,0],|v|[0,v,0,0]));
        }
        if operation == REALTIME {
            if request != [REALTIME, 0, 0, 0] { return Some([EINVAL, 0, 0, 0]); }
            return Some(match self.fs.realtime() {
                Ok(now) => [0, now.tv_sec as u32, (now.tv_sec >> 32) as u32, now.tv_nsec as u32],
                Err(error) => [error, 0, 0, 0],
            });
        }
        if matches!(operation, PIDFD_OPEN | PIDFD_TARGET) {
            let result = if operation == PIDFD_OPEN {
                let [_, pid, flags, _] = request;
                if pid == 0 || pid > i32::MAX as u32 || flags & !crate::O_NONBLOCK != 0 {
                    Err(EINVAL)
                } else {
                    crate::linux_process::resolve_pidfd(caller, pid)
                        .and_then(|endpoint| self.new_pidfd(slot, endpoint, flags))
                }
            } else {
                self.pidfd_target(slot, request[1])
            };
            return Some(result.map_or_else(|errno| [errno, 0, 0, 0], |value| [0, value, 0, 0]));
        }
        if operation == FILE_USAGE {
            let credentials = process.credentials;
            let cwd = process.cwd;
            return Some(self.file_usage(caller, request, credentials, cwd).map_or_else(
                |error| [error, 0, 0, 0], |length| [0, length, 0, 0],
            ));
        }
        if (LINUX_EVENTFD..=LINUX_EPOLL_FETCH).contains(&operation) || matches!(operation,LINUX_BPF|INOTIFY_INIT|INOTIFY_ADD|INOTIFY_REMOVE) {
            return Some(self.linux_request(slot,caller,request).map_or_else(|e|[e,0,0,0],|v|[0,v,0,0]));
        }
        let fd = request[1];
        if matches!(operation, READ | WRITE | READ_BUFFER | WRITE_FILE_BUFFER | READ_VECTOR | WRITE_VECTOR) {
            if let Ok(file)=process.descriptors.get(fd) {
                if let Some(id)=self.files.linux_id(file) {
                    return self.linux_io(caller,process_id,file,id,request);
                }
            }
        }
        let immediate = match operation {
            GETPID => Some(Ok(process_id)),
            UMASK if request == [UMASK_QUERY, 0, 0, 0] => Some(Ok(process.credentials.mask)),
            UMASK if request[0] == UMASK => Some(Ok(core::mem::replace(&mut process.credentials.mask, fd & 0o777))),
            UMASK => Some(Err(EINVAL)),
            CLOSE => Some(process.descriptors.close(fd, &mut self.files)),
            CLOSE_RANGE => {
                let [_, first, last, flags] = request;
                if first <= last && flags & !6 == 0 && flags & crate::linux_file::CLOSE_RANGE_UNSHARE != 0 {
                    self.unshare_fds(caller, process_id);
                }
                return Some(match self.processes[slot].descriptors.close_range(first, last, flags, &mut self.files) {
                    Ok(_) => [0; 4], Err(errno) => [errno, 0, 0, 0],
                });
            }
            DUP => Some(process.descriptors.dup(fd, &mut self.files)),
            _ => None,
        };
        if let Some(result) = immediate {
            return Some(match result {
                Ok(value) => [0, value, 0, 0],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if operation==SOCKET_SETOPT && request[0]>>16==crate::socket::SOL_SOCKET as u32 &&
            matches!(request[2] as i32,crate::socket::SO_ATTACH_BPF|crate::socket::SO_DETACH_BPF) {
            let result=(|| {
                let index=process.descriptors.socket_index(fd)?;
                let socket=self.files.socket(index);
                if socket.internet.is_some() || socket.netlink.is_some() || socket.kind==crate::socket::SocketKind::Stream {
                    return Err(crate::EOPNOTSUPP);
                }
                let old=socket.bpf_filter;
                let new=if request[2] as i32==crate::socket::SO_ATTACH_BPF {
                    let file=process.descriptors.get(request[3])?;
                    let id=self.files.linux_id(file).ok_or(EINVAL)?;
                    if !matches!(&self.files.bpf[id],Some(crate::ebpf_objects::Object::Program(p)) if p.kind == crate::ebpf_objects::SOCKET_FILTER){return Err(EINVAL);}
                    self.files.retain(file);
                    Some(file)
                }else{old.ok_or(crate::ENOENT)?;None};
                self.files.socket(index).bpf_filter=new;
                if let Some(file)=old {self.files.release_io(file);}
                Ok(())
            })();
            return Some(result.map_or_else(|e|[e,0,0,0],|()|[0;4]));
        }
        let route_op = matches!(operation, WRITE | WRITE_FILE_BUFFER | WRITE_VECTOR | SOCKET_SEND
            | SOCKET_SENDTO | SOCKET_BIND | SOCKET_CONNECT | SOCKET_NAME | SOCKET_PEER)
            || (operation == SOCKET_SETOPT && request[0] >> 16 == crate::netlink::SOL_NETLINK as u32);
        let route = if route_op || operation == SOCKET_RECVFROM {
            process.descriptors.socket_index(fd).ok().filter(|&i| self.files.socket(i).netlink.is_some())
        } else { None };
        if let Some(index) = route.filter(|_| route_op) {
            let result = self.route_socket_request(caller, process_id, slot, index, request);
            return Some(result.map_or_else(|e| [e,0,0,0], |n|[0,n,0,0]));
        }
        // These handlers use process resources and endpoint-local transfers.
        let sibling = caller != process_id;
        let internet_operation = if matches!(operation, SOCKET_ACCEPT | SOCKET_CONNECT | SOCKET_CONNECT_WAIT | SHUTDOWN | SOCKET_SENDTO | SOCKET_RECVFROM | SOCKET_DISCONNECT)
            || network::StreamRequest::handles(operation)
        {
            process.descriptors.socket_index(fd).ok().and_then(|index| {
                self.files.socket(index).internet.map(|handle| (OpenFile::Socket(index), handle))
            })
        } else {
            None
        };
        if sibling && request[0] != FORK && route.is_none() && internet_operation.is_none()
            && !NamedQueueService::handles(operation) && !MessageQueueService::handles(operation)
            && !SemaphoreSetService::handles(operation) && !matches!(operation,
            GETUID | GETEUID | GETGID | GETEGID | GETRESUID | GETRESGID | GETGROUPS | STARTUP_IDS_MATCH | GETRLIMIT
            | EXEC_BEGIN | EXEC_PATH | EXEC_ARGS | FEXECVE
            | STAT_BEGIN | STAT_PATH | STAT_FETCH | FSTAT | FSTATAT_FETCH
            | STATVFS_FETCH | FSTATVFS | PATHCONF_FETCH | FPATHCONF | GETDENTS | GETDENTS_WIDE
            | FCHMOD | CHMODAT | FACCESSAT | FCHOWN | FCHOWNAT | FUTIMENS | UTIMENSAT
            | TRUNCATE | FTRUNCATE | FALLOCATE | FADVISE | FSYNC | SYNC
            | MAP_SHARED_FILE | PUBLISH_FILE_MAPPING | MSYNC | MEMFD_CREATE | TMPFILE | SHM_OPEN | SHM_UNLINK | SEM_OPEN | SEM_UNLINK
            | TYPED_MEM_OPEN | TYPED_MEM_INFO | TYPED_MEM_OFFSET
            | CHDIR_BEGIN | CHDIR_PATH | FCHDIR | GETCWD | GETENTROPY_BUFFER | SYSLOG_WRITE | REALPATH | OPEN_BEGIN | OPEN_CHUNK | OPENAT
            | MKDIR_BEGIN | MKDIR_PATH | MKDIRAT | MKSPECIALAT | MKNOD_DEVICE_AT | UNLINK_BEGIN | UNLINK_PATH | UNLINKAT
            | RMDIR_BEGIN | RMDIR_PATH | REMOVE | BIND_MOUNT | PIVOT_ROOT | RENAME | RENAMEAT | LINK | LINKAT | SYMLINKAT | READLINKAT_FETCH
            | DUP2 | DUP3 | FCNTL | PIPE | PIPE_WRITE_CHUNK | FILE_LOCK | POLL | LSEEK | PREAD_BUFFER | PWRITE_BUFFER | PREAD_VECTOR | PWRITE_VECTOR
            | FILE_TRANSFER | IO_PIN | IO_UNPIN | IO_PIN_READ | IO_PIN_WRITE | IO_PIN_SYNC | IO_DESCRIPTION
            | PTY_CONTROL | TTYNAME | CTERMID | TCGETSID | TCGETPGRP | TCSETPGRP | TCDRAIN
            | TCGETATTR | TCGETATTR_BUFFER | TCSETATTR | TCSETATTR_TIMED | TCSETATTR_BUFFER
            | TCFLUSH | TCSENDBREAK | TCFLOW | TCGETWINSIZE | TCSETWINSIZE | TERMINAL_OUTPUT_STATE
            | SOCKET | SOCKETPAIR | SOCKET_BIND | SOCKET_LISTEN | SOCKET_NAME | SOCKET_PEER | SHUTDOWN
            | SOCKET_ACCEPT | SOCKET_CONNECT | SOCKET_CONNECT_WAIT | SOCKET_DISCONNECT
            | SOCKET_GETOPT | SOCKET_SETOPT | SOCKET_SET_TIMEOUT | SOCKET_RECV_DEADLINE
            | SOCKET_SEND | SOCKET_SENDTO | SOCKET_RECV | SOCKET_RECVFROM
            | SOCKET_IPV4_MEMBERSHIP | SOCKET_IPV6_MEMBERSHIP | NETWORK_INTERFACE)
        {
            if !matches!(operation, READ | WRITE | READ_BUFFER | READ_VECTOR
                | WRITE_FILE_BUFFER | WRITE_VECTOR | PIPE_READ_MORE | PIPE_WRITE_BEGIN)
            {
                return Some([ENOSYS, 0, 0, 0]);
            }
            match process.descriptors.get(fd) {
                Err(errno) => return Some([errno, 0, 0, 0]),
                Ok(_) => (),
            }
        }
        if request[0] == SYSV_IPC_SNAPSHOT {
            return Some(ipc_snapshot::reply(
                caller, process.credentials, request[1], request[3] as usize, self.copy_caller,
                self.message_queues.as_deref(), self.shared_memory.as_deref(), self.semaphore_sets.as_deref(),
            ));
        }
        if NamedQueueService::handles(operation) {
            let Some(queues) = &mut self.named_queues else {
                return Some([ENOSYS, 0, 0, 0]);
            };
            let response = queues.request(
                &mut self.fs, slot, process_id, caller, &process.credentials, request,
                self.files.tmp_pins() | process_pins, self.copy_input, self.copy_caller,
            );
            if response.is_none() && queues.has_wait(endpoint_slot) {
                self.pending_io |= 1 << endpoint_slot;
            }
            return response;
        }
        if SharedMemoryService::handles(operation) {
            let Some(service) = &mut self.shared_memory else {
                return Some([ENOSYS, 0, 0, 0]);
            };
            return Some(service.request(caller, process.credentials, request, self.copy_input, self.copy_caller));
        }
        if SemaphoreSetService::handles(operation) {
            let Some(sets) = &mut self.semaphore_sets else {
                return Some([ENOSYS, 0, 0, 0]);
            };
            let reply = sets.request(endpoint_slot, caller, process_id, process.credentials, request, self.copy_input, self.copy_caller);
            if reply.is_none() {
                self.pending_io |= 1 << endpoint_slot;
            }
            return reply;
        }
        if MessageQueueService::handles(operation) {
            let Some(queues) = &mut self.message_queues else {
                return Some([ENOSYS, 0, 0, 0]);
            };
            let reply = queues.request(
                endpoint_slot, caller, process_id, process.credentials, request, self.copy_input, self.copy_caller,
            );
            if reply.is_none() {
                self.pending_io |= 1 << endpoint_slot;
            }
            return reply;
        }
        if request[0] == FORK {
            use crate::linux_process::{CLONE_SIGHAND, CLONE_VM, CLONE_FILES, CLONE_FS, CLONE_NEWNET, CLONE_NEWNS, CLONE_NEWPID, CLONE_NEWUSER, CLONE_NEWUTS};
            let flags = request[1];
            if (flags & CLONE_VM == 0 && (flags & CLONE_SIGHAND != 0 || request[2..] != [0, 0])) || flags & !(CLONE_SIGHAND | CLONE_VM | CLONE_FILES | CLONE_FS | CLONE_NEWNET | CLONE_NEWNS | CLONE_NEWPID | CLONE_NEWUSER | CLONE_NEWUTS) != 0
                || (flags & CLONE_FS != 0 && flags & (CLONE_NEWNS | CLONE_NEWUSER) != 0) {
                return Some([EINVAL, 0, 0, 0]);
            }
            if flags & CLONE_NEWUSER == 0 && flags & (CLONE_NEWNET | CLONE_NEWNS | CLONE_NEWUTS) != 0 && !self.may_administer_uts(caller, slot) {
                return Some([EPERM, 0, 0, 0]);
            }
            let net = if flags & CLONE_NEWNET != 0 {
                match self.free_network_group() { Ok(group) => Some(group), Err(e) => return Some([e, 0, 0, 0]) }
            } else { None };
            let mut mount_group = None;
            if flags & CLONE_NEWNS != 0 {
                match self.fs.mounts.copy_group(caller, &self.files) {
                    Ok(group) => mount_group = Some(group),
                    Err(errno) => return Some([errno, 0, 0, 0]),
                }
            }
            return Some(match self.fork(slot, caller, request) {
                Ok(child) => {
                    if let Some(group) = net { self.start_network_group(child, child, group); }
                    if let Some(group) = mount_group { self.fs.mounts.assign(child, child, group); }
                    if flags & CLONE_NEWUTS != 0 { self.uts.unshare(child, child, &self.files); }
                    [0, child, 0, 0]
                }
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if request[0] == SEM_OPEN {
            return Some(match self.open_named_semaphore(slot, caller, request[1], request[3] as usize, process_pins) {
                Ok((address, inode)) => [0, address, inode as u32, (inode >> 32) as u32],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if [IO_PIN, IO_PIN_FOR_MAPPING, 0] == [request[0], request[2], request[3]] {
            return Some(match self.pin_mapping_file(slot, request[1]) {
                Ok((key, length)) => [0, key, length as u32, (length >> 32) as u32],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if [request[0], request[2], request[3]] == [TYPED_MEM_INFO, 0, 0] {
            return Some(match self.typed_memory_info(slot, request[1]) {
                Ok(length) => [0, length, 0, 0],
                Err(error) => [error, 0, 0, 0],
            });
        }
        if request[0] == TYPED_MEM_OFFSET && request[3] == 0 {
            return Some(match self.typed_memory_offset(slot, caller, request[1], request[2]) {
                Ok([offset, length, fd]) => [0, offset, length, fd],
                Err(error) => [error, 0, 0, 0],
            });
        }
        if matches!(request[0], PUBLISH_FILE_MAPPING | PUBLISH_PINNED_FILE_MAPPING | MAP_SHARED_FILE) {
            let result = match request[0] {
                MAP_SHARED_FILE => self.map_shared_file(slot, caller, request[1], request[3] as usize),
                PUBLISH_PINNED_FILE_MAPPING => self.publish_file_mapping(
                    slot, caller, FileTarget::Pinned(request[1]), request[3] as usize,
                ),
                _ => self.publish_file_mapping(
                    slot, caller, FileTarget::Descriptor(request[1]), request[3] as usize,
                ),
            };
            return Some(match result {
                Ok(address) => [0, address, 0, 0],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if request[0] == MSYNC {
            return Some(match self.sync_mapped_range(caller, request[1], request[2], request[3]) {
                Ok(()) => [0; 4],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if matches!(request[0], FSYNC | IO_PIN_SYNC) && request[2] <= 1 && request[3] == 0 {
            let file = if request[0] == IO_PIN_SYNC {
                FileTarget::Pinned(request[1])
            } else {
                FileTarget::Descriptor(request[1])
            };
            return Some(match self.sync_file(slot, file, request[2] != 0) {
                Ok(()) => [0; 4],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if request == [SYNC, 0, 0, 0] {
            return Some(match self.sync_filesystems() {
                Ok(()) => [0; 4],
                Err(errno) => [errno, 0, 0, 0],
            });
        }
        if operation == POLL {
            return self.begin_poll(endpoint_slot, slot, caller, request, put, || get(false));
        }
        let copy_input = self.copy_input;
        let copy_output = self.copy_caller;
        if request[0] == SOCKET_RECV_DEADLINE && request[2..] == [0, 0] {
            let result = process.descriptors.get(request[1]).and_then(|file| {
                if !matches!(file, OpenFile::Socket(_)) {
                    return Err(crate::ENOTSOCK);
                }
                let timeout = self.files.socket_timeout(file, End::Read);
                crate::socket::timeout_deadline(timeout, self.poll_clock).map(Option::unwrap_or_default)
            });
            return Some(socket_value_reply(result));
        }
        let receive_wait = if operation == SOCKET_RECV && request[0] & SOCKET_VECTOR != 0 {
            (request[0] >> 16) as i32 & (SOCKET_RECV_UNTIL | SOCKET_RECV_UNTIMED)
        } else { 0 };
        let fixed_deadline = match receive_wait {
            SOCKET_RECV_UNTIL => match (self.vector_offset)(caller, true) {
                Ok(deadline) if deadline > 0 => Some(Some(deadline as u64)),
                Ok(_) => return Some([EINVAL, 0, 0, 0]),
                Err(errno) => return Some([errno, 0, 0, 0]),
            },
            SOCKET_RECV_UNTIMED => Some(None),
            0 => None,
            _ => return Some([EINVAL, 0, 0, 0]),
        };
        if let Some((file, handle)) = internet_operation {
            let OpenFile::Socket(index) = file else { unreachable!() };
            let datagram = self.files.socket(index).kind == SocketKind::Datagram;
            if operation == SOCKET_DISCONNECT || (datagram && operation == SOCKET_CONNECT) {
                let result = (|| {
                    if request[0] != operation || request[2] != 0 {
                        return Err(EINVAL);
                    }
                    if !datagram {
                        return Err(crate::EOPNOTSUPP);
                    }
                    let network = self.network.as_mut().ok_or(crate::ENODEV)?;
                    if operation == SOCKET_DISCONNECT {
                        if request[3] != 0 { return Err(EINVAL); }
                        return network.disconnect_datagram(handle);
                    }
                    let address = internet_address(request[3] as usize, |bytes| copy_input(caller, bytes))?;
                    network.connect(handle, address)
                })();
                return Some([result.err().unwrap_or(0), 0, 0, 0]);
            }
            if datagram && matches!(operation, SOCKET_ACCEPT | SOCKET_CONNECT_WAIT) {
                return Some([crate::EOPNOTSUPP, 0, 0, 0]);
            }
            if !datagram && matches!(operation, SOCKET_SENDTO | SOCKET_RECVFROM) {
                return Some([crate::EOPNOTSUPP, 0, 0, 0]);
            }
            if operation == SHUTDOWN {
                use crate::socket::{SHUT_RD, SHUT_RDWR, SHUT_WR};
                let [header, _, how, reserved] = request;
                let how = how as i32;
                if header != SHUTDOWN || reserved != 0 || !matches!(how, SHUT_RD | SHUT_WR | SHUT_RDWR) {
                    return Some([EINVAL, 0, 0, 0]);
                }
                let result = self.network.as_mut().ok_or(crate::ENODEV).and_then(|network| {
                    network.shutdown(handle, how != SHUT_WR, how != SHUT_RD)
                });
                return Some([result.err().unwrap_or(0), 0, 0, 0]);
            }
            let mut forced_nonblocking = false;
            let (action, timeout_kind, result) = if datagram {
                let transfer = &mut self.transfers[endpoint_slot];
                if transfer.endpoint != caller || transfer.process != process_id {
                    transfer.reset(&mut self.fs, &mut self.files);
                    transfer.endpoint = caller;
                    transfer.process = process_id;
                }
                let staged = transfer.pipe.internet_buffer();
                let Some(network) = self.network.as_mut() else { return Some([crate::ENODEV, 0, 0, 0]); };
                let (packet, dont_wait) = match network::DatagramRequest::prepare(
                    request, staged, |bytes| copy_input(caller, bytes), || network.endpoint(handle, true)
                        .map_err(|error| if error == crate::ENOTCONN { crate::EDESTADDRREQ } else { error }),
                ) {
                    Ok(result) => result,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                };
                forced_nonblocking = dont_wait;
                let result = packet.execute(&mut **network, handle, staged, |bytes| copy_output(caller, bytes));
                (InternetOperation::Datagram(packet), packet.end(), result)
            } else if network::StreamRequest::handles(operation) {
                let (stream, dont_wait) = match network::StreamRequest::parse(request) {
                    Ok(result) => result,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                };
                forced_nonblocking = dont_wait;
                let transfer = &mut self.transfers[endpoint_slot];
                if transfer.endpoint != caller || transfer.process != process_id {
                    transfer.reset(&mut self.fs, &mut self.files);
                    transfer.endpoint = caller;
                    transfer.process = process_id;
                }
                if let network::StreamRequest::Send { count, inline, .. } = stream {
                    if count != 0 {
                        let staged = transfer.pipe.internet_buffer();
                        if inline {
                            let bytes = [request[2].to_le_bytes(), request[3].to_le_bytes()];
                            staged[..count].copy_from_slice(&bytes.as_flattened()[..count]);
                        } else if let Err(errno) = copy_input(caller, &mut staged[..count]) {
                            return Some([errno, 0, 0, 0]);
                        }
                    }
                }
                let Some(network) = self.network.as_mut() else { return Some([crate::ENODEV, 0, 0, 0]); };
                let result = stream.execute(&mut **network, handle, transfer.pipe.internet_buffer(), |bytes| {
                    copy_output(caller, bytes)
                });
                (InternetOperation::Stream(stream), stream.end(), result)
            } else if operation == SOCKET_ACCEPT {
                let flags = (request[0] & !0xffff) >> SOCKET_ACCEPT_FLAGS_SHIFT;
                if flags & !SOCKET_FLAGS != 0 || !self.files.socket(index).is_listening() {
                    return Some([EINVAL, 0, 0, 0]);
                }
                let args = AcceptRequest { size: request[3] as usize, flags };
                let result = Self::accept_internet(
                    &mut process.descriptors, &mut self.files, &mut self.network, handle,
                    args, |bytes| copy_output(caller, bytes), || Ok(()),
                );
                (InternetOperation::Accept(args), End::Read, result)
            } else {
                if request[0] != operation {
                    return Some([EINVAL, 0, 0, 0]);
                }
                if operation == SOCKET_CONNECT {
                    let result = (|| {
                        let address = internet_address(request[3] as usize, |bytes| copy_input(caller, bytes))?;
                        self.network.as_mut().ok_or(crate::ENODEV)?.connect(handle, address)
                    })();
                    if let Err(errno) = result {
                        return Some([errno, 0, 0, 0]);
                    }
                }
                (InternetOperation::Connect, End::Write, Self::internet_connect_status(&mut self.network, handle))
            };
            if result[0] != action.pending_errno() || forced_nonblocking || self.files.is_nonblocking(file) {
                return Some(result);
            }
            let now = match (self.poll_clock)() {
                Ok(now) => now,
                Err(errno) => return Some([errno, 0, 0, 0]),
            };
            let expires = fixed_deadline.unwrap_or_else(|| {
                let timeout = self.files.socket_timeout(file, timeout_kind);
                (timeout != 0).then(|| now.saturating_add(timeout))
            });
            if expires.is_some_and(|expires| now >= expires) {
                return Some(result);
            }
            let transfer = &mut self.transfers[endpoint_slot];
            if transfer.endpoint != caller || transfer.process != process_id {
                transfer.reset(&mut self.fs, &mut self.files);
                transfer.endpoint = caller;
                transfer.process = process_id;
            }
            self.files.retain(file);
            transfer.internet_wait = Some(InternetWait {
                file, handle, operation: action, retry_at: now.saturating_add(INTERNET_POLL_US),
                expires,
            });
            self.pending_io |= 1 << endpoint_slot;
            return None;
        }
        let transfer = &mut self.transfers[endpoint_slot];
        if transfer.endpoint != caller || transfer.process != process_id {
            transfer.reset(&mut self.fs, &mut self.files);
            self.pending_fifo &= !(1 << endpoint_slot);
            self.pending_io &= !(1 << endpoint_slot);
            self.terminal_drainers &= !(1 << endpoint_slot);
            self.terminal_writers &= !(1 << endpoint_slot);
            self.terminal_waiters &= !(1 << endpoint_slot);
            self.terminal_reads[endpoint_slot].release(&mut self.files);
            transfer.endpoint = caller;
            transfer.process = process_id;
        }
        if operation == SOCKET_ACCEPT {
            let flags = (request[0] & !0xffff) >> SOCKET_ACCEPT_FLAGS_SHIFT;
            if flags & !SOCKET_FLAGS != 0 {
                return Some([EINVAL, 0, 0, 0]);
            }
            let listener = match process.descriptors.socket_index(fd) {
                Ok(index) => index,
                Err(errno) => return Some([errno, 0, 0, 0]),
            };
            let args = AcceptRequest { size: request[3] as usize, flags };
            let reply = Self::accept_socket(&mut process.descriptors, &mut self.files, listener, args,
                |bytes| copy_output(caller, bytes), || true);
            if reply.is_none() {
                let file = OpenFile::Socket(listener);
                let timeout = self.files.socket_timeout(file, End::Read);
                match crate::socket::timeout_deadline(timeout, self.poll_clock) {
                    Ok(deadline) => transfer.stream_deadline = deadline,
                    Err(errno) => return Some([errno, 0, 0, 0]),
                }
                self.files.retain(file);
                transfer.socket_wait = Some(SocketWait::Accept(listener, args));
                self.pending_io |= 1 << endpoint_slot;
            }
            return reply;
        }
        if request[0] == FILE_LOCK {
            return self.begin_lock(slot, endpoint_slot, request[1] as usize, request[3] as usize);
        }
        let prepared = if operation == SOCKET_SENDTO {
            transfer.pipe.reset(&mut self.files);
            let result = (|| {
                let [header, fd, _, aggregate] = request;
                let flags = ((header & !SOCKET_VECTOR) >> 16) as i32;
                if header & SOCKET_VECTOR == 0
                    || flags & !(MSG_NOSIGNAL | SOCKET_DONTWAIT | SOCKET_RIGHTS_MASK | SOCKET_SEND_EOR) != 0
                {
                    return Err(EINVAL);
                }
                let offered = ((flags & SOCKET_RIGHTS_MASK) >> SOCKET_RIGHTS_SHIFT) as usize;
                if offered > SCM_MAX_FD {
                    return Err(EINVAL);
                }
                let meta_len = DATAGRAM_PREFIX + offered * 4;
                let count = (aggregate as usize).checked_sub(meta_len).ok_or(EINVAL)?;
                if count > crate::socket::DATAGRAM_MAX {
                    return Err(crate::EMSGSIZE);
                }
                let index = process.descriptors.socket_index(fd)?;
                let socket = self.files.packet_id(index).ok_or(crate::EOPNOTSUPP)?;
                let connected = self.files.socket(index).kind == SocketKind::SeqPacket;
                let mut prefix = [0; DATAGRAM_METADATA_MAX];
                copy_input(caller, &mut prefix[..meta_len])?;
                let target = if connected {
                    self.files.packet_peer(index)?
                } else {
                    if flags & SOCKET_SEND_EOR != 0 {
                        return Err(crate::EOPNOTSUPP);
                    }
                    let address = UnixAddress::decode(prefix[1..DATAGRAM_PREFIX].get(..prefix[0] as usize).ok_or(EINVAL)?)?;
                    let inode = socket_inode(&self.files, index, &mut self.fs, &process.cwd, &process.credentials, &address)?;
                    self.files.datagram_target(inode)?
                };
                let rights = if offered == 0 { None } else {
                    Some(process.descriptors.resolve_rights(&prefix[DATAGRAM_PREFIX..meta_len])?)
                };
                let nonblocking = flags & SOCKET_DONTWAIT != 0 || self.files.is_nonblocking(OpenFile::Socket(index));
                Ok(transfer.pipe.prepare_sendto(socket, target, count, nonblocking, connected, rights,
                    |bytes| copy_input(caller, bytes)))
            })();
            match result {
                Ok(prepared) => prepared,
                Err(errno) => return Some([errno, 0, 0, 0]),
            }
        } else {
            transfer.pipe.prepare(request, &mut process.descriptors, &mut self.files, |bytes| copy_input(caller, bytes))
        };
        match prepared {
            PipeRequest::Io(io) => {
                if let Err(errno) = io.check_pty_access(&self.files, &mut self.fs, caller, false, self.terminal_control) {
                    return Some([errno, 0, 0, 0]);
                }
                // A restart must retain the kernel's one-use input grant.
                if let Err(errno) = transfer.pipe.stage_pty_write(io, operation, |bytes| copy_input(caller, bytes)) {
                    return Some([errno, 0, 0, 0]);
                }
                let reply = transfer.pipe.submit(&mut process.descriptors, &mut self.files, &mut self.fs, io, self.scratch, self.poll_clock, |bytes| {
                    copy_output(caller, bytes)
                });
                if let Some((index, end)) = io.completed_fifo_io(reply) {
                    self.fs.record_fifo_io(self.files.file(index).node, end);
                }
                if reply.is_none() {
                    transfer.pipe.hold_rights(&mut self.files);
                    if operation != PIPE_WRITE_CHUNK {
                        if let Ok(file) = process.descriptors.get(fd) {
                            transfer.pipe.hold(file, &mut self.files);
                        }
                    }
                    let deadline = if let Some(deadline) = fixed_deadline {
                        Ok(deadline)
                    } else {
                        let timeout = process.descriptors.get(request[1]).ok()
                            .map_or(0, |file| self.files.socket_timeout(file, io.end()));
                        crate::socket::timeout_deadline(timeout, self.poll_clock)
                    };
                    match deadline {
                        Ok(deadline) => transfer.stream_deadline = deadline,
                        Err(errno) => {
                            transfer.pipe.reset(&mut self.files);
                            return Some([errno, 0, 0, 0]);
                        }
                    }
                    self.pending_io |= 1 << endpoint_slot;
                } else {
                    transfer.pipe.release_hold(&mut self.files);
                }
                return reply;
            }
            PipeRequest::Reply(reply) => {
                if operation == SOCKETPAIR && reply[0] == 0 {
                    for fd in [reply[1], reply[2]] {
                        let socket = process.descriptors.socket_index(fd).expect("new socket descriptor");
                        self.files.socket(socket).network_group = self.uts.network(caller);
                    }
                }
                if operation==PIPE && reply[0]==0 {
                    if let Ok(OpenFile::Pipe(queue,_))=process.descriptors.get(reply[1]){
                        self.fs.proc_links.pipe_owner[queue]=(process.credentials.user.effective,process.credentials.group.effective);
                    }
                }
                return Some(reply)
            },
            PipeRequest::Other => (),
        }
        if matches!(operation, READ | READ_BUFFER | READ_VECTOR) {
            let file = process.descriptors.get(request[1]);
            if let Some((file, (readable, _))) =
                file.ok().and_then(|file| self.files.terminal_access(file).map(|access| (file, access)))
            {
                if !readable {
                    return Some([EBADF, 0, 0, 0]);
                }
                let nonblocking = self.files.is_nonblocking(file);
                return self.begin_terminal_read(endpoint_slot, request, file, nonblocking, put, || get(false));
            }
            if operation == READ {
                return Some(self.read_inline_file(file, (request[0] >> 16) as usize));
            }
        }
        let size_limit = FileSizeLimit::new(process.file_size.rlim_cur);
        let transfer = &mut self.transfers[endpoint_slot];
        let mut request_context = Request {
            image:&mut process.image,
            translate_ids: if process.credentials.private_user_namespace { self.translate_ids } else {
                |_, flags, ids| Ok(if flags & dcpu32_os_abi::process::IDS_TO_CANONICAL != 0 { ids }
                    else { ids.map(|id| if id == u32::MAX { 65534 } else { id }) })
            },
            identity_check: self.identity_check,
            capability_check: self.capability_check,
            may_exec_setid: self.may_exec_setid,
            uts: &self.uts,
            network_group: self.uts.network(caller),
            files: &mut self.files,
            descriptors: &mut process.descriptors,
            file_size: &mut process.file_size,
            size_limit,
            cwd: &mut process.cwd,
            credentials: &mut process.credentials,
            pathname: &mut transfer.pathname,
            exec: &mut transfer.exec,
            shared_exec_prepared: &mut self.shared_exec_prepared,
            fifo_wait: &mut transfer.fifo_wait,
            file_wait: &mut transfer.file_wait,
            process_pins,
            exec_caller: self.exec_caller,
            exec_staging: self.exec_staging,
            copy_caller: self.copy_caller,
            copy_input: self.copy_input,
            writable_mapping_leases: self.writable_mapping_leases,
            mapping_writes: file_mapping::MappingWrites {
                active: self.active_write_times,
                range: self.mapped_write_range,
                acknowledge: self.acknowledge_write_times,
            },
            vector_offset: self.vector_offset,
            foreground: self.foreground,
            terminal_control: self.terminal_control,
            terminal_session: self.terminal_session,
            terminal_signal: self.terminal_signal,
            terminal_access: self.terminal_access,
            terminal_output_line: self.terminal_output_line,
            terminal_uart_config: self.terminal_uart_config,
            terminal_events: self.terminal_events,
            scratch: self.scratch,
            terminal: &mut self.terminal,
            terminal_epoch: &mut self.terminal_epoch,
            output_wait: None,
            terminal_buffer: transfer.pipe.internet_buffer(),
            network: &mut self.network,
            fs: &mut self.fs,
        };
        if matches!(request[0], SOCKET_CONNECT | SOCKET_CONNECT_WAIT) {
            let [operation, fd, _, size] = request;
            let index = match request_context.descriptors.socket_index(fd) {
                Ok(index) => index,
                Err(errno) => return Some([errno, 0, 0, 0]),
            };
            let waiting = if operation == SOCKET_CONNECT {
                request_context.connect_socket(caller, index, size as usize, self.poll_clock)
            } else {
                match request_context.files.connect_result(index) {
                    None => Ok(true),
                    Some(Ok(())) => Ok(false),
                    Some(Err(errno)) => Err(errno),
                }
            };
            return match waiting {
                Ok(true) => {
                    self.files.retain(OpenFile::Socket(index));
                    transfer.socket_wait = Some(SocketWait::Connect(index));
                    self.pending_io |= 1 << endpoint_slot;
                    None
                }
                Ok(false) => Some([0; 4]),
                Err(errno) => Some([errno, 0, 0, 0]),
            };
        }
        let reply = request_context.dispatch(caller, request, put, get);
        if request_context.file_wait.is_some() {
            self.pending_io |= 1 << endpoint_slot;
            // A network peer can become ready without a local pipe operation.
            transfer.stream_deadline = if transfer.file_wait.is_some_and(|p| p.network(&mut self.files)) {
                (self.poll_clock)().ok().map(|t| t.saturating_add(INTERNET_POLL_US))
            } else { None };
            return None;
        }
        if request_context.fifo_wait.is_some() {
            self.pending_fifo |= 1 << endpoint_slot;
            return None;
        }
        match request_context.output_wait {
            Some(OutputWait::Write(write)) => {
                transfer.pipe.hold(write.file, &mut self.files);
                transfer.terminal_write = Some(write);
                self.terminal_writers |= 1 << endpoint_slot;
                None
            }
            Some(OutputWait::Drain(wait)) => {
                if let TerminalDrain::Pty { index, .. } = wait {
                    self.files.retain(OpenFile::Filesystem(index));
                }
                transfer.terminal_drain = Some(wait);
                self.terminal_drainers |= 1 << endpoint_slot;
                None
            }
            _ => Some(reply),
        }
    }

    #[cfg(test)]
    pub(crate) fn dispatch(
        &mut self, caller: u32, request: Message, put: impl FnMut(u8),
        get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        let reply = self.request(caller, request, put, get).expect("immediate reply");
        self.complete_shared_memory_reply(caller, caller, request, reply).expect("accepted reply");
        reply
    }

    /// Handle thread operations that consume the caller's IPC transaction on success.
    #[cfg(test)]
    pub fn thread_request(
        &mut self, caller: u32, request: Message,
        start: impl FnOnce(u32, Message) -> Result<(), u32>,
        exit: impl FnOnce(u32, u32) -> Result<(), u32>,
    ) -> Option<Result<(), u32>> {
        self.thread_request_for_process(caller, caller, request, |id, words| start(id, words).map(|()| id), exit)
    }

    pub fn thread_request_for_process(
        &mut self, caller: u32, process: u32, request: Message,
        start: impl FnOnce(u32, Message) -> Result<u32, u32>,
        exit: impl FnOnce(u32, u32) -> Result<(), u32>,
    ) -> Option<Result<(), u32>> {
        let [header, first, second, third] = request;
        match header & 0xffff {
            CLONE_THREAD_START => {
                let options=header>>16;
                if options & !31 != 0 || options & 8 != 0 && options & 4 == 0 { return Some(Err(EINVAL)); }
                let slot=task_slot(process)?;
                if options & 26 !=0 && !self.may_administer_uts(caller,slot) {return Some(Err(EPERM));}
                let net = if options & 16 != 0 {
                    match self.free_network_group() { Ok(group) => Some(group), Err(e) => return Some(Err(e)) }
                } else { None };
                let mount_group = if options & 8 != 0 {
                    match self.fs.mounts.copy_group(caller, &self.files) {
                        Ok(group) => Some(group),
                        Err(errno) => return Some(Err(errno)),
                    }
                } else { None };
                Some(start(caller,[first,second,third,dcpu32_os_abi::process::START_DETACHED | dcpu32_os_abi::process::START_LOCAL_TID]).map(|child| {
                    self.start_fd_member(caller,child,process);
                    self.start_fs_member(caller,child,process);
                    if options&4!=0 {self.unshare_fs(child,process);self.restore_fs();}
                    if options&1!=0 {self.unshare_fds(child,process); self.restore_fds();}
                    self.uts.inherit(caller,child,process); self.fs.mounts.inherit(caller, child, process);
                    if let Some(group) = net { self.start_network_group(child, process, group); }
                    if let Some(group) = mount_group { self.fs.mounts.assign(child, process, group); }
                    if options&2!=0 {self.uts.unshare(child,process,&self.files);}
                }))
            }
            THREAD_START => Some(start(caller, [first, second, third, header >> 16]).map(|child| {
                self.start_fd_member(caller, child, process);
                self.start_fs_member(caller,child,process);
                self.uts.inherit(caller,child,process); self.fs.mounts.inherit(caller, child, process);
            })),
            THREAD_EXIT if header != THREAD_EXIT || second != 0 || third != 0 => Some(Err(EINVAL)),
            THREAD_EXIT => Some(exit(caller, first).map(|()| self.thread_exited(caller, process))),
            _ => None,
        }
    }

    pub fn thread_exited(&mut self, caller: u32, process: u32) {
        self.cancel_linux(caller);
        if let Some(queues) = &mut self.named_queues {
            queues.thread_exited(caller);
        }
        self.exit_fd_member(caller, process);
        self.exit_fs_member(caller,process);
        if caller!=process {self.uts.exit(caller); self.fs.mounts.exit(caller);}
        if let Some(slot) = task_slot(caller) {
            if self.semaphore_sets.as_mut().is_some_and(|sets| sets.cancel(caller)) {
                self.pending_io &= !(1 << slot);
            }
            if self.has_pending_poll(caller) {
                self.clear_poll(slot);
            }
            let transfer = &mut self.transfers[slot];
            if transfer.endpoint == caller {
                transfer.reset(&mut self.fs, &mut self.files);
                self.pending_fifo &= !(1 << slot);
                self.pending_io &= !(1 << slot);
                self.terminal_drainers &= !(1 << slot);
                self.terminal_writers &= !(1 << slot);
                self.terminal_waiters &= !(1 << slot);
                self.terminal_reads[slot].release(&mut self.files);
                self.finish_file_releases();
            }
        }
    }

    fn reset_process_transfers(&mut self, pid: u32) {
        self.cancel_linux_process(pid);
        self.clear_process_polls(pid);
        if let Some(queues) = &mut self.named_queues {
            self.pending_io &= !queues.cancel_process(pid);
        }
        if let Some(queues) = &mut self.message_queues {
            self.pending_io &= !queues.cancel_process(pid);
        }
        if let Some(sets) = &mut self.semaphore_sets {
            self.pending_io &= !sets.cancel_process(pid);
        }
        for (endpoint_slot, transfer) in self.transfers.iter_mut().enumerate() {
            if transfer.process == pid {
                transfer.reset(&mut self.fs, &mut self.files);
                self.pending_fifo &= !(1 << endpoint_slot);
                self.pending_io &= !(1 << endpoint_slot);
                self.terminal_drainers &= !(1 << endpoint_slot);
                self.terminal_writers &= !(1 << endpoint_slot);
                self.terminal_waiters &= !(1 << endpoint_slot);
                self.terminal_reads[endpoint_slot].release(&mut self.files);
            }
        }
    }

    pub fn process_exited(&mut self, pid: u32) {
        if let Some(slot) = task_slot(pid) {
            if self.processes[slot].pid == pid {
                self.reset_process_transfers(pid);
                self.reset_fd_members(pid, None);
                self.files.locks.clear_process(pid);
                self.reset_fs_members(pid, None);
                self.uts.reset(pid,false); self.fs.mounts.reset(pid, false);
            }
            let process = &mut self.processes[slot];
            if process.pid == pid {
                process.trace = None;
                process.alive = false;
                if let Some(h)=process.image.take().and_then(Node::remote_handle){self.fs.release_remote(h);}
                process.descriptors.close_all(&mut self.files);
                if let Some(handle) = process.cwd.remote() {
                    self.fs.release_remote(handle);
                }
                process.cwd = WorkingDirectory::ROOT;
                if let Some(sets) = &mut self.semaphore_sets {
                    sets.process_exited(pid);
                }
                if let Some(service) = &mut self.shared_memory {
                    service.address_space_released(pid, process.credentials);
                }
                if let Some(queues) = &mut self.named_queues {
                    queues.close_all(slot, pid);
                }
                self.pending_io &= !(1 << slot);
                self.terminal_waiters &= !(1 << slot);
                self.terminal_writers &= !(1 << slot);
                self.terminal_drainers &= !(1 << slot);
                self.clear_poll(slot);
            }
        }
        self.finish_file_releases();
    }

    /// Detach a blocked IPC call before acknowledging the kernel event.
    pub fn cancel_io(&mut self, pid: u32) -> bool {
        let Some(slot) = task_slot(pid) else {
            return false;
        };
        if self.cancel_linux(pid) {return true;}
        if self.has_pending_poll(pid) {
            return self.clear_poll(slot);
        }
        if self.named_queues.as_mut().is_some_and(|queues| queues.cancel(pid))
            || self.message_queues.as_mut().is_some_and(|queues| queues.cancel(pid))
            || self.semaphore_sets.as_mut().is_some_and(|sets| sets.cancel(pid))
        {
            self.pending_io &= !(1 << slot);
            return true;
        }
        let transfer = &mut self.transfers[slot];
        if transfer.endpoint == pid {
            if transfer.terminal_write.take().is_some() {
                self.terminal_writers &= !(1 << slot);
                transfer.pipe.reset(&mut self.files);
                self.finish_file_releases();
                return true;
            }
            if self.terminal_waiters & (1 << slot) != 0 {
                self.terminal_waiters &= !(1 << slot);
                self.terminal_reads[slot].release(&mut self.files);
                self.finish_file_releases();
                return true;
            }
            if self.terminal_drainers & (1 << slot) != 0 {
                self.terminal_drainers &= !(1 << slot);
                if let Some(wait) = transfer.terminal_drain.take() {
                    wait.release(&mut self.files);
                }
                self.finish_file_releases();
                return true;
            }
            if let Some(wait) = transfer.file_wait.take() {
                wait.release(&mut self.files);
                transfer.stream_deadline = None;
                self.pending_io &= !(1 << slot);
                self.finish_file_releases();
                return true;
            }
            // Cancel the call, leaving any connection attempt attached to the socket.
            if transfer.clear_internet_wait(&mut self.files) || transfer.clear_socket_wait(&mut self.files) {
                self.pending_io &= !(1 << slot);
                self.finish_file_releases();
                return true;
            }
            if let Some(wait) = transfer.fifo_wait.take() {
                self.pending_fifo &= !(1 << slot);
                wait.cancel(&mut self.files);
                self.finish_file_releases();
                return true;
            }
            if transfer.clear_lock_wait(&mut self.files) {
                self.pending_io &= !(1 << slot);
                self.finish_file_releases();
                return true;
            }
            if transfer.pipe.pending().is_some() {
                self.pending_io &= !(1 << slot);
                transfer.pipe.reset(&mut self.files);
                transfer.stream_deadline = None;
                self.finish_file_releases();
                return true;
            }
        }
        false
    }

    #[inline]
    pub fn waits_for_terminal(&self) -> bool {
        self.terminal_waiters != 0
    }

    #[inline]
    pub fn watches_terminal(&self) -> bool {
        self.waits_for_terminal() || self.terminal_pollers != 0 || self.monitors_terminal_input() || self.epoll_watches_terminal() || self.ring_watches_terminal()
    }

    pub fn monitors_terminal_input(&self) -> bool {
        self.terminal.monitors_signals() || self.terminal.monitors_flow()
    }

    pub fn record_console_input(&mut self, time: Timespec) {
        self.fs.console_atime = time;
    }

    pub fn record_uart_errors(&mut self, errors: u32) {
        self.terminal.record_uart_errors(errors);
    }

    pub fn service_terminal_handshake(&mut self) -> Result<(), u32> {
        if let Some(owner @ OpenFile::Console(..)) = self.files.terminal_handshake_owner {
            if !self.processes.iter().any(|process| process.descriptors.contains(owner)) {
                self.files.terminal_handshake_owner = None;
            }
        }
        if self.files.terminal_handshake_owner.is_none() {
            self.terminal.set_input_handshake(0, 0, 0, self.terminal_output_line)
        } else {
            self.terminal.service_input_handshake(self.terminal_output_line)
        }
    }

    pub fn poll_terminal(&mut self, get: impl FnMut() -> Result<Option<u8>, u32>) -> Result<(), u32> {
        self.terminal.poll_input(get)
    }

    pub fn take_terminal_signal(&mut self) -> Option<i32> {
        self.terminal.take_signal()
    }

    fn read_inline_file(&mut self, file: Result<OpenFile, u32>, count: usize) -> Message {
        if count > INLINE {
            return [EINVAL, 0, 0, 0];
        }
        let mut bytes = [0; INLINE];
        let output = &mut bytes[..count];
        let result = file.and_then(|file| match file {
            OpenFile::Console(..) | OpenFile::Pipe(..) | OpenFile::Socket(_) => Err(EBADF),
            OpenFile::Filesystem(index) => {
                let description = *self.files.file_ref(index);
                if !description.can_read() {
                    return Err(EBADF);
                }
                let read = self.mapping_writes().read(&self.files, &mut self.fs, description, description.offset, output)?;
                self.files.file(index).offset += read as u64;
                Ok(read as u32 | READ_REGULAR)
            }
        });
        match result {
            Ok(count) => read_reply(count, bytes),
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn accept_socket(
        descriptors: &mut Descriptors, files: &mut OpenFiles, listener: usize, args: AcceptRequest,
        copy: impl FnOnce(&[u8]) -> Result<(), u32>,
        admit: impl FnOnce() -> bool,
    ) -> Option<Message> {
        descriptors.accept(listener, args.flags, files, |address| {
            let count = args.size.min(address.len());
            if count == 0 { Ok(()) } else { copy(&address[..count]) }
        }, admit).map(|result| match result {
            Ok((fd, len)) => [0, fd, len, 0],
            Err(errno) => [errno, 0, 0, 0],
        })
    }

    fn internet_connect_status(network: &mut Option<&mut dyn NetworkPort>, handle: u8) -> Message {
        let status = network.as_mut().ok_or(crate::ENODEV)
            .and_then(|network| network.connect_status(handle));
        [status.unwrap_or_else(|errno| errno), 0, 0, 0]
    }

    fn accept_internet(
        descriptors: &mut Descriptors, files: &mut OpenFiles, network: &mut Option<&mut dyn NetworkPort>,
        handle: u8, args: AcceptRequest, mut copy: impl FnMut(&[u8]) -> Result<(), u32>,
        mut admit: impl FnMut() -> Result<(), u32>,
    ) -> Message {
        let Some(network) = network else { return [crate::ENODEV, 0, 0, 0]; };
        let mut length = 0;
        let result = descriptors.internet_socket(SocketKind::Stream, args.flags, files, || {
            network.accept(handle, &mut |peer| {
                admit()?;
                crate::socket::with_internet_bytes(peer, |bytes| {
                    length = bytes.len() as u32;
                    let count = args.size.min(bytes.len());
                    if count == 0 { Ok(()) } else { copy(&bytes[..count]) }
                })
            })
        });
        match result {
            Ok(fd) => [0, fd, length, 0],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    pub fn io_deadline(&self) -> Option<u64> {
        self.poll_deadline().into_iter().chain(self.linux_deadline(false)).chain(self.ring_network_deadline()).chain(self.files.connect_deadline())
            .chain(self.terminal_deadline()).chain(self.pty_read_deadline()).chain(self.mapping_release_deadline)
            .chain(self.mapping_write_deadline).chain(self.socket_io_deadline()).min()
    }

    pub fn realtime_io_deadline(&self) -> Option<u64> {
        self.named_queues.as_ref().and_then(|queues|queues.deadline()).into_iter().chain(self.linux_deadline(true)).min()
    }

    fn pty_read_deadline(&self) -> Option<u64> {
        let mut pending = self.pending_io;
        let mut earliest = None;
        while pending != 0 {
            let slot = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if let Some(deadline) = self.transfers[slot].pipe.pty_deadline() {
                earliest = Some(earliest.map_or(deadline, |other: u64| other.min(deadline)));
            }
        }
        earliest
    }

    fn socket_io_deadline(&self) -> Option<u64> {
        let mut pending = self.pending_io;
        let mut earliest = None;
        while pending != 0 {
            let slot = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            let transfer = &self.transfers[slot];
            let internet = transfer.internet_wait.map(|wait| {
                wait.expires.map_or(wait.retry_at, |expires| expires.min(wait.retry_at))
            });
            for deadline in [transfer.stream_deadline, internet].into_iter().flatten() {
                earliest = Some(earliest.map_or(deadline, |other: u64| other.min(deadline)));
            }
        }
        earliest
    }

    pub fn is_socket_io_deadline(&self, deadline: Option<u64>) -> bool {
        deadline.is_some_and(|deadline| {
            self.socket_io_deadline() == Some(deadline) || self.files.has_timed_connect_deadline(deadline)
        })
    }

    pub fn next_pipe_reply(&mut self) -> Option<(u32, Message)> {
        self.next_pipe_completion(false)
    }

    pub fn next_pipe_deadline_reply(&mut self) -> Option<(u32, Message)> {
        self.next_pipe_completion(true)
    }

    fn next_pipe_completion(&mut self, deadline_event: bool) -> Option<(u32, Message)> {
        let transfers = &self.transfers;
        let cpu_client = self.deferred_cpu_client;
        let pending_io = self.pending_io;
        if let Some(slot) = self.files.advance_connects(self.poll_clock, |socket| {
            let mut pending = pending_io;
            let mut has_waiter = false;
            while pending != 0 {
                let slot = pending.trailing_zeros() as usize;
                pending &= pending - 1;
                let transfer = &transfers[slot];
                if matches!(transfer.socket_wait, Some(SocketWait::Connect(index)) if index == socket) {
                    has_waiter = true;
                    if cpu_client(transfer.endpoint) {
                        return Ok(Some(slot));
                    }
                }
            }
            if has_waiter { Err(()) } else { Ok(None) }
        }) {
            let transfer = &mut self.transfers[slot];
            let Some(SocketWait::Connect(index)) = transfer.socket_wait else { unreachable!() };
            let result = self.files.connect_result(index).expect("completed connection attempt");
            let caller = transfer.endpoint;
            transfer.clear_socket_wait(&mut self.files);
            self.pending_io &= !(1 << slot);
            self.next_pending = (slot + 1) % MAX_TASKS;
            self.finish_file_releases();
            return Some((caller, [result.err().unwrap_or(0), 0, 0, 0]));
        }
        if self.pending_io | self.pending_fifo == 0 {
            return None;
        }
        let copy_output = self.copy_caller;
        if let Some((slot, caller, reply)) = self.named_queues.as_mut()
            .and_then(|queues| queues.resume_next(self.pending_io, copy_output))
        {
            self.pending_io &= !(1 << slot);
            self.next_pending = (slot + 1) % MAX_TASKS;
            return Some((caller, reply));
        }
        let mut now = None;
        for i in 0..MAX_TASKS {
            let slot = (self.next_pending + i) % MAX_TASKS;
            if self.pending_fifo & (1 << slot) != 0 {
                let transfer = &mut self.transfers[slot];
                if transfer.fifo_wait.as_ref().is_some_and(|wait| wait.ready(&self.files))
                    && (self.deferred_cpu_client)(transfer.endpoint)
                {
                    let wait = transfer.fifo_wait.take().unwrap();
                    self.pending_fifo &= !(1 << slot);
                    let endpoint = transfer.endpoint;
                    let pid=transfer.process;
                    let limit=self.processes[task_slot(pid).unwrap()].descriptors.open_limit();
                    let process = &mut self.processes[self.fd_groups.storage(endpoint, pid)];
                    let reply = match process.descriptors.as_caller(pid,limit,|desc|wait.complete(desc,&mut self.files)) {
                        Ok(fd) => [0, fd, 0, 0],
                        Err(errno) => [errno, 0, 0, 0],
                    };
                    self.next_pending = (slot + 1) % MAX_TASKS;
                    self.finish_file_releases();
                    return Some((endpoint, reply));
                }
            }
            if self.pending_io & (1 << slot) == 0 {
                continue;
            }
            if let Some(wait) = self.transfers[slot].file_wait {
                let task = &self.transfers[slot];
                let (caller, pid) = (task.endpoint, task.process);
                if !wait.ready(&mut self.files, &mut self.network) || !(self.deferred_cpu_client)(caller) {
                    let deadline = &mut self.transfers[slot].stream_deadline;
                    if let Some(at) = deadline.filter(|_| deadline_event) {
                        *deadline = (*now.get_or_insert_with(self.poll_clock)).ok()
                            .map(|time| if time >= at { time.saturating_add(INTERNET_POLL_US) } else { at });
                    }
                    continue;
                }
                self.activate_fds(caller, pid);
                let reply = self.dispatch_request(caller, pid, [FILE_TRANSFER,0,0,32], |_| {}, |_| Ok(None));
                self.restore_fds();
                if let Some(reply) = reply {
                    self.transfers[slot].stream_deadline = None;
                    self.pending_io &= !(1 << slot);
                    self.next_pending = (slot + 1) % MAX_TASKS;
                    self.finish_file_releases();
                    return Some((caller, reply));
                }
                (self.deferred_cpu_client)(0);
                continue;
            }
            let transfer = &mut self.transfers[slot];
            if let Some(wait) = transfer.lock_wait {
                let caller = transfer.endpoint;
                if self.files.locks.conflicts(wait.request).next().is_some()
                    || !(self.deferred_cpu_client)(caller)
                {
                    continue;
                }
                if let Some(reply) = locks::resume(&mut self.files.locks, wait.request, || copy_output(caller, &[0])) {
                    transfer.clear_lock_wait(&mut self.files);
                    self.pending_io &= !(1 << slot);
                    self.next_pending = (slot + 1) % MAX_TASKS;
                    self.finish_file_releases();
                    return Some((caller, reply));
                }
                (self.deferred_cpu_client)(0);
                continue;
            }
            if self.named_queues.as_ref().is_some_and(|queues| queues.has_wait(slot)) {
                continue;
            }
            if let Some(queues) = &mut self.message_queues {
                if let Some((caller, process)) = queues.waiting(slot) {
                    let Some(owner) = task_slot(process).map(|slot| &self.processes[slot])
                        .filter(|owner| owner.pid == process)
                    else {
                        queues.cancel(caller);
                        self.pending_io &= !(1 << slot);
                        continue;
                    };
                    let mut bound = false;
                    let reply = queues.resume(slot, owner.credentials, || {
                        bound = (self.deferred_cpu_client)(caller);
                        bound
                    }, copy_output);
                    if let Some(reply) = reply {
                        self.pending_io &= !(1 << slot);
                        self.next_pending = (slot + 1) % MAX_TASKS;
                        return Some((caller, reply));
                    }
                    if bound {
                        (self.deferred_cpu_client)(0);
                    }
                    continue;
                }
            }
            if let Some(sets) = &mut self.semaphore_sets {
                if let Some((caller, process)) = sets.waiting(slot) {
                    let Some(owner) = task_slot(process).map(|slot| &self.processes[slot])
                        .filter(|owner| owner.pid == process)
                    else {
                        sets.cancel(caller);
                        self.pending_io &= !(1 << slot);
                        continue;
                    };
                    let mut bound = false;
                    let reply = sets.resume(slot, owner.credentials, || {
                        bound = (self.deferred_cpu_client)(caller);
                        bound
                    }, copy_output);
                    if let Some(reply) = reply {
                        self.pending_io &= !(1 << slot);
                        self.next_pending = (slot + 1) % MAX_TASKS;
                        return Some((caller, reply));
                    }
                    if bound {
                        (self.deferred_cpu_client)(0);
                    }
                    continue;
                }
            }
            if let Some(wait) = transfer.internet_wait.as_mut() {
                let caller = transfer.endpoint;
                let mut selected = None;
                let mut admit = || *selected.get_or_insert_with(|| (self.deferred_cpu_client)(caller));
                let reply = match *now.get_or_insert_with(self.poll_clock) {
                    Ok(now) => {
                        let expired = wait.expires.is_some_and(|expires| now >= expires);
                        if !expired && now < wait.retry_at {
                            continue;
                        }
                        let ready = match wait.operation {
                            InternetOperation::Datagram(network::DatagramRequest::Send { peer, count }) => {
                                Some(expired || self.network.as_mut().is_none_or(|network| {
                                    network.datagram_send_ready(wait.handle, peer, count) != Err(crate::EAGAIN)
                                }))
                            }
                            operation => operation.readiness_mask().map(|mask| {
                                expired || self.network.as_mut().is_none_or(|network| {
                                    network.events(wait.handle).map_or(true, |events| events & mask != 0)
                                })
                            }),
                        };
                        if let Some(ready) = ready {
                            // Accept still checks descriptor availability when the listen queue is empty.
                            if !ready && !matches!(wait.operation, InternetOperation::Accept(_)) {
                                wait.retry_at = now.saturating_add(INTERNET_POLL_US);
                                continue;
                            }
                            if ready && !admit() {
                                continue;
                            }
                        }
                        let mut interrupted = false;
                        let reply = match wait.operation {
                            InternetOperation::Accept(args) => {
                                let pid=transfer.process;
                                let limit=self.processes[task_slot(pid).unwrap()].descriptors.open_limit();
                                let process = &mut self.processes[self.fd_groups.storage(caller, pid)];
                                process.descriptors.as_caller(pid,limit,|desc|Self::accept_internet(
                                    desc, &mut self.files, &mut self.network,
                                    wait.handle, args, |bytes| {
                                        let result = copy_output(caller, bytes);
                                        interrupted = result == Err(crate::EAGAIN);
                                        result
                                    },
                                    || if admit() { Ok(()) } else { Err(crate::EAGAIN) },
                                ))
                            }
                            InternetOperation::Connect => Self::internet_connect_status(&mut self.network, wait.handle),
                            InternetOperation::Datagram(packet) => match self.network.as_mut() {
                                Some(network) => packet.execute(&mut **network, wait.handle, transfer.pipe.internet_buffer(), |bytes| {
                                    let result = copy_output(caller, bytes);
                                    interrupted = result == Err(crate::EAGAIN);
                                    result
                                }),
                                None => [crate::ENODEV, 0, 0, 0],
                            },
                            InternetOperation::Stream(stream) => match self.network.as_mut() {
                                Some(network) => stream.execute(&mut **network, wait.handle, transfer.pipe.internet_buffer(), |bytes| {
                                    let result = copy_output(caller, bytes);
                                    interrupted = result == Err(crate::EAGAIN);
                                    result
                                }),
                                None => [crate::ENODEV, 0, 0, 0],
                            },
                        };
                        if interrupted || (!expired && reply[0] == wait.operation.pending_errno()) {
                            if selected == Some(true) {
                                (self.deferred_cpu_client)(0);
                            }
                            wait.retry_at = now.saturating_add(INTERNET_POLL_US);
                            continue;
                        }
                        reply
                    }
                    Err(errno) => [errno, 0, 0, 0],
                };
                if !admit() {
                    continue;
                }
                transfer.clear_internet_wait(&mut self.files);
                self.pending_io &= !(1 << slot);
                self.next_pending = (slot + 1) % MAX_TASKS;
                self.finish_file_releases();
                return Some((caller, reply));
            }
            let pending_stream = transfer.pipe.pending();
            let task_wait = pending_stream.is_some() || transfer.socket_wait.is_some();
            let process_slot = if task_wait { self.fd_groups.storage(transfer.endpoint, transfer.process) } else { slot };
            let pid=if task_wait {transfer.process} else {self.processes[slot].pid};
            let limit=self.processes[if task_wait {task_slot(pid).unwrap()} else {slot}].descriptors.open_limit();
            let process = &mut self.processes[process_slot];
            let caller = if task_wait { transfer.endpoint } else { process.pid };
            let mut interrupted_copy = false;
            let mut copy = |pid, bytes: &[u8]| {
                let result = copy_output(pid, bytes);
                interrupted_copy = result == Err(crate::EAGAIN);
                result
            };
            let mut bound = false;
            let reply = if let Some(io) = pending_stream {
                if io.local_completion_ready(&transfer.pipe, &mut self.files, self.scratch.len()) {
                    if !(self.deferred_cpu_client)(caller) {
                        continue;
                    }
                    bound = true;
                }
                let mut admit = || {
                    if !bound {
                        bound = (self.deferred_cpu_client)(caller);
                    }
                    bound
                };
                let reply = match io.check_pty_access(&self.files, &mut self.fs, caller, true, self.terminal_control) {
                    Ok(()) => process.descriptors.as_caller(pid,limit,|desc|transfer.pipe.resume(desc, &mut self.files, &mut self.fs,
                        self.scratch, self.poll_clock, |bytes| copy(caller, bytes), &mut admit)),
                    Err(crate::EAGAIN) => {
                        transfer.pipe.suspend_pty_timer();
                        continue;
                    }
                    Err(errno) => admit().then_some([errno, 0, 0, 0]),
                };
                if let Some((index, end)) = io.completed_fifo_io(reply) {
                    self.fs.record_fifo_io(self.files.file(index).node, end);
                }
                reply
            } else {
                match transfer.socket_wait {
                    Some(SocketWait::Accept(listener, args)) => {
                        process.descriptors.as_caller(pid,limit,|desc|Self::accept_socket(desc, &mut self.files, listener, args,
                            |bytes| copy(caller, bytes), || {
                                bound = (self.deferred_cpu_client)(caller);
                                bound
                            }))
                    }
                    Some(SocketWait::Connect(index)) => {
                        if self.files.connecting(index) || !(self.deferred_cpu_client)(caller) {
                            continue;
                        }
                        self.files.connect_result(index).map(|result| [result.err().unwrap_or(0), 0, 0, 0])
                    }
                    None => None,
                }
            };
            let reply = reply.filter(|_| !(transfer.socket_wait.is_some() && interrupted_copy));
            let reply = reply.or_else(|| {
                let deadline = transfer.stream_deadline.filter(|_| deadline_event && !interrupted_copy)?;
                let errno = match *now.get_or_insert_with(self.poll_clock) {
                    Ok(now) if now < deadline => return None,
                    Ok(_) => crate::EAGAIN,
                    Err(errno) => errno,
                };
                (bound || (self.deferred_cpu_client)(caller)).then_some([errno, 0, 0, 0])
            });
            if let Some(reply) = reply {
                if pending_stream.is_some() {
                    transfer.pipe.reset(&mut self.files);
                    transfer.stream_deadline = None;
                } else {
                    transfer.clear_socket_wait(&mut self.files);
                }
                self.pending_io &= !(1 << slot);
                self.next_pending = (slot + 1) % MAX_TASKS;
                self.finish_file_releases();
                return Some((caller, reply));
            }
            if bound {
                (self.deferred_cpu_client)(0);
            }
        }
        None
    }

    fn fork(&mut self, parent: usize, caller: u32, [_, sharing, entry, top]: Message) -> Result<u32, u32> {
        let flags = sharing & (crate::linux_process::CLONE_SIGHAND | crate::linux_process::CLONE_VM | crate::linux_process::CLONE_NEWPID | crate::linux_process::CLONE_NEWUSER);
        let child = (self.fork_caller)(caller, [flags, entry, top, top])?;
        let slot = task_slot(child).ok_or(EINVAL)?;
        if slot == SERVER_SLOT || slot == parent || child <= self.processes[slot].pid {
            return Err(EINVAL);
        }
        let share_files=sharing & crate::linux_process::CLONE_FILES!=0;
        let descriptors=if share_files {self.processes[parent].descriptors.empty_for_child(child)} else {self.processes[parent].descriptors.inherited(&mut self.files,child)};
        let table=if share_files {self.fd_groups.logical(caller,self.processes[parent].pid)} else {slot};
        self.fd_groups.register(child,child,table);
        let share_fs=sharing & crate::linux_process::CLONE_FS!=0;
        let table=if share_fs {self.fs_groups.logical(caller,self.processes[parent].pid)} else {slot};
        self.fs_groups.register(child,child,table);
        let cwd = if share_fs {WorkingDirectory::ROOT} else {self.processes[parent].cwd};
        if let Some(handle) = cwd.remote() {
            self.fs.retain_cwd(handle);
        }
        let image=self.processes[parent].image;
        if let Some(h)=image.and_then(Node::remote_handle){self.fs.retain_cwd(h);}
        let mut credentials = self.processes[parent].credentials;
        credentials.private_user_namespace |= sharing & crate::linux_process::CLONE_NEWUSER != 0;
        let file_size = self.processes[parent].file_size;
        let old = &mut self.processes[slot];
        old.descriptors.close_all(&mut self.files);
        if let Some(handle) = old.cwd.remote() {
            self.fs.release_remote(handle);
        }
        self.uts.inherit(caller,child,child); self.fs.mounts.inherit(caller, child, child);
        if let Some(h)=core::mem::replace(&mut old.image,image).and_then(Node::remote_handle){self.fs.release_remote(h);}
        old.trace = None;
        old.pid = child;
        old.alive = true;
        old.descriptors = descriptors;
        old.file_size = file_size;
        old.cwd = cwd;
        old.credentials = credentials;
        self.transfers[slot].reset(&mut self.fs, &mut self.files);
        self.pending_fifo &= !(1 << slot);
        self.pending_io &= !(1 << slot);
        self.terminal_waiters &= !(1 << slot);
        self.terminal_reads[slot].release(&mut self.files);
        self.terminal_writers &= !(1 << slot);
        self.terminal_drainers &= !(1 << slot);
        self.clear_poll(slot);
        Ok(child)
    }
}

#[derive(Clone, Copy)]
enum FileTarget {
    Descriptor(u32),
    Pinned(u32),
}

impl FileTarget {
    fn resolve(self, descriptors: &Descriptors) -> Result<OpenFile, u32> {
        match self {
            Self::Descriptor(fd) => descriptors.get(fd),
            Self::Pinned(key) => descriptors.pinned_file(key),
        }
    }
}

// The reference held by an outstanding request prevents this slot from being reused.
fn io_description(file: OpenFile) -> u32 {
    match file {
        OpenFile::Filesystem(index) => index as u32 + 1,
        _ => 0,
    }
}

/// A request can modify only its caller's file table and shared devices.
struct Request<'a, 'ram, D: BlockDevice> {
    image:&'a mut Option<Node>,
    translate_ids: fn(u32, u32, [u32; 3]) -> Result<[u32; 3], u32>,
    identity_check: fn(u32, u32, bool, u32) -> bool,
    capability_check: fn(u32, u32, u32) -> bool,
    may_exec_setid: fn(u32, u32, u32) -> bool,
    uts: &'a uts::UtsNamespaces,
    network_group: usize,
    files: &'a mut OpenFiles,
    descriptors: &'a mut Descriptors,
    file_size: &'a mut Rlimit,
    size_limit: FileSizeLimit,
    cwd: &'a mut WorkingDirectory,
    credentials: &'a mut Credentials,
    pathname: &'a mut Pathname,
    exec: &'a mut ExecTransfer,
    shared_exec_prepared: &'a mut Option<u32>,
    fifo_wait: &'a mut Option<FifoOpenWait>,
    file_wait: &'a mut Option<file_transfer::Pending>,
    process_pins: TmpPins,
    exec_caller: fn(u32, &[u8], &[u8]) -> Result<(), u32>,
    exec_staging: ExecStaging,
    copy_caller: fn(u32, &[u8]) -> Result<(), u32>,
    copy_input: fn(u32, &mut [u8]) -> Result<(), u32>,
    writable_mapping_leases: fn(u64) -> Result<u64, u32>,
    mapping_writes: file_mapping::MappingWrites,
    vector_offset: fn(u32, bool) -> Result<i64, u32>,
    foreground: fn(u32, u32) -> Result<u32, u32>,
    terminal_control: fn(u32, Message) -> Result<Message, u32>,
    terminal_session: fn(u32) -> Result<u32, u32>,
    terminal_signal: fn(i32) -> bool,
    terminal_access: fn(u32, i32) -> Result<(), u32>,
    terminal_output_line: fn(TerminalOutputLine, bool) -> Result<(), u32>,
    terminal_uart_config: fn(u32),
    terminal_events: fn(bool) -> Result<(u32, u32), u32>,
    scratch: &'a mut [u8],
    terminal: &'a mut Terminal,
    terminal_epoch: &'a mut Option<u64>,
    output_wait: Option<OutputWait>,
    terminal_buffer: &'a mut [u8],
    network: &'a mut Option<&'ram mut dyn NetworkPort>,
    fs: &'a mut FileSystem<'ram, D>,
}

impl<D: BlockDevice> Request<'_, '_, D> {
    fn dispatch(
        &mut self,
        caller: u32,
        request: Message,
        mut put: impl FnMut(u8),
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Message {
        let [header, fd, lo, hi] = request;
        let count = (header >> 16) as usize;
        let result = match header & 0xffff {
            WRITE => self.descriptors.get(fd).and_then(|file| {
                if count > INLINE {
                    return Err(EINVAL);
                }
                let bytes = [lo.to_le_bytes(), hi.to_le_bytes()];
                let input = &bytes.as_flattened()[..count];
                if let Some((_, writable)) = self.files.terminal_access(file) {
                    if !writable {
                        return Err(EBADF);
                    }
                    if self.can_write_terminal(caller, file, count)? {
                        let handle = self.files.terminal_handle(file);
                        return Self::send_terminal(self.fs, self.terminal, handle, input, &mut put);
                    }
                    self.terminal_buffer[..count].copy_from_slice(input);
                    self.output_wait = Some(OutputWait::Write(TerminalWrite { file, count }));
                    return Ok(0);
                }
                match file {
                    OpenFile::Filesystem(index) => Self::write_file(
                        self.fs, self.files.file(index), input, &mut self.size_limit,
                    ),
                    _ => Err(EBADF),
                }
            }),
            FILE_TRANSFER if header == FILE_TRANSFER && hi == 32 => return self.file_transfer(caller),
            op @ (GETUID | GETEUID | GETGID | GETEGID) => {
                let group = matches!(op, GETGID | GETEGID);
                let ids = if group { self.credentials.group } else { self.credentials.user };
                let effective = matches!(op, GETEUID | GETEGID);
                (self.translate_ids)(caller, if group { 7 } else { 0 }, ids.values())
                    .map(|values| values[effective as usize])
            }
            op @ (GETRESUID | GETRESGID) if [header, fd, lo, hi] == [op, 0, 0, 0] => {
                let identity = if op == GETRESUID { self.credentials.user } else { self.credentials.group };
                return match (self.translate_ids)(caller, if op == GETRESGID { 7 } else { 0 }, identity.values()) {
                    Ok([real, effective, saved]) => [0, real, effective, saved],
                    Err(error) => [error, 0, 0, 0],
                };
            }
            op @ (SETRESUID | SETRESGID | SETUID | SETEUID | SETGID | SETEGID) if header == op => {
                self.set_identity(caller, op, [fd, lo, hi]).map(|()| 0)
            }
            op @ (SETREUID | SETREGID) if header == op && hi == 0 => {
                self.set_identity(caller, op, [fd, lo, hi]).map(|()| 0)
            }
            STARTUP_IDS_MATCH if [header, fd, lo, hi] == [STARTUP_IDS_MATCH, 0, 0, 0] => {
                Ok(u32::from(self.credentials.startup_ids_match()))
            }
            GETGROUPS if header == GETGROUPS => self.getgroups(caller, hi as usize),
            SETGROUPS if header == SETGROUPS => self.setgroups(caller, hi as usize).map(|()| 0),
            GETRLIMIT if [header, fd, lo, hi] == [GETRLIMIT, RLIMIT_NOFILE as u32, 0, 0] => {
                let Rlimit { rlim_cur, rlim_max } = self.descriptors.open_limit();
                return [0, rlim_cur, rlim_max, 0];
            }
            SETRLIMIT if header == SETRLIMIT && fd == RLIMIT_NOFILE as u32 => {
                let allowed = hi <= self.descriptors.open_limit().rlim_max ||
                    (self.capability_check)(caller, dcpu32_os_abi::capability::SYS_RESOURCE, self.credentials.user.effective);
                self.descriptors.set_open_limit(Rlimit { rlim_cur: lo, rlim_max: hi }, allowed).map(|()| 0)
            }
            GETRLIMIT if [header, fd, lo, hi] == [GETRLIMIT, RLIMIT_FSIZE as u32, 0, 0] => {
                let Rlimit { rlim_cur, rlim_max } = *self.file_size;
                return [0, rlim_cur, rlim_max, 0];
            }
            SETRLIMIT if header == SETRLIMIT && fd == RLIMIT_FSIZE as u32 => {
                let requested = Rlimit { rlim_cur: lo, rlim_max: hi };
                let allowed = hi <= self.file_size.rlim_max ||
                    (self.capability_check)(caller, dcpu32_os_abi::capability::SYS_RESOURCE, self.credentials.user.effective);
                self.file_size.validate_change(requested, allowed).map(|()| {
                    *self.file_size = requested;
                    0
                })
            }
            GETRLIMIT | SETRLIMIT => Err(EINVAL),
            SOCKET if header == SOCKET => self.create_socket(fd as i32, lo as i32, hi as i32),
            NETWORK_INTERFACE if header == NETWORK_INTERFACE && fd == 0 => {
                self.network_interface(caller, hi as usize)
            }
            SOCKET_DISCONNECT if header == SOCKET_DISCONNECT && lo == 0 && hi == 0 => {
                self.descriptors.socket_index(fd).and_then(|index| self.files.connect_datagram(index, None)).map(|()| 0)
            }
            SOCKET_BIND if header == SOCKET_BIND => self.bind_socket(caller, fd, hi as usize).map(|()| 0),
            SOCKET_LISTEN if header == SOCKET_LISTEN => self.listen_socket(fd, lo as i32),
            SOCKET_GETOPT if header == SOCKET_GETOPT => return socket_value_reply(self.socket_option(fd, lo as i32, hi as i32)),
            SOCKET_SETOPT => self.descriptors.socket_index(fd).and_then(|index| {
                self.internet_option(index, (header >> 16) as i32, lo as i32, Some(hi as i32)).map(|_| 0)
            }),
            operation @ (SOCKET_IPV4_MEMBERSHIP | SOCKET_IPV6_MEMBERSHIP) => {
                self.multicast_membership(caller, fd, operation, (header >> 16) as i32, hi as usize).map(|()| 0)
            }
            SOCKET_SET_TIMEOUT => self.descriptors.socket_index(fd).and_then(|index| {
                let duration = u64::from(lo) | (u64::from(hi) << 32);
                self.files.socket(index).set_timeout((header >> 16) as i32, duration).map(|()| 0)
            }),
            SOCKET_NAME | SOCKET_PEER if header == (header & 0xffff) => {
                self.socket_name(caller, fd, hi as usize, header == SOCKET_PEER)
            }
            SHUTDOWN if header == SHUTDOWN => self.descriptors.shutdown(fd, lo as i32, self.files),
            DUP2 => self.descriptors.dup2(fd, lo, self.files),
            DUP3 => self.descriptors.dup3(fd, lo, hi, self.files),
            MEMFD_CREATE if header == MEMFD_CREATE => self.create_memfd(caller, fd, hi as usize),
            FCNTL if matches!(lo, crate::memfd::F_ADD_SEALS | crate::memfd::F_GET_SEALS) => self.file_seals(fd, lo, hi),
            FCNTL => self.fcntl(fd, lo, hi),
            IO_PIN if header == IO_PIN && matches!(lo, 0 | IO_PIN_FOR_SYNC) && hi == 0 => {
                return match self.pin_file_for_io(fd, lo == IO_PIN_FOR_SYNC) {
                    Ok((key, description)) => [0, key, description, 0],
                    Err(error) => [error, 0, 0, 0],
                };
            }
            PTY_CONTROL if header == PTY_CONTROL && hi == 0 => self.pty_control(fd, lo),
            IO_DESCRIPTION if [header, lo, hi] == [IO_DESCRIPTION, 0, 0] => {
                self.descriptors.get(fd).map(io_description)
            }
            IO_UNPIN if [header, lo, hi] == [IO_UNPIN, 0, 0] => self.descriptors.unpin_io(fd, self.files),
            IO_PIN_READ if header == IO_PIN_READ => self.positioned_vector_offset(caller, true)
                .and_then(|offset| self.read_buffer(caller, FileTarget::Pinned(fd), hi as usize, true, Some(offset))),
            IO_PIN_WRITE if header == IO_PIN_WRITE => self.positioned_vector_offset(caller, false)
                .and_then(|offset| self.write_buffer(caller, FileTarget::Pinned(fd), hi as usize, true, Some(offset), &mut put)),
            READ_BUFFER => self.read_buffer(caller, FileTarget::Descriptor(fd), hi as usize, false, None),
            READ_VECTOR if header == READ_VECTOR => self.read_buffer(caller, FileTarget::Descriptor(fd), hi as usize, true, None),
            PREAD_VECTOR if header == PREAD_VECTOR => self.positioned_vector_offset(caller, true)
                .and_then(|offset| self.read_buffer(caller, FileTarget::Descriptor(fd), hi as usize, true, Some(offset))),
            PREAD_BUFFER if header == PREAD_BUFFER && fd as usize == PREAD_HEADER => {
                self.pread_buffer(caller, hi as usize)
            }
            PWRITE_BUFFER if header == PWRITE_BUFFER => self.pwrite_buffer(caller, fd, hi as usize),
            WRITE_FILE_BUFFER if count == 0 || count == SOCKET_SEND_CAPPED as usize => {
                self.write_buffer(caller, FileTarget::Descriptor(fd), hi as usize, false, None, &mut put)
            }
            WRITE_VECTOR if header == WRITE_VECTOR => self.write_buffer(caller, FileTarget::Descriptor(fd), hi as usize, true, None, &mut put),
            PWRITE_VECTOR if header == PWRITE_VECTOR => self.positioned_vector_offset(caller, false)
                .and_then(|offset| self.write_buffer(caller, FileTarget::Descriptor(fd), hi as usize, true, Some(offset), &mut put)),
            TMPFILE if request == [TMPFILE, 0, 0, 0] => self.open_temporary_file(),
            op @ (OPENAT | MKDIRAT | MKSPECIALAT | MKNOD_DEVICE_AT | UNLINKAT | REMOVE | CHMODAT | FACCESSAT | FCHOWNAT | TRUNCATE
                | SHM_OPEN | SHM_UNLINK | SEM_UNLINK | TMPFILE | TYPED_MEM_OPEN)
                if header == op || op == FCHOWNAT =>
            {
                self.operate_at(caller, header, fd as i32, hi as usize)
            }
            FUTIMENS | UTIMENSAT => self.file_times(caller, header, fd, hi as usize).map(|()| 0),
            op @ (BIND_MOUNT | PIVOT_ROOT | RENAME | LINK | RENAMEAT | LINKAT | SYMLINKAT) if header == op => {
                self.mutate_paths(caller, op, fd as usize, hi as usize).map(|()| 0)
            }
            op @ (GETDENTS | GETDENTS_WIDE) => self.getdents(caller, fd, hi as usize, count as u32, op == GETDENTS),
            OPEN_BEGIN => {
                self.exec.reset(self.fs);
                self.pathname.begin(OPEN_CHUNK, count, fd, lo)
            }
            op @ (STAT_BEGIN | CHDIR_BEGIN | UNLINK_BEGIN | MKDIR_BEGIN | RMDIR_BEGIN) => {
                self.exec.reset(self.fs);
                let chunk = match op {
                    STAT_BEGIN => STAT_PATH,
                    CHDIR_BEGIN => CHDIR_PATH,
                    UNLINK_BEGIN => UNLINK_PATH,
                    MKDIR_BEGIN => MKDIR_PATH,
                    _ => RMDIR_PATH,
                };
                self.pathname.begin(chunk, count, O_RDONLY, lo)
            }
            EXEC_BEGIN => {
                self.pathname.begin(EXEC_PATH, count, O_RDONLY, 0)
                    .and_then(|_| self.exec.begin(fd as usize, self.fs))
                    .map(|_| 0)
            }
            FEXECVE if header == FEXECVE => self.fexecve(caller, fd, hi as usize).map(|()| 0),
            op @ (OPEN_CHUNK | EXEC_PATH | EXEC_ARGS | STAT_PATH | CHDIR_PATH | UNLINK_PATH | MKDIR_PATH | RMDIR_PATH) => {
                let mut bytes = [0; INLINE];
                bytes[..4].copy_from_slice(&lo.to_le_bytes());
                bytes[4..].copy_from_slice(&hi.to_le_bytes());
                if count == 0 || count > INLINE {
                    Err(EINVAL)
                } else {
                    self.chunk(caller, op, fd as usize, &bytes[..count])
                }
            }
            op @ (FSTAT | FSTATAT_FETCH) if hi as usize == size_of::<crate::linux_file::Statx>() =>
                self.statx(caller, op, fd, count as u32),
            op @ (STAT_FETCH | FSTAT | FSTATAT_FETCH) if hi as usize == STAT_BYTES => {
                let metadata = match op {
                    FSTAT if header == op => self.fstat(fd),
                    STAT_FETCH if count == 0 || count == STAT_IDENTITY as usize => {
                        self.stat_at(AT_FDCWD, count as u32)
                    }
                    FSTATAT_FETCH => self.stat_at(fd as i32, count as u32),
                    _ => Err(EINVAL),
                };
                metadata.and_then(|mut value| {
                    let [uid, gid, _] = (self.translate_ids)(caller, 2, [value.st_uid, value.st_gid, 0])?;
                    value.st_uid = uid;
                    value.st_gid = gid;
                    (self.copy_caller)(caller, value.bytes())
                }).map(|()| 0)
            }
            STAT_FETCH | FSTAT | FSTATAT_FETCH => Err(EINVAL),
            op @ (STATVFS_FETCH | FSTATVFS) if header == op && hi as usize == crate::statvfs::BYTES => {
                self.statvfs(op, fd)
                    .and_then(|value| (self.copy_caller)(caller, value.bytes()))
                    .map(|()| 0)
            }
            STATVFS_FETCH | FSTATVFS => Err(EINVAL),
            PATHCONF_FETCH if header == PATHCONF_FETCH && fd == 0 && hi == 0 => {
                self.pathconf(None, lo as i32)
            }
            FPATHCONF if header == FPATHCONF && hi == 0 => self.pathconf(Some(fd), lo as i32),
            READLINKAT_FETCH if header == READLINKAT_FETCH => {
                self.readlink_at(caller, fd as i32, hi as usize)
            }
            SYSLOG_WRITE if [header, fd, lo] == [SYSLOG_WRITE, 0, 0] => {
                self.write_syslog(caller, hi as usize, &mut put)
            }
            GETENTROPY_BUFFER if [header, fd, lo] == [GETENTROPY_BUFFER, 0, 0] => {
                self.getentropy(caller, hi as usize)
            }
            GETCWD if header == GETCWD => self.getcwd(caller, hi as usize),
            MOUNT_POINTS if header == MOUNT_POINTS && fd == 0 => self.mount_points(caller, hi as usize),
            REALPATH if header == REALPATH || header == REALPATH | REALPATH_ALLOW_MISSING => {
                self.realpath(caller, fd as usize, hi as usize, header != REALPATH)
            }
            FCHDIR if header == FCHDIR => self.fchdir(fd).map(|()| 0),
            FCHMOD if header == FCHMOD => self.fchmod(fd, lo).map(|()| 0),
            FCHOWN if header == FCHOWN => self.fchown(caller, fd, lo, hi).map(|()| 0),
            FTRUNCATE if header == FTRUNCATE => {
                let length = (u64::from(lo) | (u64::from(hi) << 32)) as i64;
                self.ftruncate(fd, length).map(|()| 0)
            }
            FALLOCATE if header == FALLOCATE && hi == 16 => {
                self.fallocate(caller, fd).map(|()| 0)
            }
            FADVISE if header == FADVISE && hi as usize == FADVISE_BYTES => {
                self.fadvise(caller, fd).map(|()| 0)
            }
            LSEEK => {
                let offset = u64::from(lo) | (u64::from(hi) << 32);
                let mode = count as u32;
                let result = match mode {
                    DIR_POSITION_GET if offset == 0 => self.directory_position(fd, None),
                    DIR_POSITION_GET => Err(EINVAL),
                    DIR_POSITION_SET => self.directory_position(fd, Some(offset)),
                    _ => self.seek(fd, offset as i64, mode).map(|position| position as u64),
                };
                return match result {
                    Ok(offset) => [0, offset as u32, (offset >> 32) as u32, 0],
                    Err(errno) => [errno, 0, 0, 0],
                };
            }
            TERMINAL_INPUT_HANDSHAKE if count <= 3 => {
                self.terminal_config_owner(caller, fd).and_then(|file| {
                    self.apply_terminal_handshake(file, count as u8, lo, hi)?;
                    Ok(0)
                })
            }
            TERMINAL_SET_SERIAL_ATTRIBUTES
                if lo == 0 && matches!(hi as usize, LEGACY_SERIAL_ATTRIBUTES_LEN | SERIAL_ATTRIBUTES_LEN) =>
            {
                let discard_bit = usize::from(crate::termios::SERIAL_DISCARD_NUL);
                let mode = count & !discard_bit;
                if mode > usize::from(crate::termios::SERIAL_SOFTWARE_FLOW_LIMITS) {
                    return [EINVAL, 0, 0, 0];
                }
                self.terminal_config_owner(caller, fd).and_then(|file| {
                    let mut data = [0; SERIAL_ATTRIBUTES_LEN];
                    (self.copy_input)(caller, &mut data[..hi as usize])?;
                    let (wire, limits) = data.split_at(Termios::WIRE_LEN);
                    let attrs = Termios::from_wire(wire.try_into().unwrap()).apply_speeds()?.supported();
                    let resume_at = u32::from_le_bytes(limits[..4].try_into().unwrap());
                    let stop_at = u32::from_le_bytes(limits[4..8].try_into().unwrap());
                    let config = u32::from_le_bytes(limits[8..].try_into().unwrap());
                    if hi as usize == SERIAL_ATTRIBUTES_LEN
                        && (config & !0x00ff_ff3f != 0 || config >> 8 == 0)
                    {
                        return Err(EINVAL);
                    }
                    self.apply_terminal_handshake(file, mode as u8, resume_at, stop_at)?;
                    if hi as usize == SERIAL_ATTRIBUTES_LEN {
                        (self.terminal_uart_config)(config);
                    }
                    self.terminal.set_serial_attrs(attrs, count & discard_bit != 0);
                    Ok(0)
                })
            }
            TERMINAL_TAKE_MODEM_STATUS if header == TERMINAL_TAKE_MODEM_STATUS && lo <= 1 && hi <= 256 => {
                if let Err(error) = self.check_terminal(fd) {
                    return [error, 0, 0, 0];
                }
                let mut matching = 0;
                if hi != 0 {
                    if let Err(error) = self.terminal.poll_input(|| get(false)) {
                        return [error, 0, 0, 0];
                    }
                    matching = self.terminal.received_byte_count((hi - 1) as u8);
                }
                return match (self.terminal_events)(lo == 0) {
                    Ok((modem, received)) => [0, modem, received, matching],
                    Err(error) => [error, 0, 0, 0],
                };
            }
            TERMINAL_SET_BREAK | TERMINAL_SET_MODEM_LINE if header <= u16::MAX as u32 => {
                let line = match (header, lo, hi) {
                    (TERMINAL_SET_BREAK, 0 | 1, 0) => TerminalOutputLine::Break,
                    (TERMINAL_SET_MODEM_LINE, 0 | 1, 0) => TerminalOutputLine::Dtr,
                    (TERMINAL_SET_MODEM_LINE, 0 | 1, 1) => TerminalOutputLine::Rts,
                    _ => return [EINVAL, 0, 0, 0],
                };
                self.descriptors.get(fd).and_then(|file| {
                    let (_, writable) = self.files.terminal_access(file).ok_or(ENOTTY)?;
                    if !writable { return Err(EBADF); }
                    (self.terminal_access)(caller, SIGTTOU)?;
                    (self.terminal_output_line)(line, lo != 0)?;
                    self.terminal.record_output(1);
                    Ok(0)
                })
            }
            TERMINAL_PRIORITY_BYTE if header == TERMINAL_PRIORITY_BYTE && hi == 0 => self.descriptors.get(fd).and_then(|file| {
                let byte = u8::try_from(lo).map_err(|_| EINVAL)?;
                let (_, writable) = self.files.terminal_access(file).ok_or(ENOTTY)?;
                if !writable { return Err(EBADF); }
                (self.terminal_access)(caller, SIGTTOU)?;
                if let Some(handle) = self.files.terminal_handle(file) {
                    let count = self.fs.write_terminal(handle, &[byte], &mut |bytes| {
                        for &b in bytes { put(b); }
                    })?;
                    if count != 1 { return Err(EIO); }
                } else {
                    put(byte);
                }
                self.terminal.record_output(1);
                Ok(0)
            }),
            TERMINAL_QUEUE_STATUS if header == TERMINAL_QUEUE_STATUS && lo <= 1 && hi == 0 => {
                if let Err(errno) = self.check_terminal(fd) {
                    return [errno, 0, 0, 0];
                }
                let status = self.terminal.queue_status(lo != 0);
                let flags = u32::from(status.output_stopped) | (u32::from(status.input_throttled) << 1) | (u32::from(status.overrun) << 2) | (u32::from(status.framing_error) << 3) | (u32::from(status.parity_error) << 4);
                return [0, status.input_bytes, status.output_bytes, flags];
            }
            TCGETATTR => {
                let attrs = match self.get_terminal_attrs(fd) {
                    Ok(attrs) => attrs,
                    Err(errno) => return [errno, 0, 0, 0],
                };
                let (flags, chars) = attrs.encode();
                return [0, flags, chars, READ_CONTROLS_PRESENT | u32::from(attrs.read_controls())];
            }
            TCGETATTR_BUFFER if header & !(TERMIOS_ECHOCTL | TERMIOS_SPEED) == TCGETATTR_BUFFER && lo == 0 => {
                let Some(local) = Termios::wire_local_flags(hi as usize, header & TERMIOS_ECHOCTL != 0) else {
                    return [EINVAL, 0, 0, 0];
                };
                let speed = header & TERMIOS_SPEED != 0;
                if speed && hi as usize != Termios::WIRE_LEN {
                    return [EINVAL, 0, 0, 0];
                }
                self.get_terminal_attrs(fd).and_then(|mut attrs| {
                    if (hi as usize) < Termios::FLOW_WIRE_LEN {
                        attrs.c_iflag &= !FLOW_FLAGS;
                    }
                    if !speed {
                        attrs.c_cflag = 0;
                    }
                    attrs.c_lflag &= local;
                    (self.copy_caller)(caller, &attrs.to_wire()[..hi as usize])?;
                    Ok(hi)
                })
            }
            TCSETATTR | TCSETATTR_TIMED => {
                let timed = header & 0xffff == TCSETATTR_TIMED;
                let controls = timed.then_some((fd >> 16) as u16);
                let fd = if timed { fd & 0xffff } else { fd };
                self.set_attrs(caller, fd, count as u32, |previous| {
                    let attrs = Termios::decode(lo, hi, previous);
                    Ok(controls.map_or(attrs, |value| attrs.with_read_controls(value)))
                }, get)
            }
            TCSETATTR_BUFFER if lo == 0 => {
                let Some(local) = Termios::wire_local_flags(hi as usize, header & TERMIOS_ECHOCTL != 0) else {
                    return [EINVAL, 0, 0, 0];
                };
                let copy_input = self.copy_input;
                let speed = header & TERMIOS_SPEED != 0;
                if speed && hi as usize != Termios::WIRE_LEN {
                    return [EINVAL, 0, 0, 0];
                }
                let action = (header & !(TERMIOS_ECHOCTL | TERMIOS_SPEED)) >> 16;
                self.set_attrs(caller, fd, action, |previous| {
                    let mut bytes = previous.to_wire();
                    copy_input(caller, &mut bytes[..hi as usize])?;
                    let mut attrs = Termios::from_wire(bytes);
                    if (hi as usize) < Termios::FLOW_WIRE_LEN {
                        attrs.c_iflag = (attrs.c_iflag & !FLOW_FLAGS) | (previous.c_iflag & FLOW_FLAGS);
                    }
                    if !speed {
                        attrs.c_cflag = previous.c_cflag;
                    }
                    attrs.c_lflag = (attrs.c_lflag & local) | (previous.c_lflag & !local);
                    Ok(attrs)
                }, get)
            }
            TCGETATTR_BUFFER | TCSETATTR_BUFFER => Err(EINVAL),
            TCFLUSH if header == TCFLUSH && hi == 0 => self.flush_terminal(caller, fd, lo, get),
            TCDRAIN if header == TCDRAIN && lo == 0 && hi == 0 => {
                self.drain_terminal(caller, fd)
            }
            TCSENDBREAK if header == TCSENDBREAK && hi == 0 => {
                self.send_terminal_break(caller, fd)
            }
            TCFLOW if header == TCFLOW && hi == 0 => self.check_terminal(fd).and_then(|()| {
                if !matches!(lo, TCOOFF | TCOON | TCIOFF | TCION) {
                    return Err(EINVAL);
                }
                (self.terminal_access)(caller, SIGTTOU)?;
                self.terminal.flow(lo, &mut put);
                Ok(0)
            }),
            TCGETPGRP | TCSETPGRP => self.terminal_group(caller, fd, header, lo),
            TCGETSID if header == TCGETSID && lo == 0 && hi == 0 => {
                self.terminal_group(caller, fd, header, 0)
            }
            CTERMID if request == [CTERMID, 0, 0, 0] => {
                controlling_pty(self.terminal_control, self.terminal_session, caller)
                    .map(|_| crate::terminal::TTY_RDEV)
            }
            TTYNAME if header == TTYNAME && lo == 0 && hi == 0 => self.terminal_name(fd),
            TCGETWINSIZE if header == TCGETWINSIZE && lo == 0 && hi == 0 => {
                self.get_window_size(fd)
            }
            TERMINAL_OUTPUT_STATE if header == TERMINAL_OUTPUT_STATE && lo == 0 && hi == 0 => {
                return match self.terminal_output_state(fd) {
                    Ok((device, generation)) => [0, device as u32, (device >> 32) as u32, generation],
                    Err(errno) => [errno, 0, 0, 0],
                };
            }
            TCSETWINSIZE if header == TCSETWINSIZE && hi == 0 => {
                self.set_window_size(caller, fd, WinSize::decode(lo)).map(|()| 0)
            }
            _ => Err(ENOSYS),
        };
        if result.is_err()
            && matches!(header & 0xffff,
                EXEC_BEGIN | EXEC_PATH | EXEC_ARGS | FEXECVE | OPEN_CHUNK | STAT_PATH
                    | CHDIR_PATH | UNLINK_PATH | MKDIR_PATH | RMDIR_PATH)
        {
            self.exec.reset(self.fs);
            *self.pathname = Pathname::new();
        }
        match result {
            Ok(value) => [0, value, 0, 0],
            Err(crate::EFBIG) if self.size_limit.exceeded => [crate::EFBIG, 0, FILE_SIZE_SIGNAL, 0],
            Err(errno) => [errno, 0, 0, 0],
        }
    }

    fn chunk(&mut self, caller: u32, op: u32, offset: usize, bytes: &[u8]) -> Result<u32, u32> {
        if op == EXEC_ARGS {
            let prepared = self.exec.append(offset, bytes, self.fs, self.credentials, self.scratch, self.exec_staging, |elf, args| {
                (self.exec_caller)(caller, elf, args)
            })?;
            if let Some(file) = prepared {
                self.commit_exec(caller, file, self.exec.selected());
            }
            return Ok(0);
        }
        if !self.pathname.is_for(op) {
            return Err(EINVAL);
        }
        if !self.pathname.append(offset, bytes)? || op == STAT_PATH {
            return Ok(0);
        }
        if op == OPEN_CHUNK {
            let flags = self.pathname.flags;
            let initialize_terminal = self.wants_terminal_initialization(flags);
            let mode = self.pathname.mode;
            let base = self.cwd.relative();
            let mut mount = base.directory.mount;
            let opened = self.descriptors.open(flags, self.files, |files, description| {
                self.pathname.take_open(&base, self.fs, self.credentials, flags, |fs, found| {
                    mount = found.mount(&base);
                    fs.open(Some(description), found, self.credentials, flags, mode, || files.tmp_pins() | self.process_pins,
                            || open_terminal(self.terminal_control, self.terminal_session, caller))
                })
            })?;
            *self.fifo_wait = opened.waiting;
            if let Ok(OpenFile::Filesystem(index)) = self.descriptors.get(opened.fd) {
                let file = self.files.file(index);
                file.mount = mount;
                file.mount_serial = self.fs.mounts.serial(mount);
            }
            self.finish_open(caller, opened.fd, flags, initialize_terminal);
            return Ok(opened.fd);
        }
        if op == MKDIR_PATH {
            let mode = self.pathname.mode;
            return self.pathname.take_entry(&self.cwd.relative(), self.fs, self.credentials, FinalLink::Entry, |fs, found| {
                fs.mkdir(found, self.credentials, mode, || self.files.tmp_pins() | self.process_pins).map(|()| 0)
            });
        }
        if matches!(op, UNLINK_PATH | RMDIR_PATH) {
            if op == RMDIR_PATH && self.pathname.ends_in_dot() {
                return Err(EINVAL);
            }
            return self.pathname.take_entry(&self.cwd.relative(), self.fs, self.credentials, FinalLink::Entry, |fs, found| {
                fs.remove(found, self.credentials, op == RMDIR_PATH).map(|()| 0)
            });
        }
        if op == CHDIR_PATH {
            let cwd = self.pathname.take_entry(
                &self.cwd.relative(), self.fs, self.credentials, FinalLink::Follow,
                |fs, found| fs.working_directory(found, self.credentials),
            )?;
            self.replace_cwd(cwd);
            return Ok(0);
        }
        if op != EXEC_PATH {
            return Err(EINVAL);
        }
        self.pathname.take_entry(
            &self.cwd.relative(), self.fs, self.credentials, FinalLink::Follow,
            |fs, found| self.exec.set_file(found, fs, self.credentials).map(|_| 0),
        )
    }

    fn fexecve(&mut self, caller: u32, fd: u32, size: usize) -> Result<(), u32> {
        *self.pathname = Pathname::new();
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            return Err(crate::EACCES);
        };
        let file = self.files.file(index).node;
        if file.is_directory() {
            return Err(crate::EACCES);
        }
        let args = self.exec.buffer(size, self.fs)?;
        for chunk in args.chunks_mut(dcpu32_os_abi::IO_BUFFER_MAX) {
            (self.copy_input)(caller, chunk)?;
        }
        let identity = ExecTransfer::prepare_image(
            file, args, self.fs, self.credentials, self.scratch, self.exec_staging,
            |elf, args| (self.exec_caller)(caller, elf, args),
        )?;
        self.commit_exec(caller, identity, Some(file));
        Ok(())
    }

    fn commit_exec(&mut self, caller: u32, mut file: FileAccess, image: Option<Node>) {
        if let Some(h)=image.and_then(Node::remote_handle){self.fs.retain_cwd(h);}
        if let Some(h)=core::mem::replace(self.image,image).and_then(Node::remote_handle){self.fs.release_remote(h);}
        let setid = crate::stat::S_ISUID | crate::stat::S_ISGID;
        if file.mode & setid != 0 && !(self.may_exec_setid)(caller, file.uid, file.gid) {
            file.mode &= !setid;
        }
        *self.shared_exec_prepared = Some(caller);
        self.credentials.after_exec(file);
        self.exec.reset(self.fs);
    }

    fn statx(&mut self, caller: u32, op: u32, fd: u32, flags: u32) -> Result<u32, u32> {
        use crate::linux_file::{Statx, STATX_BTIME, STATX_MNT_ID, STATX_MNT_ID_UNIQUE};
        if flags & !(AT_SYMLINK_NOFOLLOW | STATX_BTIME | STATX_MNT_ID_UNIQUE) != 0 { return Err(EINVAL); }
        let birth_requested = flags & STATX_BTIME != 0;
        let (mut stat, birth, mount) = if op == FSTAT {
            match self.descriptors.get(fd)? {
                OpenFile::Filesystem(index) => {
                    let file = self.files.file_ref(index);
                    let (stat, birth) = self.fs.stat_birth(file.node, birth_requested)?;
                    (stat, birth, file.mount_serial)
                }
                _ => (self.fstat(fd)?, None, None),
            }
        } else {
            let base = self.take_at_base(fd as i32)?;
            let link = if flags & AT_SYMLINK_NOFOLLOW != 0 { FinalLink::NoFollow } else { FinalLink::Follow };
            self.pathname.take_entry(&base, self.fs, self.credentials, link, |fs, entry| {
                let mount = entry.mount_serial(&base, &fs.mounts);
                let (stat, birth) = fs.stat_birth(entry.existing()?, birth_requested)?;
                Ok((self.uts.stat(stat, &fs.mounts), birth, mount))
            })?
        };
        let device = stat.st_dev;
        let [uid, gid, _] = (self.translate_ids)(caller, 2, [stat.st_uid, stat.st_gid, 0])?;
        stat.st_uid = uid;
        stat.st_gid = gid;
        let mut result = Statx::from(stat);
        if let Some(birth) = birth {
            result.stx_btime = birth;
            result.stx_mask |= STATX_BTIME;
        }
        if let Some(serial) = mount {
            // Each namespace mount can also expose the built-in filesystem
            // mounts. Bind mounts and cloned namespaces have their own serial.
            result.stx_mnt_id = (u64::from(serial) << 32) | u64::from(device);
            result.stx_mask |= if flags & STATX_MNT_ID_UNIQUE != 0 { STATX_MNT_ID_UNIQUE } else { STATX_MNT_ID };
        }
        (self.copy_caller)(caller, result.bytes())?;
        Ok(0)
    }

    fn stat_at(&mut self, dirfd: i32, flags: u32) -> Result<Stat, u32> {
        let (final_link, metadata) = match flags {
            0 => (FinalLink::Follow, LookupMetadata::Full),
            AT_SYMLINK_NOFOLLOW => (FinalLink::NoFollow, LookupMetadata::Full),
            STAT_IDENTITY => (FinalLink::Follow, LookupMetadata::Identity),
            _ => return Err(EINVAL),
        };
        let base = self.take_at_base(dirfd)?;
        self.pathname.take_stat(&base, self.fs, self.credentials, final_link, metadata).map(|s| self.uts.stat(s, &self.fs.mounts))
    }

    fn statvfs(&mut self, operation: u32, fd: u32) -> Result<crate::statvfs::StatVfs, u32> {
        let live = self.files.tmp_pins() | self.process_pins;
        if operation == STATVFS_FETCH {
            let base = self.take_at_base(AT_FDCWD)?;
            self.pathname.take_entry(&base, self.fs, self.credentials, FinalLink::Follow, |fs, found| {
                fs.statvfs(found.existing()?, found.remote_object(), live)
            })
        } else {
            match self.descriptors.get(fd)? {
                OpenFile::Filesystem(index) => self.fs.statvfs(self.files.file_ref(index).node, None, live),
                file @ OpenFile::Console(..) if self.files.terminal_handle(file).is_some() => {
                    self.fs.device_statvfs()
                }
                _ => Err(crate::ENOTSUP),
            }
        }
    }

    fn pathconf(&mut self, fd: Option<u32>, name: i32) -> Result<u32, u32> {
        validate_path_variable(name)?;
        match fd {
            Some(fd) => {
                let object = match self.descriptors.get(fd)? {
                    OpenFile::Filesystem(index) => {
                        let node = self.files.file(index).node;
                        return Self::node_pathconf(self.fs, node, None, name);
                    }
                    OpenFile::Pipe(..) => PathObject::Fifo,
                    OpenFile::Console(..) => PathObject::Terminal,
                    OpenFile::Socket(_) => PathObject::Other,
                };
                path_value(name, object, |_| Err(EINVAL))
            }
            None => {
                let base = self.take_at_base(AT_FDCWD)?;
                self.pathname.take_entry(&base, self.fs, self.credentials, FinalLink::Follow, |fs, found| {
                    Self::node_pathconf(fs, found.existing()?, found.remote_object(), name)
                })
            }
        }
    }

    fn node_pathconf(
        fs: &mut FileSystem<'_, D>, node: Node, resolved: Option<RemoteObject<'_>>, name: i32,
    ) -> Result<u32, u32> {
        if name == crate::config::PC_FALLOC {
            return Ok(if fs.supports_allocation(node, resolved)? { 1 } else { PATH_CONF_UNAVAILABLE });
        }
        if name == crate::config::PC_ASYNC_IO {
            return Ok(if node.supports_async_io(fs.stat(node)?.st_mode) { 1 } else { PATH_CONF_UNAVAILABLE });
        }
        if name == PC_SYNC_IO {
            return Ok(if node.supports_synchronized_io(fs.stat(node)?.st_mode) {
                1
            } else {
                PATH_CONF_UNAVAILABLE
            });
        }
        let object = if node.is_directory() {
            PathObject::Directory
        } else if node.is_pty() || node.terminal_device().is_some() {
            PathObject::Terminal
        } else {
            let stat = fs.stat(node)?;
            match stat.st_mode & S_IFMT {
                S_IFIFO => PathObject::Fifo,
                crate::stat::S_IFREG => PathObject::Regular,
                S_IFCHR if node.is_terminal_alias(stat.st_rdev) => PathObject::Terminal,
                _ => PathObject::Other,
            }
        };
        path_value(name, object, |limit| fs.path_limit(node, resolved, limit))
    }

    fn readlink_at(&mut self, caller: u32, dirfd: i32, capacity: usize) -> Result<u32, u32> {
        let base = self.take_at_base(dirfd)?;
        let mut target = [0; PATH_MAX - 1];
        let limit = capacity.min(target.len());
        let count = self.pathname.take_entry(&base, self.fs, self.credentials, FinalLink::NoFollow, |fs, found| {
            if let Node::Remote(stat,_) = found.existing()? {
                if let Some(len)=self.uts.readlink(stat, &fs.mounts, &mut target[..limit]) {return Ok(len);}
            }
            fs.read_entry_link(found, &mut target[..limit])
        })?;
        if count != 0 {
            (self.copy_caller)(caller, &target[..count])?;
        }
        Ok(count as u32)
    }

    fn take_at_base(&mut self, dirfd: i32) -> Result<SearchBase, u32> {
        if !self.pathname.is_for(STAT_PATH) {
            return Err(EINVAL);
        }
        let base = self.pathname.is_absolute().and_then(|absolute| self.path_base(dirfd, absolute));
        let base = match base {
            Ok(base) => base,
            Err(errno) => {
                *self.pathname = Pathname::new();
                return Err(errno);
            }
        };
        Ok(base)
    }

    fn operate_at(&mut self, caller: u32, header: u32, dirfd: i32, total: usize) -> Result<u32, u32> {
        let op = header & 0xffff;
        let mut message = [0; AT_PATH_HEADER + PATH_MAX - 1];
        if total == AT_PATH_HEADER {
            return Err(if matches!(op, SHM_OPEN | SHM_UNLINK | SEM_UNLINK | TMPFILE) { EINVAL } else { ENOENT });
        }
        let input = message.get_mut(..total).ok_or(ENAMETOOLONG)?;
        if input.len() < AT_PATH_HEADER {
            return Err(EINVAL);
        }
        (self.copy_input)(caller, input)?;
        let first = u32::from_le_bytes(input[..4].try_into().unwrap());
        let second = u32::from_le_bytes(input[4..AT_PATH_HEADER].try_into().unwrap());
        let path = &input[AT_PATH_HEADER..];
        if path.contains(&0)
            || (!matches!(op, OPENAT | CHMODAT | FACCESSAT | FCHOWNAT | TRUNCATE | SHM_OPEN | MKSPECIALAT | MKNOD_DEVICE_AT
                | TYPED_MEM_OPEN) && second != 0)
        {
            return Err(EINVAL);
        }
        if matches!(op, SHM_OPEN | SHM_UNLINK | SEM_UNLINK | TMPFILE) {
            if dirfd != AT_FDCWD {
                return Err(EINVAL);
            }
            let name = pathname::named_object_name(path)?;
            if op == SHM_OPEN {
                return self.open_shared_memory(name, first, second);
            }
            if first != 0 {
                return Err(EINVAL);
            }
            if op == TMPFILE {
                return self.open_temporary_file();
            }
            use crate::tmpfs::TmpNode;
            let root = if op == SHM_UNLINK { TmpNode::SHM_ROOT } else { TmpNode::SEM_ROOT };
            let found = self.fs.named_object_entry(root, name)?;
            return self.fs.remove(found, self.credentials, false).map(|()| 0)
                .map_err(|error| if error == EPERM { EACCES } else { error });
        }
        let base = self.path_base(dirfd, path.starts_with(b"/"))?;
        let subject = self.credentials.effective();
        match op {
            TRUNCATE if dirfd == AT_FDCWD => {
                let length = u64::from(first) | (u64::from(second) << 32);
                if length > i64::MAX as u64 {
                    return Err(EINVAL);
                }
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Follow, |fs, found| {
                    fs.truncate_path(found, self.credentials, length, &mut self.size_limit).map(|()| 0)
                })
            }
            OPENAT | TYPED_MEM_OPEN => {
                pathname::validate_open_flags(first)?;
                let typed_memory = if op == TYPED_MEM_OPEN {
                    use crate::descriptors::TypedMemoryMode;
                    if !path.starts_with(b"/") || dirfd != AT_FDCWD
                        || !matches!(first, O_RDONLY | crate::O_WRONLY | O_RDWR)
                    {
                        return Err(EINVAL);
                    }
                    let mode = TypedMemoryMode::from_flags(second)?;
                    if mode == TypedMemoryMode::KeepAvailable
                        && (self.credentials.user.effective != 0 || self.credentials.private_user_namespace)
                    {
                        return Err(EPERM);
                    }
                    Some(mode)
                } else {
                    None
                };
                let mut mount = base.directory.mount;
                let mut serial = None;
                let initialize_terminal = self.wants_terminal_initialization(first);
                let opened = self.descriptors.open(first, self.files, |files, description| {
                    pathname::with_open(self.fs, &base, subject, path, first, |fs, found| {
                        if typed_memory.is_some() && !file_mapping::typed_ram(found.existing()?) {
                            return Err(ENOENT);
                        }
                        mount = found.mount(&base);
                        serial = found.mount_serial(&base, &fs.mounts);
                        fs.open(Some(description), found, self.credentials, first,
                                if typed_memory.is_some() { 0 } else { second }, || files.tmp_pins() | self.process_pins,
                                || open_terminal(self.terminal_control, self.terminal_session, caller))
                    })
                })?;
                *self.fifo_wait = opened.waiting;
                if let Ok(OpenFile::Filesystem(index)) = self.descriptors.get(opened.fd) {
                    let file = self.files.file(index);
                    file.mount = mount;
                    file.mount_serial = serial;
                    file.typed_memory = typed_memory;
                }
                self.finish_open(caller, opened.fd, first, initialize_terminal);
                Ok(opened.fd)
            }
            MKDIRAT => {
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Entry, |fs, found| {
                    fs.mkdir(found, self.credentials, first, || self.files.tmp_pins() | self.process_pins).map(|()| 0)
                })
            }
            MKSPECIALAT => {
                let kind = match second {
                    0 => SpecialFile::Fifo,
                    S_IFSOCK => SpecialFile::Socket,
                    _ => return Err(EINVAL),
                };
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Entry, |fs, found| {
                    fs.make_special(found, self.credentials, first, kind,
                        || self.files.tmp_pins() | self.process_pins).map(|()| 0)
                })
            }
            MKNOD_DEVICE_AT => {
                let authorized = !self.credentials.private_user_namespace && (self.capability_check)(
                    caller, dcpu32_os_abi::capability::MKNOD, self.credentials.user.effective);
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Entry, |fs, found| {
                    fs.make_device(found, self.credentials, first, second, authorized,
                        || self.files.tmp_pins() | self.process_pins).map(|()| 0)
                })
            }
            UNLINKAT if first & !AT_REMOVEDIR == 0 => {
                let remove_dir = first == AT_REMOVEDIR;
                if remove_dir && pathname::ends_in_dot(path) {
                    return Err(EINVAL);
                }
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Entry, |fs, found| {
                    fs.remove(found, self.credentials, remove_dir).map(|()| 0)
                })
            }
            REMOVE if dirfd == AT_FDCWD && first == 0 => {
                if pathname::ends_in_dot(path) {
                    return Err(EINVAL);
                }
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Entry, |fs, found| {
                    let directory = found.existing()?.is_directory();
                    fs.remove(found, self.credentials, directory).map(|()| 0)
                })
            }
            CHMODAT if second & !AT_SYMLINK_NOFOLLOW == 0 => {
                let policy = if second == 0 { FinalLink::Follow } else { FinalLink::NoFollow };
                pathname::with_entry(self.fs, &base, subject, path, policy, |fs, found| {
                    fs.chmod_at(&found, self.credentials, first)
                        .map(|()| 0)
                })
            }
            FCHOWNAT if (header >> 16) & !AT_SYMLINK_NOFOLLOW == 0 => {
                let [uid, gid] = self.canonical_owners(caller, first, second)?;
                let policy = if header == op { FinalLink::Follow } else { FinalLink::NoFollow };
                pathname::with_entry(self.fs, &base, subject, path, policy, |fs, found| {
                    fs.chown_at(&found, self.credentials, uid, gid)
                        .map(|()| 0)
                })
            }
            FACCESSAT if first & !(R_OK | W_OK | X_OK) == 0 && second & !AT_EACCESS == 0 => {
                let subject = if second == 0 { self.credentials.real() } else { subject };
                pathname::with_entry(self.fs, &base, subject, path, FinalLink::Follow, |fs, found| {
                    fs.probe_access(subject, found, first).map(|()| 0)
                })
            }
            _ => Err(EINVAL),
        }
    }

    fn open_temporary_file(&mut self) -> Result<u32, u32> {
        self.descriptors.open(O_RDWR, self.files, |files, _| {
            self.fs.open_unnamed(self.credentials, &|| files.tmp_pins() | self.process_pins)
        }).map(|opened| opened.fd)
    }

    fn open_shared_memory(&mut self, name: &[u8], flags: u32, mode: u32) -> Result<u32, u32> {
        const SUPPORTED: u32 = O_ACCMODE | O_CREAT | O_EXCL | O_TRUNC | O_CLOEXEC;
        if flags & !SUPPORTED != 0 || !matches!(flags & O_ACCMODE, O_RDONLY | O_RDWR)
            || (flags & O_TRUNC != 0 && flags & O_ACCMODE == O_RDONLY)
        {
            return Err(EINVAL);
        }
        let flags = flags | O_CLOEXEC;
        self.descriptors.open(flags, self.files, |files, description| {
            let found = self.fs.named_object_entry(crate::tmpfs::TmpNode::SHM_ROOT, name)?;
            self.fs.open(Some(description), found, self.credentials, flags, mode & 0o777,
                         || files.tmp_pins() | self.process_pins, || Err(EINVAL))
        }).map(|opened| opened.fd)
    }

    fn file_times(&mut self, caller: u32, header: u32, fd: u32, length: usize) -> Result<(), u32> {
        let op = header & 0xffff;
        let flags = header >> 16;
        if length < TIMES_HEADER || flags & !AT_SYMLINK_NOFOLLOW != 0
            || (op == FUTIMENS && (length != TIMES_HEADER || flags != 0))
        {
            return Err(EINVAL);
        }
        let mut message = [0; TIMES_HEADER + PATH_MAX - 1];
        let input = message.get_mut(..length).ok_or(ENAMETOOLONG)?;
        (self.copy_input)(caller, input)?;
        let (times, path) = input.split_at(TIMES_HEADER);
        let mut updates = [TimeUpdate::Omit; 2];
        for (update, wire) in updates.iter_mut().zip(times.chunks_exact(12)) {
            let seconds = i64::from_le_bytes(wire[..8].try_into().unwrap());
            let nanoseconds = i32::from_le_bytes(wire[8..].try_into().unwrap());
            *update = TimeUpdate::from_timespec(Timespec::new(seconds, nanoseconds))?;
        }
        if op == FUTIMENS {
            let node = self.filesystem_node(fd)?;
            return self.fs.set_times(node, None, self.credentials, updates);
        }
        if path.is_empty() {
            return Err(ENOENT);
        }
        if path.contains(&0) {
            return Err(EINVAL);
        }
        let base = self.path_base(fd as i32, path.starts_with(b"/"))?;
        let policy = if flags == 0 { FinalLink::Follow } else { FinalLink::NoFollow };
        pathname::with_entry(self.fs, &base, self.credentials.effective(), path, policy, |fs, found| {
            fs.times_at(&found, self.credentials, updates)
        })
    }

    fn mutate_paths(&mut self, caller: u32, op: u32, first: usize, total: usize) -> Result<(), u32> {
        let at = matches!(op, RENAMEAT | LINKAT | SYMLINKAT);
        let prefix = if at { AT_PAIR_HEADER } else { 0 };
        let paths_len = total.checked_sub(prefix).ok_or(EINVAL)?;
        let second = paths_len.checked_sub(first).ok_or(EINVAL)?;
        if (op != SYMLINKAT && first == 0) || second == 0 {
            return Err(ENOENT);
        }
        if first >= PATH_MAX || second >= PATH_MAX {
            return Err(ENAMETOOLONG);
        }
        let mut message = [0; AT_PAIR_HEADER + 2 * (PATH_MAX - 1)];
        let input = &mut message[..total];
        (self.copy_input)(caller, input)?;
        let (oldfd, newfd, flags) = if at {
            let oldfd = i32::from_le_bytes(input[..4].try_into().unwrap());
            let newfd = i32::from_le_bytes(input[4..8].try_into().unwrap());
            let flags = u32::from_le_bytes(input[8..AT_PAIR_HEADER].try_into().unwrap());
            let allowed = if op == LINKAT { AT_SYMLINK_FOLLOW } else { 0 };
            if flags & !allowed != 0 {
                return Err(EINVAL);
            }
            (oldfd, newfd, flags)
        } else {
            (AT_FDCWD, AT_FDCWD, 0)
        };
        let paths = &input[prefix..];
        if paths.contains(&0) {
            return Err(EINVAL);
        }
        let (old, new) = paths.split_at(first);
        if matches!(op, BIND_MOUNT | PIVOT_ROOT) {
            if !(self.capability_check)(caller, dcpu32_os_abi::capability::SYS_ADMIN, self.credentials.user.effective) {
                return Err(EPERM);
            }
            let mut retained = [None; 2];
            let result = (|| {
                let mut dirs = [WorkingDirectory::ROOT; 2];
                for (i, path) in [old, new].into_iter().enumerate() {
                    let base = self.path_base(AT_FDCWD, path.starts_with(b"/"))?;
                    let resolved = pathname::lookup(self.fs, &base, self.credentials.effective(), path, FinalLink::Follow)?;
                    dirs[i] = self.fs.working_directory(pathname::ResolvedEntry::Path(resolved), self.credentials)?;
                    retained[i] = dirs[i].remote();
                }
                let take = self.fs.mounts.attach(op == BIND_MOUNT, &dirs)?;
                for i in 0..2 {
                    if take[i] { retained[i] = None; }
                }
                Ok(())
            })();
            for handle in retained.into_iter().flatten() { self.fs.release_remote(handle); }
            return result;
        }
        if op == SYMLINKAT {
            let base = self.path_base(newfd, new.starts_with(b"/"))?;
            return pathname::with_entry(self.fs, &base, self.credentials.effective(), new, FinalLink::Entry, |fs, target| {
                fs.symlink(target, self.credentials, old, || self.files.tmp_pins() | self.process_pins)
            });
        }
        let rename = matches!(op, RENAME | RENAMEAT);
        if rename && [old, new].into_iter().any(pathname::ends_in_dot) {
            return Err(EINVAL);
        }
        let old_base = self.path_base(oldfd, old.starts_with(b"/"))?;
        let final_link = if rename {
            FinalLink::Entry
        } else if flags == AT_SYMLINK_FOLLOW {
            FinalLink::Follow
        } else {
            FinalLink::LinkEntry
        };
        let credentials = &*self.credentials;
        let (descriptors, files, cwd) = (&*self.descriptors, &*self.files, &*self.cwd);
        let subject = credentials.effective();
        pathname::with_entry(self.fs, &old_base, subject, old, final_link, |fs, source| {
            source.existing()?;
            let new_base = Self::path_base_for(fs, descriptors, files, cwd, newfd, new.starts_with(b"/"))?;
            pathname::with_entry(fs, &new_base, subject, new, FinalLink::Entry, |fs, target| {
                if rename {
                    fs.rename(source, target, credentials)
                } else {
                    fs.link(source, target, credentials)
                }
            })
        })
    }

    fn ftruncate(&mut self, fd: u32, length: i64) -> Result<(), u32> {
        let index = match self.descriptors.get(fd)? {
            OpenFile::Filesystem(index) => index,
            OpenFile::Console(_, End::Read) | OpenFile::Pipe(_, End::Read) => return Err(EBADF),
            _ => return Err(EINVAL),
        };
        let file = self.files.file(index);
        if !file.can_write() {
            return Err(EBADF);
        }
        if file.fifo.is_some() {
            return Err(EINVAL);
        }
        let length = u64::try_from(length).map_err(|_| EINVAL)?;
        self.fs.resize(file.node, length, &mut self.size_limit)
    }

    fn fcntl(&mut self, fd: u32, command: u32, flags: u32) -> Result<u32, u32> {
        if command == F_SETFL && flags & O_RSYNC != 0 {
            let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
                return Err(EINVAL);
            };
            let node = self.files.file_ref(index).node;
            if !node.supports_synchronized_io(self.fs.stat(node)?.st_mode) {
                return Err(EINVAL);
            }
        }
        self.descriptors.fcntl(fd, command, flags, self.files)
    }

    fn fadvise(&self, caller: u32, fd: u32) -> Result<(), u32> {
        use crate::{
            POSIX_FADV_DONTNEED, POSIX_FADV_NOREUSE, POSIX_FADV_NORMAL,
            POSIX_FADV_RANDOM, POSIX_FADV_SEQUENTIAL, POSIX_FADV_WILLNEED,
        };
        match self.descriptors.get(fd)? {
            OpenFile::Pipe(..) => return Err(ESPIPE),
            OpenFile::Filesystem(index) if self.files.file_ref(index).fifo.is_some() => return Err(ESPIPE),
            _ => {}
        }
        let mut bytes = [0; FADVISE_BYTES];
        (self.copy_input)(caller, &mut bytes)?;
        let length = i64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let advice = i32::from_le_bytes(bytes[16..].try_into().unwrap());
        if length < 0 || !matches!(advice,
            POSIX_FADV_NORMAL | POSIX_FADV_RANDOM | POSIX_FADV_SEQUENTIAL
            | POSIX_FADV_WILLNEED | POSIX_FADV_DONTNEED | POSIX_FADV_NOREUSE
        ) {
            return Err(EINVAL);
        }
        // The current filesystems manage their caches independently of open descriptions.
        Ok(())
    }

    fn fallocate(&mut self, caller: u32, fd: u32) -> Result<(), u32> {
        let index = match self.descriptors.get(fd)? {
            OpenFile::Filesystem(index) => index,
            OpenFile::Pipe(..) => return Err(crate::ESPIPE),
            _ => return Err(crate::ENODEV),
        };
        let file = *self.files.file_ref(index);
        if file.fifo.is_some() {
            return Err(crate::ESPIPE);
        }
        if !file.can_write() {
            return Err(EBADF);
        }
        let mut bytes = [0; 16];
        (self.copy_input)(caller, &mut bytes)?;
        let offset = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        let length = u64::from_le_bytes(bytes[8..].try_into().unwrap());
        let range = crate::resource::allocation_range(offset, length)?;
        self.fs.allocate(file.node, range, &mut self.size_limit)
    }

    fn fchdir(&mut self, fd: u32) -> Result<(), u32> {
        let base = Self::directory_at_fd(self.fs, self.descriptors, self.files, fd)?;
        if !base.search_authorized {
            self.fs.require_access(self.credentials.effective(), base.directory.node(), EXECUTE)?;
        }
        if let Some(handle) = base.directory.remote() {
            self.fs.retain_cwd(handle);
        }
        self.replace_cwd(base.directory);
        Ok(())
    }

    fn replace_cwd(&mut self, cwd: WorkingDirectory) {
        if let Some(handle) = self.cwd.remote() {
            self.fs.release_remote(handle);
        }
        *self.cwd = cwd;
    }

    fn path_base(&mut self, dirfd: i32, absolute: bool) -> Result<SearchBase, u32> {
        Self::path_base_for(self.fs, self.descriptors, self.files, self.cwd, dirfd, absolute)
    }

    fn path_base_for(
        fs: &mut FileSystem<'_, D>, descriptors: &Descriptors, files: &OpenFiles,
        cwd: &WorkingDirectory, dirfd: i32, absolute: bool,
    ) -> Result<SearchBase, u32> {
        if absolute || dirfd == AT_FDCWD {
            Ok(cwd.relative())
        } else {
            Self::directory_at_fd(fs, descriptors, files, dirfd as u32)
        }
    }

    fn directory_at_fd(
        fs: &mut FileSystem<'_, D>, descriptors: &Descriptors, files: &OpenFiles, fd: u32,
    ) -> Result<SearchBase, u32> {
        let OpenFile::Filesystem(index) = descriptors.get(fd)? else {
            return Err(ENOTDIR);
        };
        let description = files.file_ref(index);
        let file = description.node;
        let search_authorized = description.flags & O_ACCMODE == O_SEARCH;
        if !file.is_directory() {
            return Err(ENOTDIR);
        }
        let directory = match file {
            Node::TmpDevice(..) | Node::RemoteDevice(..) => return Err(ENOTDIR),
            Node::Tmp(node, _) => WorkingDirectory::held(Node::temporary(node)),
            Node::Remote(..) if fs.live_directory(file) => WorkingDirectory::held(file),
            Node::Archive(_) | Node::Remote(..) => {
                let mut member = [0; ABSOLUTE_MEMBER_MAX];
                let path = fs.directory_path(file, &mut member)?;
                WorkingDirectory::at(file, AbsolutePath::from_member(path))
            }
        };
        Ok(SearchBase { directory: directory.in_mount(description.mount), search_authorized, mount_serial: description.mount_serial })
    }

    fn fchmod(&mut self, fd: u32, mode: u32) -> Result<(), u32> {
        let node = match self.descriptors.get(fd)? {
            OpenFile::Console(..) => self.fs.console_node()?.ok_or(crate::ENOTSUP)?,
            _ => self.filesystem_node(fd)?,
        };
        self.fs.chmod(node, None, self.credentials, mode)
    }

    fn set_identity(&mut self, caller: u32, op: u32, [a, b, c]: [u32; 3]) -> Result<(), u32> {
        let group = matches!(op, SETGID | SETEGID | SETREGID | SETRESGID);
        let flags = dcpu32_os_abi::process::IDS_TO_CANONICAL | if group { 7 } else { 0 };
        let ids = match op {
            SETRESUID | SETRESGID => [a, b, c],
            SETREUID | SETREGID => [a, b, u32::MAX],
            _ => [a, u32::MAX, u32::MAX],
        };
        let ids = (self.translate_ids)(caller, flags, ids)?;
        use dcpu32_os_abi::capability::{SETUID as CAP_SETUID, SETGID as CAP_SETGID};
        let bit = if group { CAP_SETGID } else { CAP_SETUID };
        let privileged = (self.identity_check)(caller, bit, false, self.credentials.user.effective);
        match op {
            SETRESUID => self.credentials.set_user_ids(ids, privileged),
            SETRESGID => self.credentials.set_group_ids(ids, privileged),
            SETREUID => self.credentials.set_user_pair(ids[0], ids[1], privileged),
            SETREGID => self.credentials.set_group_pair(ids[0], ids[1], privileged),
            SETUID | SETEUID => self.credentials.set_user(ids[0], op == SETEUID, privileged),
            SETGID | SETEGID => self.credentials.set_group(ids[0], op == SETEGID, privileged),
            _ => Err(EINVAL),
        }
    }

    fn canonical_owners(&self, caller: u32, uid: u32, gid: u32) -> Result<[u32; 2], u32> {
        let flags = dcpu32_os_abi::process::IDS_TO_CANONICAL | 2;
        let [uid, gid, _] = (self.translate_ids)(caller, flags, [uid, gid, u32::MAX])?;
        Ok([uid, gid])
    }

    fn fchown(&mut self, caller: u32, fd: u32, uid: u32, gid: u32) -> Result<(), u32> {
        let node = self.filesystem_node(fd)?;
        let [uid, gid] = self.canonical_owners(caller, uid, gid)?;
        self.fs.chown(node, None, self.credentials, uid, gid)
    }

    fn filesystem_node(&mut self, fd: u32) -> Result<Node, u32> {
        match self.descriptors.get(fd)? {
            OpenFile::Filesystem(index) => Ok(self.files.file(index).node),
            _ => Err(crate::ENOTSUP),
        }
    }

    fn pty_control(&mut self, fd: u32, operation: u32) -> Result<u32, u32> {
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            return Err(EINVAL);
        };
        let control = match operation {
            PTY_NAME => PtyControl::Name,
            PTY_GRANT => PtyControl::Grant {
                uid: self.credentials.user.real,
                gid: self.credentials.group.real,
            },
            PTY_UNLOCK => PtyControl::Unlock,
            _ => return Err(EINVAL),
        };
        self.fs.pty_control(self.files.file_ref(index).node, control)
    }

    fn getgroups(&self, caller: u32, capacity: usize) -> Result<u32, u32> {
        let groups = self.credentials.supplementary_groups();
        if capacity != 0 {
            if !capacity.is_multiple_of(4) || capacity / 4 < groups.len() {
                return Err(EINVAL);
            }
            if !groups.is_empty() {
                let mut bytes = [0; NGROUPS_MAX * 4];
                for (chunk, out) in groups.chunks(3).zip(bytes.chunks_mut(12)) {
                    let mut canonical = [0; 3];
                    canonical[..chunk.len()].copy_from_slice(chunk);
                    let local = (self.translate_ids)(caller, 7, canonical)?;
                    for (word, id) in out.chunks_exact_mut(4).zip(local) {
                        word.copy_from_slice(&id.to_le_bytes());
                    }
                }
                (self.copy_caller)(caller, &bytes[..groups.len() * 4])?;
            }
        }
        Ok(groups.len() as u32)
    }

    fn setgroups(&mut self, caller: u32, size: usize) -> Result<(), u32> {
        if !(self.identity_check)(caller, dcpu32_os_abi::capability::SETGID, true, self.credentials.user.effective) {
            return Err(EPERM);
        }
        if !size.is_multiple_of(4) || size > NGROUPS_MAX * 4 {
            return Err(EINVAL);
        }
        let mut groups = [0; NGROUPS_MAX];
        let mut bytes = [0; NGROUPS_MAX * 4];
        if size != 0 {
            (self.copy_input)(caller, &mut bytes[..size])?;
            let flags = dcpu32_os_abi::process::IDS_TO_CANONICAL | 7;
            for (out, chunk) in groups[..size / 4].chunks_mut(3).zip(bytes[..size].chunks(12)) {
                let mut ids = [u32::MAX; 3];
                for (id, word) in ids.iter_mut().zip(chunk.chunks_exact(4)) {
                    *id = u32::from_le_bytes(word.try_into().unwrap());
                }
                let canonical = (self.translate_ids)(caller, flags, ids)?;
                out.copy_from_slice(&canonical[..out.len()]);
            }
        }
        self.credentials.set_groups(&groups[..size / 4])
    }

    fn realpath(
        &mut self, caller: u32, length: usize, capacity: usize, allow_missing: bool,
    ) -> Result<u32, u32> {
        if length == 0 {
            return Err(ENOENT);
        }
        let mut input = [0; PATH_MAX - 1];
        let path = input.get_mut(..length).ok_or(ENAMETOOLONG)?;
        if !(length..=PATH_MAX).contains(&capacity) {
            return Err(EINVAL);
        }
        (self.copy_input)(caller, path)?;
        if path.contains(&0) {
            return Err(EINVAL);
        }
        let found = pathname::lookup(
            self.fs, &self.cwd.relative(), self.credentials.effective(), path, FinalLink::Follow,
        )?;
        if !allow_missing || found.node.is_some() {
            found.existing()?;
        }
        let visible = found.path.visible(self.fs, found.mount)?;
        let canonical = visible.c_string();
        if canonical.len() > capacity {
            return Err(ERANGE);
        }
        (self.copy_caller)(caller, canonical)?;
        Ok(canonical.len() as u32)
    }

    fn write_syslog(
        &mut self, caller: u32, length: usize, put: &mut impl FnMut(u8),
    ) -> Result<u32, u32> {
        if !(1..=LOG_RECORD_MAX).contains(&length) {
            return Err(EINVAL);
        }
        if self.terminal.output_stopped() {
            return Err(crate::EAGAIN);
        }
        let mut record = [0; LOG_RECORD_MAX];
        let input = &mut record[..length];
        (self.copy_input)(caller, input)?;
        if input[length - 1] != b'\n' || input[..length - 1].iter().any(|byte| !(b' '..=b'~').contains(byte)) {
            return Err(EINVAL);
        }
        let handle = self.files.terminal_handle(OpenFile::Console(0, End::Write));
        Self::send_terminal(self.fs, self.terminal, handle, input, put)
    }

    fn getentropy(&mut self, caller: u32, length: usize) -> Result<u32, u32> {
        if length > ENTROPY_MAX {
            return Err(EINVAL);
        }
        if length == 0 {
            return Ok(0);
        }
        let mut bytes = [0; ENTROPY_MAX];
        let output = &mut bytes[..length];
        self.fs.read_entropy(output)?;
        (self.copy_caller)(caller, output)?;
        Ok(length as u32)
    }

    fn getcwd(&mut self, caller: u32, size: usize) -> Result<u32, u32> {
        if !(1..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let path = self.cwd.absolute(self.fs)?.visible(self.fs, self.cwd.mount)?;
        let bytes = path.c_string();
        if size < bytes.len() {
            return Err(ERANGE);
        }
        (self.copy_caller)(caller, bytes)?;
        Ok(bytes.len() as u32)
    }

    fn mount_points(&mut self, caller: u32, size: usize) -> Result<u32, u32> {
        if !(1..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let mut output = [0; crate::statvfs::MOUNT_POINTS_MAX];
        let count = self.fs.mount_points(&mut output)?;
        if count > size {
            return Err(ERANGE);
        }
        (self.copy_caller)(caller, &output[..count])?;
        Ok(count as u32)
    }

    fn network_interface(&mut self, caller: u32, size: usize) -> Result<u32, u32> {
        let Some(network) = self.network.as_mut() else { return Ok(0); };
        let Some(interface) = network.interface()? else { return Ok(0); };
        let bytes = interface.to_wire();
        if size < bytes.len() { return Err(ERANGE); }
        (self.copy_caller)(caller, &bytes)?;
        Ok(bytes.len() as u32)
    }

    fn create_socket(&mut self, domain: i32, kind: i32, protocol: i32) -> Result<u32, u32> {
        use crate::socket::{AF_INET, AF_INET6, IPPROTO_TCP, IPPROTO_UDP};
        if domain == crate::netlink::AF_NETLINK {
            let flags = kind as u32 & SOCKET_FLAGS;
            let base = kind & !(SOCKET_FLAGS as i32);
            if protocol != crate::netlink::NETLINK_ROUTE { return Err(crate::EPROTONOSUPPORT); }
            if !matches!(base, crate::netlink::SOCK_RAW | crate::socket::SOCK_DGRAM) { return Err(crate::EPROTONOSUPPORT); }
            let fd = self.descriptors.socket(SocketKind::Datagram, flags, self.files)?;
            let index = self.descriptors.socket_index(fd)?;
            self.files.socket(index).network_group = self.network_group;
            self.files.socket(index).netlink = Some((0,base));
            return Ok(fd);
        }
        if !matches!(domain, AF_INET | AF_INET6) {
            let (kind, flags) = socket_type(domain, kind, protocol)?;
            let fd = self.descriptors.socket(kind, flags, self.files)?;
            let index = self.descriptors.socket_index(fd)?;
            self.files.socket(index).network_group = self.network_group;
            return Ok(fd);
        }
        let (kind, flags) = crate::socket::socket_kind(kind)?;
        let transport = match (domain, kind, protocol) {
            (AF_INET, SocketKind::Stream, 0 | IPPROTO_TCP) => InternetSocket::Tcp4,
            (AF_INET6, SocketKind::Stream, 0 | IPPROTO_TCP) => InternetSocket::Tcp6,
            (AF_INET, SocketKind::Datagram, 0 | IPPROTO_UDP) => InternetSocket::Udp4,
            (AF_INET6, SocketKind::Datagram, 0 | IPPROTO_UDP) => InternetSocket::Udp6,
            _ => return Err(crate::EPROTONOSUPPORT),
        };
        let network = self.network.as_mut().ok_or(crate::EAFNOSUPPORT)?;
        self.descriptors.internet_socket(kind, flags, self.files, || network.open(transport))
    }

    fn listen_socket(&mut self, fd: u32, backlog: i32) -> Result<u32, u32> {
        let index = self.descriptors.socket_index(fd)?;
        if let Some(handle) = self.files.socket(index).internet {
            if self.files.socket(index).kind == SocketKind::Datagram {
                return Err(crate::EOPNOTSUPP);
            }
            self.network.as_mut().ok_or(crate::ENODEV)?.listen(handle, backlog)?;
            self.files.socket(index).internet_listening();
            Ok(0)
        } else {
            self.descriptors.listen(fd, backlog, self.files)
        }
    }

    fn bind_socket(&mut self, caller: u32, fd: u32, size: usize) -> Result<(), u32> {
        let index = self.descriptors.socket_index(fd)?;
        if let Some(handle) = self.files.socket(index).internet {
            let address = internet_address(size, |bytes| (self.copy_input)(caller, bytes))?;
            return self.network.as_mut().ok_or(crate::ENODEV)?.bind(handle, address);
        }
        if self.files.connecting(index) {
            return Err(EINVAL);
        }
        let socket = self.files.socket(index);
        if socket.binding.is_some() || (socket.kind != SocketKind::Datagram && socket.is_connected()) {
            return Err(EINVAL);
        }
        let address = self.socket_address(caller, size)?;
        let inode = if let Some(name) = address.abstract_name() {
            self.files.bind_abstract(index, name)?
        } else {
            let path = address.path().ok_or(EINVAL)?;
            pathname::with_entry(
            self.fs, &self.cwd.relative(), self.credentials.effective(), path, FinalLink::Entry,
            |fs, found| fs.bind_socket(found, self.credentials, || self.files.tmp_pins() | self.process_pins),
            )?
        };
        self.files.socket(index).binding = Some((inode, address));
        Ok(())
    }

    fn socket_address(&self, caller: u32, size: usize) -> Result<UnixAddress, u32> {
        let mut address = [0; ADDRESS_BYTES];
        let bytes = address.get_mut(..size).filter(|bytes| bytes.len() > 2).ok_or(EINVAL)?;
        (self.copy_input)(caller, bytes)?;
        UnixAddress::decode(bytes)
    }

    /// Returns true while a blocking connection attempt is queued.
    fn connect_socket(
        &mut self, caller: u32, index: usize, size: usize, clock: fn() -> Result<u64, u32>,
    ) -> Result<bool, u32> {
        let datagram = self.files.socket(index).kind == SocketKind::Datagram;
        if !datagram {
            self.files.check_connect(index)?;
        }
        let address = self.socket_address(caller, size)?;
        let inode = socket_inode(self.files, index, self.fs, self.cwd, self.credentials, &address)?;
        if datagram {
            let peer = self.files.datagram_target(inode)?;
            self.files.connect_datagram(index, Some(peer))?;
            Ok(false)
        } else {
            self.files.start_connect(index, inode, clock)
        }
    }

    fn socket_option(&mut self, fd: u32, level: i32, option: i32) -> Result<u64, u32> {
        use crate::socket::{IPPROTO_IP, IP_ADD_MEMBERSHIP, IP_DROP_MEMBERSHIP, IPV6_JOIN_GROUP, IPV6_LEAVE_GROUP};
        use crate::socket::{IPPROTO_IPV6, IPV6_V6ONLY, IPPROTO_TCP, TCP_NODELAY, SOL_SOCKET, SO_BROADCAST, SO_REUSEADDR};
        let index = self.descriptors.socket_index(fd)?;
        if matches!((level, option), (IPPROTO_IP, IP_ADD_MEMBERSHIP | IP_DROP_MEMBERSHIP)
            | (IPPROTO_IPV6, IPV6_JOIN_GROUP | IPV6_LEAVE_GROUP))
        {
            return Err(crate::EOPNOTSUPP);
        }
        if matches!((level, option), (IPPROTO_IPV6, IPV6_V6ONLY) | (IPPROTO_TCP, TCP_NODELAY)
            | (SOL_SOCKET, SO_BROADCAST | SO_REUSEADDR))
        {
            return self.internet_option(index, level, option, None);
        }
        if (level, option) == (crate::socket::SOL_SOCKET, crate::socket::SO_ERROR) {
            if let Some(handle) = self.files.socket(index).internet {
                let network = self.network.as_mut().ok_or(crate::ENODEV)?;
                return network.socket_error(handle).map(u64::from);
            }
        }
        self.files.socket(index).option(level, option)
    }

    fn multicast_membership(&mut self, caller: u32, fd: u32, operation: u32, option: i32, size: usize) -> Result<(), u32> {
        use crate::socket::{IP_ADD_MEMBERSHIP, IP_DROP_MEMBERSHIP, IPV6_JOIN_GROUP, IPV6_LEAVE_GROUP};
        let (join, length) = match (operation, option) {
            (SOCKET_IPV4_MEMBERSHIP, IP_ADD_MEMBERSHIP) => (true, IPV4_MEMBERSHIP_BYTES),
            (SOCKET_IPV4_MEMBERSHIP, IP_DROP_MEMBERSHIP) => (false, IPV4_MEMBERSHIP_BYTES),
            (SOCKET_IPV6_MEMBERSHIP, IPV6_JOIN_GROUP) => (true, IPV6_MEMBERSHIP_BYTES),
            (SOCKET_IPV6_MEMBERSHIP, IPV6_LEAVE_GROUP) => (false, IPV6_MEMBERSHIP_BYTES),
            _ => return Err(crate::ENOPROTOOPT),
        };
        let index = self.descriptors.socket_index(fd)?;
        let handle = self.files.socket(index).internet.ok_or(crate::ENOPROTOOPT)?;
        let mut bytes = [0; IPV6_MEMBERSHIP_BYTES];
        if size != length {
            return Err(EINVAL);
        }
        (self.copy_input)(caller, &mut bytes[..length])?;
        let membership = if operation == SOCKET_IPV4_MEMBERSHIP {
            MulticastGroup::V4 {
                group: <[u8; 4]>::try_from(&bytes[..4]).unwrap().into(),
                interface: <[u8; 4]>::try_from(&bytes[4..8]).unwrap().into(),
            }
        } else {
            MulticastGroup::V6 {
                group: <[u8; 16]>::try_from(&bytes[..16]).unwrap().into(),
                index: u32::from_le_bytes(bytes[16..].try_into().unwrap()),
            }
        };
        self.network.as_mut().ok_or(crate::ENODEV)?.multicast_membership(handle, membership, join)
    }

    fn internet_option(&mut self, index: usize, level: i32, option: i32, value: Option<i32>) -> Result<u64, u32> {
        use crate::socket::{IPPROTO_IPV6, IPV6_V6ONLY, IPPROTO_TCP, TCP_NODELAY, SOL_SOCKET, SO_BROADCAST, SO_REUSEADDR};
        let handle = self.files.socket(index).internet.ok_or(crate::ENOPROTOOPT)?;
        let network = self.network.as_mut().ok_or(crate::ENODEV)?;
        let kind = network.kind(handle)?;
        match (level, option) {
            (IPPROTO_IPV6, IPV6_V6ONLY) if kind.ipv6() =>
                network.v6only(handle, value.map(|value| value != 0)).map(u64::from),
            (IPPROTO_TCP, TCP_NODELAY) if !kind.datagram() =>
                network.tcp_nodelay(handle, value.map(|s| s != 0)).map(u64::from),
            (SOL_SOCKET, SO_BROADCAST) if kind.datagram() =>
                network.udp_broadcast(handle, value.map(|value| value != 0)).map(u64::from),
            (SOL_SOCKET, SO_REUSEADDR) =>
                network.reuseaddr(handle, value.map(|value| value != 0)).map(u64::from),
            _ => Err(crate::ENOPROTOOPT),
        }
    }

    fn socket_name(&mut self, caller: u32, fd: u32, size: usize, peer: bool) -> Result<u32, u32> {
        let index = self.descriptors.socket_index(fd)?;
        if let Some(handle) = self.files.socket(index).internet {
            let endpoint = self.network.as_mut().ok_or(crate::ENODEV)?.endpoint(handle, peer)?;
            return crate::socket::with_internet_bytes(endpoint, |bytes| {
                let count = size.min(bytes.len());
                if count != 0 {
                    (self.copy_caller)(caller, &bytes[..count])?;
                }
                Ok(bytes.len() as u32)
            });
        }
        let address = if peer && self.files.packet_id(index).is_some() {
            self.files.packet_peer_name(index)?
        } else if peer {
            let socket = self.files.socket(index);
            socket.queues.ok_or(crate::ENOTCONN)?;
            socket.peer
        } else {
            self.files.socket(index).address()
        };
        let bytes = address.bytes();
        let count = bytes.len().min(size);
        if count != 0 {
            (self.copy_caller)(caller, &bytes[..count])?;
        }
        Ok(bytes.len() as u32)
    }

    fn fstat(&mut self, fd: u32) -> Result<Stat, u32> {
        Ok(match self.descriptors.get(fd)? {
            OpenFile::Filesystem(index) => self.fs.stat(self.files.file(index).node)?,
            OpenFile::Pipe(index, _) => {
                let mut s=Stat::device(3,index as u64+1,S_IFIFO|0o600);
                (s.st_uid,s.st_gid)=self.fs.proc_links.pipe_owner[index];s
            },
            OpenFile::Socket(index) => Stat::device(5, index as u64 + 1, S_IFSOCK | 0o600),
            OpenFile::Console(..) => {
                let mut tty = Stat::device(2, 1, S_IFCHR | 0o600);
                tty.st_rdev = crate::terminal::TTY_RDEV;
                tty.st_atim = self.fs.console_atime;
                if let Some(Node::Remote(console, _)) = self.fs.console_node()? {
                    tty.st_mode = console.st_mode;
                    tty.st_ctim = console.st_ctim;
                }
                tty
            }
        })
    }

    fn positioned_vector_offset(&self, caller: u32, to_client: bool) -> Result<u64, u32> {
        u64::try_from((self.vector_offset)(caller, to_client)?).map_err(|_| EINVAL)
    }

    fn pin_file_for_io(&mut self, fd: u32, sync: bool) -> Result<(u32, u32), u32> {
        let file = self.descriptors.get(fd)?;
        if sync {
            self.files.sync_node(file)?;
        } else {
            let OpenFile::Filesystem(index) = file else { return Err(ESPIPE); };
            let description = *self.files.file_ref(index);
            if description.fifo.is_some()
                || !description.node.supports_async_io(self.fs.stat(description.node)?.st_mode)
            {
                return Err(ESPIPE);
            }
        }
        self.descriptors.pin_io(file, self.files).map(|key| (key, io_description(file)))
    }

    fn positioned_file(&self, file: OpenFile, writing: bool) -> Result<(usize, FileDescription), u32> {
        match file {
            OpenFile::Filesystem(index) => {
                let file = *self.files.file_ref(index);
                if file.node.is_device_stream() {
                    return Err(ESPIPE);
                }
                let allowed = if writing { file.can_write() } else { file.can_read() };
                if !allowed {
                    return Err(EBADF);
                }
                if file.fifo.is_some() {
                    return Err(ESPIPE);
                }
                Ok((index, file))
            }
            OpenFile::Console(_, end) | OpenFile::Pipe(_, end) => {
                if (end == End::Write) == writing { Err(ESPIPE) } else { Err(EBADF) }
            }
            OpenFile::Socket(_) => Err(ESPIPE),
        }
    }

    fn pread_buffer(&mut self, caller: u32, capacity: usize) -> Result<u32, u32> {
        if !(PREAD_HEADER..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&capacity) {
            return Err(EINVAL);
        }
        let mut request = [0; PREAD_HEADER];
        (self.copy_input)(caller, &mut request)?;
        let fd = u32::from_le_bytes(request[..4].try_into().unwrap());
        let size = u32::from_le_bytes(request[4..8].try_into().unwrap()) as usize;
        let offset = i64::from_le_bytes(request[8..].try_into().unwrap());
        if offset < 0 || size > capacity {
            return Err(EINVAL);
        }
        let (_, file) = self.positioned_file(self.descriptors.get(fd)?, false)?;
        let data = self.scratch.get_mut(..size).ok_or(ENOSYS)?;
        let count = self.mapping_writes.read(self.files, self.fs, file, offset as u64, data)?;
        if count != 0 {
            (self.copy_caller)(caller, &data[..count])?;
        }
        Ok(count as u32)
    }

    fn pwrite_buffer(&mut self, caller: u32, fd: u32, size: usize) -> Result<u32, u32> {
        if !(PWRITE_HEADER..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let (_, file) = self.positioned_file(self.descriptors.get(fd)?, true)?;
        let data = self.scratch.get_mut(..size).ok_or(ENOSYS)?;
        (self.copy_input)(caller, data)?;
        let offset = i64::from_le_bytes(data[..PWRITE_HEADER].try_into().unwrap());
        if offset < 0 {
            return Err(EINVAL);
        }
        let (count, _) = self.fs.write(
            file.node, offset as u64, file.flags & !O_APPEND, &data[PWRITE_HEADER..], &mut self.size_limit,
        )?;
        self.fs.finish_write(file.node, file.flags, count)?;
        Ok(count as u32)
    }

    fn read_buffer(
        &mut self, caller: u32, target: FileTarget, size: usize, vector: bool, position: Option<u64>,
    ) -> Result<u32, u32> {
        let descriptor = target.resolve(self.descriptors)?;
        let (index, description) = if position.is_some() {
            self.positioned_file(descriptor, false)?
        } else {
            let index = match descriptor {
                OpenFile::Filesystem(index) => index,
                OpenFile::Console(_, End::Read) | OpenFile::Pipe(_, End::Read) => return Err(crate::ENOTSUP),
                _ => return Err(EBADF),
            };
            let description = *self.files.file_ref(index);
            if !description.can_read() {
                return Err(EBADF);
            }
            if description.fifo.is_some() {
                return Err(crate::ENOTSUP);
            }
            (index, description)
        };
        let capacity = dcpu32_os_abi::IO_BUFFER_MAX;
        if (!vector && !(1..=capacity).contains(&size)) || size > i32::MAX as usize {
            return Err(EINVAL);
        }
        let mut offset = position.unwrap_or(description.offset);
        let mut done = 0;
        while done < size {
            let chunk = (size - done).min(capacity);
            let buffer = self.scratch.get_mut(..chunk).ok_or(ENOSYS)?;
            let result = self.mapping_writes.read(self.files, self.fs, description, offset, buffer).and_then(|count| {
                if count != 0 {
                    (self.copy_caller)(caller, &buffer[..count])?;
                }
                Ok(count)
            });
            match result {
                Ok(count) => {
                    offset += count as u64;
                    if position.is_none() {
                        self.files.file(index).offset = offset;
                    }
                    done += count;
                    if count < chunk {
                        break;
                    }
                }
                Err(_) if done != 0 => break,
                Err(errno) => return Err(errno),
            }
        }
        Ok(done as u32)
    }

    fn write_buffer(
        &mut self, caller: u32, target: FileTarget, size: usize, vector: bool, position: Option<u64>,
        put: &mut impl FnMut(u8),
    ) -> Result<u32, u32> {
        let descriptor = target.resolve(self.descriptors)?;
        let capacity = dcpu32_os_abi::IO_BUFFER_MAX;
        if (!vector && !(1..=capacity).contains(&size)) || size > i32::MAX as usize {
            return Err(EINVAL);
        }
        let terminal = self.files.terminal_handle(descriptor);
        let result = if position.is_some() {
            Some(self.positioned_file(descriptor, true)?)
        } else {
            match (descriptor, self.files.terminal_access(descriptor)) {
                (file, Some((_, writable))) if vector || terminal.is_some() => {
                    if !writable {
                        return Err(EBADF);
                    }
                    if !self.can_write_terminal(caller, file, size)? {
                        let count = size.min(self.terminal_buffer.len());
                        (self.copy_input)(caller, &mut self.terminal_buffer[..count])?;
                        self.output_wait = Some(OutputWait::Write(TerminalWrite { file, count }));
                        return Ok(0);
                    }
                    None
                }
                (OpenFile::Filesystem(index), _) => {
                    let file = *self.files.file_ref(index);
                    if !file.can_write() {
                        return Err(EBADF);
                    }
                    if file.fifo.is_some() {
                        return Err(crate::ENOTSUP);
                    }
                    Some((index, file))
                }
                _ if vector => return Err(EBADF),
                _ => return Err(crate::ENOTSUP),
            }
        };
        let mut offset = position.unwrap_or_else(|| result.map_or(0, |(_, file)| file.offset));
        let mut done = 0;
        while done < size {
            let chunk = (size - done).min(capacity);
            let buffer = self.scratch.get_mut(..chunk).ok_or(ENOSYS)?;
            let count = (self.copy_input)(caller, buffer).and_then(|()| {
                if let Some((_, file)) = result {
                    // Queued writes obey the description's append status.
                    let flags = if position.is_some() && matches!(target, FileTarget::Descriptor(_)) {
                        file.flags & !O_APPEND
                    } else {
                        file.flags
                    };
                    let (count, next) = self.fs.write(file.node, offset, flags, buffer, &mut self.size_limit)?;
                    offset = next;
                    Ok(count as u32)
                } else {
                    Self::send_terminal(self.fs, self.terminal, terminal, buffer, put)
                }
            });
            match count {
                Ok(count) => {
                    let count = count as usize;
                    done += count;
                    if count < chunk {
                        break;
                    }
                }
                Err(_) if done != 0 => break,
                Err(errno) => return Err(errno),
            }
        }
        if let Some((index, file)) = result {
            self.fs.finish_write(file.node, file.flags, done)?;
            if position.is_none() {
                self.files.file(index).offset = offset;
            }
        }
        Ok(done as u32)
    }

    fn write_file(
        fs: &mut FileSystem<'_, D>, description: &mut FileDescription, bytes: &[u8], limit: &mut FileSizeLimit,
    ) -> Result<u32, u32> {
        if !description.can_write() {
            return Err(EBADF);
        }
        let (count, next) = fs.write(description.node, description.offset, description.flags, bytes, limit)?;
        fs.finish_write(description.node, description.flags, count)?;
        description.offset = next;
        Ok(count as u32)
    }

    fn getdents(&mut self, caller: u32, fd: u32, size: usize, flags: u32, legacy: bool) -> Result<u32, u32> {
        let index = match self.descriptors.get(fd)? {
            OpenFile::Filesystem(index) => index,
            OpenFile::Console(_, End::Write) | OpenFile::Pipe(_, End::Write) => return Err(EBADF),
            _ => return Err(ENOTDIR),
        };
        let description = self.files.file_ref(index);
        if !description.node.is_directory() {
            return Err(ENOTDIR);
        }
        if !description.can_read() {
            return Err(EBADF);
        }
        let entry_size = if legacy { LEGACY_DIRENT_BYTES } else { DIRENT_BYTES };
        if flags & !DT_FORCE_TYPE != 0 || !(entry_size..=dcpu32_os_abi::IO_BUFFER_MAX).contains(&size) {
            return Err(EINVAL);
        }
        let buffer = self.scratch.get_mut(..size).ok_or(ENOSYS)?;
        let (count, next) = if legacy {
            // Read one entry so EOVERFLOW can leave the offending name pending.
            let mut entry = [0; DIRENT_BYTES];
            let (count, next) = self.fs.read_dir(description.node, description.offset, &mut entry)?;
            if count == 0 {
                (0, next)
            } else {
                if !entry[16..LEGACY_DIRENT_BYTES].contains(&0) {
                    return Err(EOVERFLOW);
                }
                buffer[..LEGACY_DIRENT_BYTES].copy_from_slice(&entry[..LEGACY_DIRENT_BYTES]);
                buffer[8..10].copy_from_slice(&(LEGACY_DIRENT_BYTES as u16).to_le_bytes());
                (LEGACY_DIRENT_BYTES, next)
            }
        } else {
            self.fs.read_dir(description.node, description.offset, buffer)?
        };
        if flags & DT_FORCE_TYPE != 0
            && buffer[..count].chunks_exact(entry_size).any(|entry| entry[10] == DT_UNKNOWN)
        {
            if let Ok(base) = Self::directory_at_fd(self.fs, self.descriptors, self.files, fd) {
                for entry in buffer[..count].chunks_exact_mut(entry_size) {
                    if entry[10] != DT_UNKNOWN {
                        continue;
                    }
                    let Some(end) = entry[16..].iter().position(|&byte| byte == 0) else { continue };
                    let name = &entry[16..16 + end];
                    if name.is_empty() || name.contains(&b'/') {
                        continue;
                    }
                    let Ok(stat) = Pathname::stat(
                        &base, self.fs, self.credentials, name, FinalLink::NoFollow, LookupMetadata::Full,
                    ) else { continue };
                    // A directory entry can have been replaced since read_dir.
                    if stat.st_ino == u64::from_le_bytes(entry[..8].try_into().unwrap()) {
                        entry[10] = match ((stat.st_mode & S_IFMT) >> 12) as u8 {
                            kind @ (dirent::DT_FIFO | dirent::DT_CHR | dirent::DT_DIR | dirent::DT_BLK
                                | dirent::DT_REG | dirent::DT_LNK | dirent::DT_SOCK) => kind,
                            _ => DT_UNKNOWN,
                        };
                    }
                }
            }
        }
        if count != 0 {
            (self.copy_caller)(caller, &buffer[..count])?;
        }
        self.files.file(index).offset = next;
        Ok(count as u32)
    }

    fn directory_position(&mut self, fd: u32, position: Option<u64>) -> Result<u64, u32> {
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            return Err(ENOTDIR);
        };
        let description = self.files.file(index);
        if !description.node.is_directory() {
            return Err(ENOTDIR);
        }
        if !description.can_read() {
            return Err(EBADF);
        }
        if let Some(position) = position {
            description.offset = position;
        }
        Ok(description.offset)
    }

    fn seek(&mut self, fd: u32, offset: i64, whence: u32) -> Result<i64, u32> {
        let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
            return Err(ESPIPE);
        };
        let file = self.files.file(index);
        if file.fifo.is_some() || file.node.is_device_stream() {
            return Err(ESPIPE);
        }
        if file.node.is_directory() && !(whence == SEEK_SET || (whence == SEEK_CUR && offset == 0)) {
            return Err(EINVAL);
        }
        if matches!(whence, FILE_POSITION_DATA | FILE_POSITION_HOLE) {
            let start = u64::try_from(offset).map_err(|_| EINVAL)?;
            let operation = if whence == FILE_POSITION_DATA { SEEK_DATA } else { SEEK_HOLE };
            let next = self.fs.seek_region(file.node, start, operation)?;
            let result = i64::try_from(next).map_err(|_| EOVERFLOW)?;
            file.offset = next;
            return Ok(result);
        }
        let base = match whence {
            SEEK_SET => 0,
            SEEK_CUR => file.offset,
            SEEK_END => self.fs.stat(file.node)?.st_size as u64,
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
        self.files.terminal_access(self.descriptors.get(fd)?).map(|_| ()).ok_or(ENOTTY)
    }

    fn terminal_config_owner(&self, caller: u32, fd: u32) -> Result<OpenFile, u32> {
        let file = self.descriptors.get(fd)?;
        let (_, writable) = self.files.terminal_access(file).ok_or(ENOTTY)?;
        if !writable {
            return Err(EBADF);
        }
        (self.terminal_access)(caller, SIGTTOU)?;
        if self.files.terminal_handshake_owner.is_some_and(|owner| owner != file) {
            return Err(crate::EBUSY);
        }
        Ok(file)
    }

    fn apply_terminal_handshake(
        &mut self,
        file: OpenFile,
        lines: u8,
        resume_at: u32,
        stop_at: u32,
    ) -> Result<(), u32> {
        self.terminal.set_input_handshake(lines, resume_at, stop_at, self.terminal_output_line)?;
        self.files.terminal_handshake_owner = (lines != 0).then_some(file);
        Ok(())
    }

    fn wants_terminal_initialization(&self, flags: u32) -> bool {
        flags & crate::O_TTY_INIT != 0 && !self.files.has_open_terminal()
    }

    fn finish_open(&mut self, caller: u32, fd: u32, flags: u32, initialize_terminal: bool) {
        if initialize_terminal && self.check_terminal(fd).is_ok() {
            self.terminal.set_attrs(Termios::INITIAL);
            self.terminal.window_size = WinSize::INITIAL;
        }
        self.attach_uts(fd);
        if flags & crate::O_NOCTTY == 0 {
            if let Ok(Some(slave)) = self.pty_description(fd).map(|node| node.and_then(Node::pty_slave)) {
                let _ = (self.terminal_control)(caller, [dcpu32_os_abi::terminal::ATTACH, slave.number(), 0, 0]);
            }
        }
    }

    fn terminal_group(&self, caller: u32, fd: u32, operation: u32, group: u32) -> Result<u32, u32> {
        use dcpu32_os_abi::terminal::{GET, SET_FOREGROUND};
        if let Some(node) = self.pty_description(fd)? {
            let slave = node.pty_slave().ok_or(ENOTTY)?;
            let control = match operation {
                TCSETPGRP => SET_FOREGROUND,
                TCGETPGRP | TCGETSID => GET,
                _ => return Err(EINVAL),
            };
            let [_, session, foreground, _] = (self.terminal_control)(
                caller, [control, slave.number(), if control == GET { 0 } else { group }, 0],
            )?;
            return Ok(if operation == TCGETSID { session } else { foreground });
        }
        self.check_terminal(fd)?;
        match operation {
            TCGETSID => (self.terminal_session)(caller),
            TCGETPGRP => (self.foreground)(caller, 0),
            TCSETPGRP if group != 0 => (self.foreground)(caller, group),
            _ => Err(EINVAL),
        }
    }

    fn terminal_name(&mut self, fd: u32) -> Result<u32, u32> {
        match self.descriptors.get(fd)? {
            OpenFile::Console(..) => Ok(crate::terminal::TTY_RDEV),
            OpenFile::Filesystem(index) => {
                let node = self.files.file_ref(index).node;
                if !node.is_pty() {
                    return node.terminal_device().map(|device| device as u32).ok_or(ENOTTY);
                }
                let open = self.fs.pty_stat(node)?;
                if let Some(slave) = crate::pty::PtyId::from_slave_device(open.st_rdev) {
                    let mut buffer = [0; crate::TTY_NAME_MAX];
                    let path = slave.slave_path(&mut buffer)?;
                    let published = pathname::lookup(
                        self.fs, &WorkingDirectory::ROOT.relative(), self.credentials.effective(),
                        path.to_bytes(), FinalLink::Follow,
                    ).and_then(|found| found.existing())
                        .map_err(|error| if error == ENOENT { crate::ENODEV } else { error })?;
                    let published = self.fs.stat(published)?;
                    if (open.st_dev, open.st_ino, open.st_rdev)
                        != (published.st_dev, published.st_ino, published.st_rdev)
                    {
                        return Err(crate::ENODEV);
                    }
                }
                Ok(open.st_rdev)
            }
            _ => Err(ENOTTY),
        }
    }

    fn get_window_size(&mut self, fd: u32) -> Result<u32, u32> {
        if let Some(node) = self.pty_description(fd)? {
            return self.fs.pty_control(node, PtyControl::WindowSize);
        }
        self.check_terminal(fd).map(|()| self.terminal.window_size.encode())
    }

    fn terminal_output_state(&mut self, fd: u32) -> Result<(u64, u32), u32> {
        let (device, generation) = if let Some(node) = self.pty_description(fd)? {
            let slave = node.pty_slave().ok_or(ENOTTY)?;
            (slave.number(), self.fs.pty_control(node, PtyControl::OutputGeneration)?)
        } else {
            self.check_terminal(fd)?;
            (0, self.terminal.output_generation()?)
        };
        let epoch = if let Some(epoch) = *self.terminal_epoch {
            epoch
        } else {
            let mut bytes = [0; 8];
            self.fs.read_entropy(&mut bytes)?;
            let epoch = u64::from_le_bytes(bytes);
            *self.terminal_epoch = Some(epoch);
            epoch
        };
        Ok((epoch ^ u64::from(device), generation))
    }

    fn set_window_size(&mut self, caller: u32, fd: u32, size: WinSize) -> Result<(), u32> {
        if let Some(node) = self.pty_description(fd)? {
            check_pty_change(self.terminal_control, caller, node, false)?;
            return self.fs.pty_control(node, PtyControl::SetWindowSize(size)).map(|_| ());
        }
        self.check_terminal(fd)?;
        (self.terminal_access)(caller, SIGTTOU)?;
        let previous = self.terminal.window_size;
        if size != previous {
            self.terminal.window_size = size;
            if !(self.terminal_signal)(SIGWINCH) {
                self.terminal.window_size = previous;
                return Err(EIO);
            }
            self.terminal.record_output(1);
        }
        Ok(())
    }

    fn can_write_terminal(&mut self, caller: u32, file: OpenFile, size: usize) -> Result<bool, u32> {
        if size == 0 {
            return Ok(true);
        }
        if self.terminal.attrs.c_lflag & TOSTOP != 0 {
            (self.terminal_access)(caller, SIGTTOU)?;
        }
        if !self.terminal.output_stopped() {
            return Ok(true);
        }
        if self.files.is_nonblocking(file) {
            return Err(crate::EAGAIN);
        }
        Ok(false)
    }

    fn send_terminal(
        fs: &mut FileSystem<'_, D>, terminal: &mut Terminal, handle: Option<RemoteHandle>,
        input: &[u8], put: &mut impl FnMut(u8),
    ) -> Result<u32, u32> {
        if let Some(handle) = handle {
            fs.write_terminal(handle, input, &mut |bytes| terminal.write(bytes, &mut *put))
                .map(|count| count as u32)
        } else {
            terminal.write(input, put);
            Ok(input.len() as u32)
        }
    }

    fn pty_description(&self, fd: u32) -> Result<Option<Node>, u32> {
        let file = self.descriptors.get(fd)?;
        Ok(match file {
            OpenFile::Filesystem(index) => {
                let node = self.files.file_ref(index).node;
                node.is_pty().then_some(node)
            }
            _ => None,
        })
    }

    fn get_terminal_attrs(&mut self, fd: u32) -> Result<Termios, u32> {
        if let Some(node) = self.pty_description(fd)? {
            return self.fs.pty_attrs(node, None);
        }
        self.check_terminal(fd)?;
        Ok(self.terminal.attrs)
    }

    fn set_attrs(
        &mut self,
        caller: u32,
        fd: u32,
        action: u32,
        attrs: impl FnOnce(Termios) -> Result<Termios, u32>,
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Result<u32, u32> {
        let pty = self.pty_description(fd)?;
        if pty.is_none() {
            self.check_terminal(fd)?;
        }
        if !matches!(action, TCSANOW | TCSADRAIN | TCSAFLUSH) {
            return Err(EINVAL);
        }
        if let Some(node) = pty {
            check_pty_change(self.terminal_control, caller, node, false)?;
            let previous = self.fs.pty_attrs(node, None)?;
            let change = (action, attrs(previous)?);
            if action == TCSANOW {
                return self.fs.pty_attrs(node, Some(change)).map(|_| 0);
            }
            return self.pty_drain(fd, node, Some(change));
        }
        // A background caller may retry the original trap. Keep its grant
        // intact until the terminal access check succeeds.
        (self.terminal_access)(caller, SIGTTOU)?;
        let change = TerminalAttrs {
            attrs: attrs(self.terminal.attrs)?.apply_speeds()?,
            flush: action == TCSAFLUSH,
        };
        if action != TCSANOW && self.terminal.output_pending() {
            self.output_wait = Some(OutputWait::Drain(TerminalDrain::Console(Some(change))));
        } else {
            change.apply(self.terminal, || get(false))?;
        }
        Ok(0)
    }

    fn drain_terminal(&mut self, caller: u32, fd: u32) -> Result<u32, u32> {
        if let Some(node) = self.pty_description(fd)? {
            check_pty_change(self.terminal_control, caller, node, false)?;
            return self.pty_drain(fd, node, None);
        }
        self.check_terminal(fd)?;
        (self.terminal_access)(caller, SIGTTOU)?;
        if self.terminal.output_pending() {
            self.output_wait = Some(OutputWait::Drain(TerminalDrain::Console(None)));
        }
        Ok(0)
    }

    fn pty_drain(
        &mut self, fd: u32, node: Node, change: Option<(u32, Termios)>,
    ) -> Result<u32, u32> {
        let result = TerminalDrain::complete_pty(self.fs, node, change);
        if result == Err(crate::EAGAIN) {
            let OpenFile::Filesystem(index) = self.descriptors.get(fd)? else {
                return Err(ENOTTY);
            };
            self.output_wait = Some(OutputWait::Drain(TerminalDrain::Pty { index, change }));
            return Ok(0);
        }
        result.map(|()| 0)
    }

    fn send_terminal_break(&mut self, caller: u32, fd: u32) -> Result<u32, u32> {
        if let Some(node) = self.pty_description(fd)? {
            check_pty_change(self.terminal_control, caller, node, false)?;
            return self.fs.pty_control(node, PtyControl::SendBreak);
        }
        self.check_terminal(fd)?;
        (self.terminal_access)(caller, SIGTTOU)?;
        // The byte-stream console has no serial line on which to send a break.
        Ok(0)
    }

    fn flush_terminal(
        &mut self,
        caller: u32,
        fd: u32,
        queue: u32,
        mut get: impl FnMut(bool) -> Result<Option<u8>, u32>,
    ) -> Result<u32, u32> {
        if let Some(node) = self.pty_description(fd)? {
            check_pty_change(self.terminal_control, caller, node, false)?;
            return self.fs.pty_control(node, PtyControl::Flush { queue });
        }
        self.check_terminal(fd)?;
        if !matches!(queue, TCIFLUSH | TCOFLUSH | TCIOFLUSH) {
            return Err(EINVAL);
        }
        (self.terminal_access)(caller, SIGTTOU)?;
        if queue != TCOFLUSH {
            discard_terminal_input(self.terminal, || get(false))?;
        }
        if queue != TCIFLUSH {
            self.terminal.discard_output();
        }
        Ok(0)
    }
}

fn controlling_pty(
    control: fn(u32, Message) -> Result<Message, u32>, console: fn(u32) -> Result<u32, u32>, caller: u32,
) -> Result<Option<crate::pty::PtyId>, u32> {
    match control(caller, [dcpu32_os_abi::terminal::GET, 0, 0, 0]) {
        Ok([id, _, _, _]) => crate::pty::PtyId::from_number(id).map(Some).ok_or(EIO),
        Err(ENOTTY | ENOSYS) => console(caller).map(|_| None),
        Err(error) => Err(error),
    }
}

fn open_terminal(
    control: fn(u32, Message) -> Result<Message, u32>, console: fn(u32) -> Result<u32, u32>, caller: u32,
) -> Result<Option<crate::pty::PtyId>, u32> {
    controlling_pty(control, console, caller).map_err(|error| if error == ENOTTY { ENXIO } else { error })
}

fn socket_inode<D: BlockDevice>(
    files: &OpenFiles, socket: usize, fs: &mut FileSystem<'_, D>, cwd: &WorkingDirectory, credentials: &Credentials, address: &UnixAddress,
) -> Result<(u32, u64), u32> {
    if let Some(name) = address.abstract_name() {
        return files.abstract_socket(socket, name).ok_or(crate::ECONNREFUSED);
    }
    pathname::with_entry(
        fs, &cwd.relative(), credentials.effective(), address.path().ok_or(EINVAL)?, FinalLink::Follow,
        |fs, found| fs.connect_socket(found, credentials),
    )
}

fn internet_address(size: usize, copy: impl FnOnce(&mut [u8]) -> Result<(), u32>) -> Result<core::net::SocketAddr, u32> {
    use crate::socket::{decode_internet, IPV4_ADDRESS_BYTES, IPV6_ADDRESS_BYTES};
    if !matches!(size, IPV4_ADDRESS_BYTES | IPV6_ADDRESS_BYTES) {
        return Err(EINVAL);
    }
    let mut address = [0; IPV6_ADDRESS_BYTES];
    copy(&mut address[..size])?;
    decode_internet(&address[..size])
}

fn socket_value_reply(result: Result<u64, u32>) -> Message {
    match result {
        Ok(value) => [0, value as u32, (value >> 32) as u32, 0],
        Err(errno) => [errno, 0, 0, 0],
    }
}

fn read_reply(count: u32, bytes: [u8; INLINE]) -> Message {
    let [a, b, c, d, e, f, g, h] = bytes;
    [0, count, u32::from_le_bytes([a, b, c, d]), u32::from_le_bytes([e, f, g, h])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EMFILE;

    #[test]
    fn getdents_resolves_unknown_types_without_following_links_or_bypassing_search() {
        use crate::dirent::{DirEntry, DT_LNK, DT_REG, DT_UNKNOWN};
        use crate::filesystem::RemoteHandle;
        use crate::stat::{S_IFDIR, S_IFLNK, S_IFREG};

        struct Archive;
        impl ArchivePort for Archive {
            fn stat(&mut self, path: &[u8]) -> Result<Stat, u32> {
                let mut stat = Stat::default();
                (stat.st_ino, stat.st_mode) = match path {
                    b"" => (1, S_IFDIR | 0o755),
                    b"catalog" => (11, S_IFDIR | 0o744),
                    b"catalog/link" => (12, S_IFLNK | 0o777),
                    b"catalog/replaced" => (21, S_IFREG | 0o644),
                    _ => panic!("unexpected lookup: {path:?}"),
                };
                Ok(stat)
            }

            fn read_link(&mut self, _: &[u8], _: &mut [u8]) -> Result<usize, u32> {
                panic!("getdents followed a symlink")
            }

            fn open(&mut self, path: &[u8], _: Stat, directory: bool) -> Result<RemoteHandle, u32> {
                assert_eq!(path, b"catalog");
                assert!(directory);
                Ok(RemoteHandle::new(0))
            }

            fn read(&mut self, _: RemoteHandle, _: u64, _: &mut [u8]) -> Result<usize, u32> {
                unreachable!()
            }

            fn read_dir(&mut self, _: RemoteHandle, offset: u64, output: &mut [u8], _: &[&[u8]]) -> Result<(usize, u64, bool), u32> {
                assert_eq!(offset, 0);
                for (entry, (ino, kind, name)) in output.chunks_exact_mut(DIRENT_BYTES).zip([
                    (12, DT_UNKNOWN, b"link".as_slice()),
                    (13, DT_UNKNOWN, b"replaced"),
                    (14, DT_REG, b"known"),
                ]) {
                    DirEntry::encode(entry, ino, kind, name);
                }
                Ok((output.len(), 73, false))
            }

            fn directory<'a>(&mut self, _: RemoteHandle, _: &'a mut [u8; ABSOLUTE_MEMBER_MAX]) -> Result<&'a [u8], u32> {
                Ok(b"catalog")
            }

            fn close(&mut self, _: RemoteHandle) {}
        }

        const SIZE: usize = 3 * DIRENT_BYTES;
        let mut archive = Archive;
        let mut scratch = [0; SIZE];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_archive(&mut archive).with_buffer_copy(|_, _| Ok(()));
        let call = |server: &mut Server<'_, NoDisk>, request| {
            server.dispatch(1, request, |_| unreachable!(), |_| unreachable!())
        };
        assert_eq!(call(&mut server, [OPEN_BEGIN | 8 << 16, O_RDONLY | crate::O_DIRECTORY, 0, 0]), [0; 4]);
        let [0, fd, 0, 0] = call(&mut server, [
            OPEN_CHUNK | 8 << 16, 0, u32::from_le_bytes(*b"/cat"), u32::from_le_bytes(*b"alog"),
        ]) else { panic!("unable to open /catalog") };
        let read = |server: &mut Server<'_, NoDisk>, flags| {
            assert_eq!(call(server, [GETDENTS_WIDE | (flags << 16), fd, 0, SIZE as u32]), [0, SIZE as u32, 0, 0]);
            assert_eq!(call(server, [LSEEK | (SEEK_CUR << 16), fd, 0, 0]), [0, 73, 0, 0]);
            assert_eq!(call(server, [LSEEK, fd, 0, 0]), [0; 4]);
            core::array::from_fn::<_, 3, _>(|index| server.scratch[index * DIRENT_BYTES + 10])
        };
        assert_eq!(read(&mut server, 0), [DT_UNKNOWN, DT_UNKNOWN, DT_REG]);
        assert_eq!(read(&mut server, DT_FORCE_TYPE), [DT_LNK, DT_UNKNOWN, DT_REG]);
        server.processes[0].credentials.set_user(1000, false, true).unwrap();
        assert_eq!(read(&mut server, DT_FORCE_TYPE), [DT_UNKNOWN, DT_UNKNOWN, DT_REG]);
    }

    #[test]
    fn private_file_mapping_keeps_its_open_file_after_descriptor_replacement() {
        use dcpu32_os_abi::vm::{PreparedMapping, PAGE_SIZE, PROT_READ, START};

        let mut ram = [0; 2 * crate::tmpfs::FILE_BYTES];
        let mut scratch = [0; 16];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_tmpfs(&mut ram)
            .with_vector_offset(|_, _| Ok(0))
            .with_buffer_copy(|_, bytes| {
                assert_eq!(bytes, b"A");
                Ok(())
            })
            .with_input_copy(|_, bytes| {
                bytes.copy_from_slice(&PreparedMapping {
                    address: START, length: PAGE_SIZE, protection: PROT_READ,
                    copied: 1, destination: 0, offset: 0,
                }.to_bytes());
                Ok(())
            })
            .with_mapping_publish(|_, _, lease| {
                assert_eq!(lease, 1);
                Ok(START)
            });
        let call = |server: &mut Server<'_, NoDisk>, request| {
            server.dispatch(1, request, |_| unreachable!(), |_| unreachable!())
        };
        let open = |server: &mut Server<'_, NoDisk>, name, data: u8| {
            assert_eq!(call(server, [OPEN_BEGIN | 6 << 16, O_CREAT | O_RDWR, 0o600, 0]), [0; 4]);
            let path = u32::from_le_bytes([b'/', name, 0, 0]);
            let [status, fd, ..] = call(server, [OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"), path]);
            assert_eq!(status, 0);
            assert_eq!(call(server, [WRITE | 1 << 16, fd, u32::from(data), 0]), [0, 1, 0, 0]);
            fd
        };
        let original = open(&mut server, b'a', b'A');
        let original_pin = server.files.tmp_pins().ordinary_files();
        assert_ne!(original_pin, 0);
        let replacement = open(&mut server, b'b', b'B');

        let [status, key, low, high] = call(&mut server, [IO_PIN, original, IO_PIN_FOR_MAPPING, 0]);
        assert_eq!([status, low, high], [0, 1, 0]);
        assert_eq!(call(&mut server, [DUP2, replacement, original, 0]), [0, original, 0, 0]);
        assert_eq!(call(&mut server, [IO_PIN_READ, key, 0, 1]), [0, 1, 0, 0]);
        assert_eq!(call(&mut server, [PUBLISH_PINNED_FILE_MAPPING, key, 0, PreparedMapping::BYTES as u32]),
                   [0, START, 0, 0]);
        assert_eq!(call(&mut server, [IO_UNPIN, key, 0, 0]), [0; 4]);
        assert_eq!(server.files.tmp_pins().ordinary_files() & original_pin, original_pin);
        server.release_file_mappings(1);
        assert_eq!(server.files.tmp_pins().ordinary_files() & original_pin, 0);
    }

    #[test]
    fn bind_aliases_and_old_root_resolve_in_the_selected_namespace() {
        let mut ram = [0; 64 * 1024];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut []).with_tmpfs(&mut ram);
        let fs = &mut server.fs;
        let credentials = Credentials::BOOT;
        let root = WorkingDirectory::ROOT.relative();
        for path in [b"/tmp/jail".as_slice(), b"/tmp/jail/old", b"/tmp/alias"] {
            pathname::with_entry(fs, &root, credentials.effective(), path, FinalLink::Entry, |fs, entry| {
                fs.mkdir(entry, &credentials, 0o755, || TmpPins::EMPTY).map(|_| ())
            }).unwrap();
        }
        let lookup = |fs: &mut FileSystem<'_, NoDisk>, path: &[u8]| {
            pathname::lookup(fs, &root, credentials.effective(), path, FinalLink::Follow)
        };
        let dir = |fs: &mut FileSystem<'_, NoDisk>, path: &[u8]| {
            let result = lookup(fs, path).unwrap();
            fs.working_directory(pathname::ResolvedEntry::Path(result), &credentials).unwrap()
        };
        let jail = dir(fs, b"/tmp/jail");
        let alias = dir(fs, b"/tmp/alias");
        fs.mounts.attach(true, &[jail, alias]).unwrap();
        let private = fs.mounts.copy_group(1, &server.files).unwrap();
        fs.mounts.assign(1, 1, private);
        fs.mounts.current = private;
        let new = dir(fs, b"/tmp/alias");
        let old = dir(fs, b"/tmp/alias/old");
        fs.mounts.attach(false, &[new, old]).unwrap();
        for (path, expected) in [(b"/../..".as_slice(), b"".as_slice()), (b"/old/tmp/jail", b"old/tmp/jail"), (b"/old/..", b"")] {
            let found = lookup(fs, path).unwrap();
            found.existing().unwrap();
            assert_eq!(found.path.visible(fs, found.mount).unwrap().member(), expected);
        }
        fs.mounts.current = 0;
        assert!(lookup(fs, b"/tmp/alias/old").unwrap().existing().is_ok());
    }

    #[test]
    fn capped_buffer_write_accepts_a_short_write_to_a_file() {
        const SIZE: usize = dcpu32_os_abi::IO_BUFFER_MAX;
        let mut ram = [0; 64 * 1024];
        let mut scratch = [0; SIZE];
        let mut server = Server::with_process_ops(NoDisk, |_, _| unreachable!(), |_, _, _| unreachable!(), &mut scratch)
            .with_tmpfs(&mut ram)
            .with_input_copy(|_, input| {
                assert_eq!(input.len(), SIZE);
                input.fill(0xa7);
                Ok(())
            })
            .with_buffer_copy(|_, output| {
                assert_eq!(output, &[0xa7; SIZE]);
                Ok(())
            });
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
        assert_eq!(call([OPEN_BEGIN | 8 << 16, O_CREAT | O_RDWR, 0o600, 0]), [0; 4]);
        let path = [u32::from_le_bytes(*b"/tmp"), u32::from_le_bytes(*b"/buf")];
        let [0, fd, 0, 0] = call([OPEN_CHUNK | 8 << 16, 0, path[0], path[1]]) else {
            panic!("unable to open /tmp/buf")
        };
        let header = WRITE_FILE_BUFFER | ((SOCKET_SEND_CAPPED as u32) << 16);
        assert_eq!(call([header, fd, 0, SIZE as u32]), [0, SIZE as u32, 0, 0]);
        assert_eq!(call([LSEEK, fd, 0, 0]), [0; 4]);
        assert_eq!(call([READ_BUFFER, fd, 0, SIZE as u32]), [0, SIZE as u32, 0, 0]);
    }

    #[test]
    fn worker_reads_its_process_ids_and_group_list() {
        let mut server = Server::new();
        server.copy_caller = |endpoint, bytes| {
            assert_eq!(endpoint, 3);
            assert_eq!(bytes, &42u32.to_le_bytes());
            Ok(())
        };
        server.copy_input = |endpoint, bytes| {
            assert_eq!(endpoint, 1);
            bytes.copy_from_slice(&42u32.to_le_bytes());
            Ok(())
        };
        let mut call = |task, process, request| {
            server.request_for_process(task, process, request, |_| panic!(), |_| panic!()).unwrap()
        };
        assert_eq!(call(1, 1, [SETGROUPS, 0, 0, 4]), [0; 4]);
        assert_eq!(call(1, 1, [SETRESGID, 10, 20, 30]), [0; 4]);
        assert_eq!(call(1, 1, [SETRESUID, 11, 21, 31]), [0; 4]);
        for (op, value) in [(GETUID, 11), (GETEUID, 21), (GETGID, 10), (GETEGID, 20)] {
            assert_eq!(call(3, 1, [op, 0, 0, 0]), [0, value, 0, 0]);
            assert_eq!(call(4, 4, [op, 0, 0, 0]), [0; 4]);
        }
        assert_eq!(call(3, 1, [GETRESUID, 0, 0, 0]), [0, 11, 21, 31]);
        assert_eq!(call(3, 1, [GETRESGID, 0, 0, 0]), [0, 10, 20, 30]);
        assert_eq!(call(3, 1, [GETGROUPS, 0, 0, 0]), [0, 1, 0, 0]);
        assert_eq!(call(3, 1, [GETGROUPS, 0, 0, 4]), [0, 1, 0, 0]);
        assert_eq!(call(3, 1, [STARTUP_IDS_MATCH, 0, 0, 0]), [0, 1, 0, 0]);
    }

    #[test]
    fn worker_reads_uid_and_gid_in_its_own_namespace() {
        let mut server = Server::new().with_translate_ids(|tid, groups, ids| {
            assert_eq!(tid, 3);
            Ok(ids.map(|value| value + if groups == 7 { 100 } else { 200 }))
        });
        server.processes[0].credentials.private_user_namespace = true;
        let mut call = |op| server.request_for_process(3, 1, [op, 0, 0, 0],
            |_| unreachable!(), |_| unreachable!()).unwrap();
        assert_eq!(call(GETUID), [0, 200, 0, 0]);
        assert_eq!(call(GETEGID), [0, 100, 0, 0]);
        assert_eq!(call(GETRESUID), [0, 200, 200, 200]);
        assert_eq!(call(GETRESGID), [0, 100, 100, 100]);
    }

    #[test]
    fn querying_umask_leaves_the_process_mask_in_place() {
        let mut server = Server::new();
        let mut call = |task, process, request| {
            server.request_for_process(task, process, request, |_| panic!(), |_| panic!()).unwrap()
        };
        assert_eq!(call(1, 1, [UMASK, 0o027, 0, 0]), [0; 4]);
        assert_eq!(call(3, 1, [UMASK_QUERY, 0, 0, 0]), [0, 0o027, 0, 0]);
        assert_eq!(call(4, 4, [UMASK_QUERY, 0, 0, 0]), [0; 4]);
        assert_eq!(call(3, 1, [UMASK_QUERY, 0o777, 0, 0]), [EINVAL, 0, 0, 0]);
        assert_eq!(call(3, 1, [UMASK, 0o077, 0, 0]), [0, 0o027, 0, 0]);
        assert_eq!(call(1, 1, [UMASK_QUERY, 0, 0, 0]), [0, 0o077, 0, 0]);
    }

    #[test]
    fn directory_position_ipc_preserves_all_cookie_bits() {
        let mut server = Server::new();
        let mut call = |request| server.dispatch(1, request, |_| unreachable!(), |_| unreachable!());
        assert_eq!(call([OPEN_BEGIN | 1 << 16, O_RDONLY | crate::O_DIRECTORY, 0, 0]), [0; 4]);
        let [0, fd, 0, 0] = call([OPEN_CHUNK | 1 << 16, 0, u32::from(b'/'), 0]) else {
            panic!("unable to open /")
        };
        let [0, alias, 0, 0] = call([DUP, fd, 0, 0]) else {
            panic!("unable to duplicate directory descriptor")
        };
        let get = LSEEK | DIR_POSITION_GET << 16;
        let set = LSEEK | DIR_POSITION_SET << 16;
        assert_eq!(call([set, fd, u32::MAX, u32::MAX]), [0, u32::MAX, u32::MAX, 0]);
        assert_eq!(call([get, alias, 0, 0]), [0, u32::MAX, u32::MAX, 0]);
        assert_eq!(call([LSEEK | SEEK_CUR << 16, alias, 0, 0]), [EOVERFLOW, 0, 0, 0]);
        assert_eq!(call([set, alias, 0, 0]), [0; 4]);
        assert_eq!(call([get, fd, 0, 0]), [0; 4]);
        assert_eq!(call([get, fd, 1, 0]), [EINVAL, 0, 0, 0]);
        assert_eq!(call([get, 0, 0, 0]), [ENOTDIR, 0, 0, 0]);
    }

    #[test]
    fn deferred_datagram_survives_a_rejected_budget_binding() {
        use crate::socket::{AF_UNIX, SOCK_DGRAM};
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static SELECTED: AtomicU32 = AtomicU32::new(0);
        let mut server = Server::with_disk(NoDisk, |_, _| Ok(3)).with_deferred_cpu_client(|pid| {
            SELECTED.store(pid, Relaxed);
            false
        });
        let request = |server: &mut Server<'_, NoDisk>, pid, words| {
            server.request(pid, words, |_| unreachable!(), |_| unreachable!())
        };
        let [_, reader, writer, _] = request(&mut server, 1, [SOCKETPAIR, AF_UNIX as u32, SOCK_DGRAM as u32, 0]).unwrap();
        assert_eq!(request(&mut server, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        let read = [READ | 1 << 16, reader, 0, 0];
        assert_eq!(request(&mut server, 1, read), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTED.load(Relaxed), 0);
        assert_eq!(request(&mut server, 3, [WRITE | 1 << 16, writer, u32::from(b'x'), 0]), Some([0, 1, 0, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTED.load(Relaxed), 1);
        assert!(server.cancel_io(1));
        assert_eq!(request(&mut server, 1, read), Some(read_reply(1, *b"x\0\0\0\0\0\0\0")));
    }

    #[test]
    fn deferred_unix_connect_waits_for_budget_admission() {
        use crate::socket::{AF_UNIX, SOCK_NONBLOCK, SOCK_STREAM, SO_SNDTIMEO};
        use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
        static ADMITTED: AtomicBool = AtomicBool::new(false);
        static CHECKS: AtomicU32 = AtomicU32::new(0);
        static NOW: AtomicU32 = AtomicU32::new(0);
        let mut server = Server::with_disk(NoDisk, |_, _| Ok(3))
            .with_poll_clock(|| Ok(u64::from(NOW.load(Relaxed))))
            .with_input_copy(|_, bytes| {
                bytes.copy_from_slice(&[AF_UNIX as u8, 0, 0, b'x']);
                Ok(())
            })
            .with_deferred_cpu_client(|pid| {
                assert_eq!(pid, 3);
                CHECKS.fetch_add(1, Relaxed);
                ADMITTED.load(Relaxed)
            });
        let request = |server: &mut Server<'_, NoDisk>, pid, words| {
            server.request(pid, words, |_| unreachable!(), |_| unreachable!())
        };
        let open = |server: &mut Server<'_, NoDisk>, pid, flags| {
            let [0, fd, 0, 0] = request(server, pid, [SOCKET, AF_UNIX as u32, (SOCK_STREAM | flags) as u32, 0]).unwrap()
            else { panic!("socket creation failed") };
            fd
        };
        let listener = open(&mut server, 1, SOCK_NONBLOCK);
        assert_eq!(request(&mut server, 1, [SOCKET_BIND, listener, 0, 4]), Some([0; 4]));
        assert_eq!(request(&mut server, 1, [SOCKET_LISTEN, listener, 1, 0]), Some([0; 4]));
        let first = open(&mut server, 1, 0);
        assert_eq!(request(&mut server, 1, [SOCKET_CONNECT, first, 0, 4]), Some([0; 4]));
        assert_eq!(request(&mut server, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        let waiting = open(&mut server, 3, 0);
        assert_eq!(request(&mut server, 3, [SOCKET_CONNECT, waiting, 0, 4]), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(CHECKS.load(Relaxed), 0);
        let accept = [SOCKET_ACCEPT, listener, 0, 0];
        assert_eq!(request(&mut server, 1, accept).unwrap()[0], 0);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(request(&mut server, 1, accept), Some([crate::EAGAIN, 0, 0, 0]));
        assert_eq!(CHECKS.load(Relaxed), 1);
        ADMITTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [0; 4])));
        assert_eq!(request(&mut server, 1, accept).unwrap()[0], 0);
        assert_eq!(request(&mut server, 1, accept), Some([crate::EAGAIN, 0, 0, 0]));

        // Retracting the IPC leaves the connection attempt on its socket.
        let queued = open(&mut server, 1, 0);
        assert_eq!(request(&mut server, 1, [SOCKET_CONNECT, queued, 0, 4]), Some([0; 4]));
        let interrupted = open(&mut server, 3, 0);
        assert_eq!(request(&mut server, 3, [SOCKET_CONNECT, interrupted, 0, 4]), None);
        assert!(server.cancel_io(3));
        assert_eq!(request(&mut server, 1, accept).unwrap()[0], 0);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(CHECKS.load(Relaxed), 2);
        assert_eq!(request(&mut server, 1, accept).unwrap()[0], 0);
        assert_eq!(request(&mut server, 1, accept), Some([crate::EAGAIN, 0, 0, 0]));

        // A stopped or interrupted reply waiter cannot defer the socket deadline.
        ADMITTED.store(false, Relaxed);
        let queued = open(&mut server, 1, 0);
        assert_eq!(request(&mut server, 1, [SOCKET_CONNECT, queued, 0, 4]), Some([0; 4]));
        let timed = open(&mut server, 3, 0);
        let timeout = SOCKET_SET_TIMEOUT | (SO_SNDTIMEO as u32) << 16;
        assert_eq!(request(&mut server, 3, [timeout, timed, 50, 0]), Some([0; 4]));
        assert_eq!(request(&mut server, 3, [SOCKET_CONNECT, timed, 0, 4]), None);
        assert_eq!(server.io_deadline(), Some(50));
        NOW.store(50, Relaxed);
        assert_eq!(server.next_pipe_deadline_reply(), None);
        assert_eq!(server.io_deadline(), None);
        assert_eq!(request(&mut server, 1, accept).unwrap()[0], 0);
        ADMITTED.store(true, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((3, [crate::EAGAIN, 0, 0, 0])));
        assert_eq!(request(&mut server, 1, accept), Some([crate::EAGAIN, 0, 0, 0]));
    }

    #[test]
    fn socket_deadline_respects_ready_io_and_does_not_replace_a_pending_interrupt() {
        use crate::{socket::{AF_UNIX, SOCK_STREAM, SO_RCVTIMEO}, EAGAIN};
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static NOW: AtomicU32 = AtomicU32::new(100);
        let mut scratch = [0; 32];
        let mut server = Server::with_process_ops(NoDisk, |_, _| Ok(3), |_, _, _| unreachable!(), &mut scratch)
            .with_poll_clock(|| Ok(u64::from(NOW.load(Relaxed))))
            .with_buffer_copy(|_, _| Err(EAGAIN));
        let request = |server: &mut Server<'_, NoDisk>, pid, words| {
            server.request(pid, words, |_| unreachable!(), |_| unreachable!())
        };
        let [_, reader, writer, _] = request(&mut server, 1, [SOCKETPAIR, AF_UNIX as u32, SOCK_STREAM as u32, 0]).unwrap();
        let set = [SOCKET_SET_TIMEOUT | (SO_RCVTIMEO as u32) << 16, reader, 50, 0];
        assert_eq!(request(&mut server, 1, set), Some([0; 4]));
        assert_eq!(request(&mut server, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        assert_eq!(request(&mut server, 1, [READ_BUFFER, reader, 0, 10]), None);
        assert_eq!(server.io_deadline(), Some(150));
        assert!(server.has_interruptible_wait(1));
        NOW.store(150, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(server.next_pipe_deadline_reply(), Some((1, [EAGAIN, 0, 0, 0])));
        assert_eq!(server.io_deadline(), None);

        assert_eq!(request(&mut server, 1, [READ_BUFFER, reader, 0, 10]), None);
        assert_eq!(request(&mut server, 3, [WRITE | 1 << 16, writer, u32::from(b'x'), 0]), Some([0, 1, 0, 0]));
        NOW.store(200, Relaxed);
        assert_eq!(server.next_pipe_deadline_reply(), None);
        assert!(server.cancel_io(1));
        assert_eq!(server.io_deadline(), None);
        let read = [READ | 1 << 16, reader, 0, 0];
        assert_eq!(request(&mut server, 1, read), Some(read_reply(READ_PIPE | 1, *b"x\0\0\0\0\0\0\0")));
    }

    #[test]
    fn realpath_checks_exchange_lengths_and_rejects_nul_in_the_request() {
        let mut server = Server::new()
            .with_input_copy(|_, input| {
                match input.len() {
                    1 => input.copy_from_slice(b"/"),
                    2 => input.copy_from_slice(b"/\0"),
                    _ => panic!("unexpected request length"),
                }
                Ok(())
            })
            .with_buffer_copy(|_, output| {
                assert_eq!(output, b"/\0");
                Ok(())
            });
        let mut request = |length, capacity| {
            server.dispatch(1, [REALPATH, length, 0, capacity], |_| panic!(), |_| panic!())
        };
        assert_eq!(request(0, 2), [ENOENT, 0, 0, 0]);
        assert_eq!(request(2, 1), [EINVAL, 0, 0, 0]);
        assert_eq!(request(PATH_MAX as u32, PATH_MAX as u32), [ENAMETOOLONG, 0, 0, 0]);
        assert_eq!(request(2, 2), [EINVAL, 0, 0, 0]);
        assert_eq!(request(1, 1), [ERANGE, 0, 0, 0]);
        assert_eq!(request(1, 2), [0, 2, 0, 0]);
    }

    #[test]
    fn nonblocking_terminal_preserves_an_incomplete_canonical_line() {
        use crate::{EAGAIN, F_GETFL, F_SETFL, O_NONBLOCK};
        let mut server = Server::new();
        assert_eq!(
            server.dispatch(1, [FCNTL, 0, F_SETFL, O_NONBLOCK], |_| {}, |_| panic!()),
            [0; 4],
        );
        assert_eq!(
            server.dispatch(3, [FCNTL, 0, F_GETFL, 0], |_| {}, |_| panic!()),
            [0; 4],
        );
        let read = [READ | 8 << 16, 0, 0, 0];
        let mut first = Some(b'a');
        let partial = server.dispatch(1, read, |_| {}, |wait| {
            assert!(!wait);
            Ok(first.take())
        });
        assert_eq!(partial, [EAGAIN, 0, 0, 0]);
        let complete = server.dispatch(1, read, |_| {}, |wait| {
            assert!(!wait);
            Ok(Some(b'\n'))
        });
        assert_eq!(complete, read_reply(2, *b"a\n\0\0\0\0\0\0"));
    }

    #[test]
    fn terminal_access_precedes_flush_and_skips_a_stopped_reader() {
        let mut server = Server::new().with_terminal_access(
            |_, signal| if signal == SIGTTOU { Err(RESTART_DEFERRED) } else { Ok(()) },
            |waiters| (waiters & (1 << 2), 0),
        );
        let read = [READ | 2 << 16, 0, 0, 0];
        assert_eq!(server.request(1, read, |_| panic!(), |_| Ok(None)), None);
        assert_eq!(server.request(3, read, |_| panic!(), |_| Ok(None)), None);
        let mut input = b"x\n".iter().copied();
        server.poll_terminal(|| Ok(input.next())).unwrap();

        let (flags, chars) = Termios::INITIAL.encode();
        let flush = [TCSETATTR | TCSAFLUSH << 16, 0, flags, chars];
        assert_eq!(
            server.dispatch(1, flush, |_| panic!(), |_| panic!()),
            [RESTART_DEFERRED, 0, 0, 0],
        );
        assert_eq!(
            server.next_terminal_reply(|_| {}, || panic!()),
            Some((3, read_reply(2, *b"x\n\0\0\0\0\0\0"))),
        );
        assert_eq!(server.next_terminal_reply(|_| panic!(), || panic!()), None);
        assert!(server.waits_for_terminal());
    }

    #[test]
    fn a_pending_terminal_read_can_resume_after_a_mode_change_without_input() {
        let mut server = Server::new();
        let mut pending = Some(b'x');
        assert_eq!(server.request(1, [READ | 2 << 16, 0, 0, 0], |_| {}, |_| Ok(pending.take())), None);
        assert!(server.waits_for_terminal());
        let mut attrs = Termios::INITIAL;
        attrs.c_lflag = 0;
        let (flags, chars) = attrs.encode();
        let change = [TCSETATTR | TCSANOW << 16, 0, flags, chars];
        assert_eq!(server.dispatch(3, change, |_| panic!(), |_| panic!()), [0; 4]);
        assert_eq!(
            server.next_terminal_reply(|_| panic!(), || Ok(None)),
            Some((1, read_reply(1, *b"x\0\0\0\0\0\0\0"))),
        );
        assert!(!server.waits_for_terminal());
    }

    #[test]
    fn pipe_reads_and_writes_defer_until_progress_or_last_endpoint_close() {
        use core::sync::atomic::{AtomicU32, Ordering::Relaxed};
        static SELECTED: AtomicU32 = AtomicU32::new(0);
        static REVOKED: AtomicU32 = AtomicU32::new(0);
        let mut server = Server::with_disk(NoDisk, |_, _| Ok(3))
            .with_deferred_cpu_client(|caller| {
                SELECTED.store(caller, Relaxed);
                caller == 0 || caller != REVOKED.load(Relaxed)
            });
        let request = |server: &mut Server<'_, NoDisk>, pid, words| {
            server.request(pid, words, |_| panic!(), |_| panic!())
        };
        assert_eq!(request(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        assert_eq!(request(&mut server, 1, [FORK, 0, 0, 0]), Some([0, 3, 0, 0]));
        let read = [READ | 8 << 16, 3, 0, 0];
        let write = [WRITE | 8 << 16, 4, 42, 0];
        assert_eq!(request(&mut server, 1, [CLOSE, 4, 0, 0]), Some([0; 4]));
        assert_eq!(request(&mut server, 3, [CLOSE, 3, 0, 0]), Some([0; 4]));
        assert_eq!(request(&mut server, 1, read), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTED.swap(0, Relaxed), 0);
        assert_eq!(request(&mut server, 3, write), Some([0, 8, 0, 0]));
        REVOKED.store(1, Relaxed);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTED.swap(0, Relaxed), 1);
        REVOKED.store(0, Relaxed);
        assert_eq!(server.next_pipe_reply(), Some((1, [0, READ_PIPE | 8, 42, 0])));
        assert_eq!(SELECTED.swap(0, Relaxed), 1);

        assert_eq!(request(&mut server, 1, read), None);
        assert!(!server.cancel_io(1 + MAX_TASKS as u32));
        assert!(server.cancel_io(1));
        assert!(!server.cancel_io(1));
        assert_eq!(request(&mut server, 3, write), Some([0, 8, 0, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(request(&mut server, 1, read), Some([0, READ_PIPE | 8, 42, 0]));

        for _ in 0..512 {
            assert_eq!(request(&mut server, 3, write), Some([0, 8, 0, 0]));
        }
        assert_eq!(request(&mut server, 3, write), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(SELECTED.swap(0, Relaxed), 0);
        assert_eq!(request(&mut server, 1, read), Some([0, READ_PIPE | 8, 42, 0]));
        assert_eq!(server.next_pipe_reply(), Some((3, [0, 8, 0, 0])));
        assert_eq!(SELECTED.swap(0, Relaxed), 3);
        assert_eq!(request(&mut server, 3, write), None);
        assert!(server.cancel_io(3));
        assert_eq!(request(&mut server, 1, read), Some([0, READ_PIPE | 8, 42, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(request(&mut server, 3, write), Some([0, 8, 0, 0]));
        assert_eq!(request(&mut server, 3, write), None);
        server.process_exited(1);
        assert_eq!(server.next_pipe_reply(), Some((3, [crate::EPIPE, 0, 0, 0])));
    }

    #[test]
    fn pipe_requires_two_free_descriptors_without_consuming_the_last_one() {
        let mut server = Server::new();
        let mut call = |words| server.dispatch(1, words, |_| panic!(), |_| panic!());
        for fd in 3..31 {
            assert_eq!(call([DUP, 2, 0, 0]), [0, fd, 0, 0]);
        }
        assert_eq!(call([PIPE, 0, 0, 0]), [EMFILE, 0, 0, 0]);
        assert_eq!(call([DUP, 2, 0, 0]), [0, 31, 0, 0]);
    }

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
    fn pathname_chunks_cannot_be_reused_as_a_different_operation() {
        let mut server = Server::new();
        let mut call = |message| server.dispatch(1, message, |_| panic!(), |_| panic!());
        let root = u32::from(b'/');
        assert_eq!(call([OPEN_BEGIN | 1 << 16, 0, 0, 0]), [0; 4]);
        assert_eq!(call([CHDIR_PATH | 1 << 16, 0, root, 0])[0], EINVAL);
        assert_eq!(call([OPEN_CHUNK | 1 << 16, 0, root, 0])[0], EINVAL);
        assert_eq!(call([CHDIR_BEGIN | 1 << 16, 0, 0, 0]), [0; 4]);
        assert_eq!(call([CHDIR_PATH | 1 << 16, 0, root, 0]), [0; 4]);
    }

    #[test]
    fn unlinked_executable_remains_pinned_until_the_process_exits() {
        use crate::stat::{S_ISGID, S_ISUID};
        use crate::ENOSPC;
        let mut ram = [0; 64 * 1024];
        let mut scratch = [0; 16];
        let mut server = Server::with_process_ops(NoDisk, |_, _| panic!(), |caller, elf, args| {
            assert_eq!(caller, 3);
            assert_eq!(elf, b"old");
            assert_eq!(args, &[0; 4]);
            Ok(())
        }, &mut scratch).with_tmpfs(&mut ram);
        let mut call = |pid, message| server.dispatch(pid, message, |_| panic!(), |_| panic!());
        let path = |op, suffix| [op | 8 << 16, 0, u32::from_le_bytes(*b"/tmp"), suffix];
        let old = u32::from_le_bytes(*b"/old");
        let new = u32::from_le_bytes(*b"/new");
        let open = [OPEN_BEGIN | 8 << 16, O_CREAT | crate::O_WRONLY, 0o700, 0];
        assert_eq!(call(1, open), [0; 4]);
        assert_eq!(call(1, path(OPEN_CHUNK, old)), [0, 3, 0, 0]);
        assert_eq!(call(1, [WRITE | 3 << 16, 3, u32::from_le_bytes(*b"old\0"), 0]), [0, 3, 0, 0]);
        assert_eq!(call(1, [FCHMOD, 3, S_ISUID | S_ISGID | 0o755, 0]), [0; 4]);

        assert_eq!(call(3, [SETUID, 123, 0, 0]), [0; 4]);
        assert_eq!(call(3, [EXEC_BEGIN | 8 << 16, 4, 0, 0]), [0; 4]);
        assert_eq!(call(3, path(EXEC_PATH, old)), [0; 4]);
        assert_eq!(call(1, [FCHMOD, 3, 0o755, 0]), [0; 4]);
        assert_eq!(call(1, [CLOSE, 3, 0, 0]), [0; 4]);
        assert_eq!(call(1, [UNLINK_BEGIN | 8 << 16, 0, 0, 0]), [0; 4]);
        assert_eq!(call(1, path(UNLINK_PATH, old)), [0; 4]);
        assert_eq!(call(1, open), [0; 4]);
        assert_eq!(call(1, path(OPEN_CHUNK, new))[0], ENOSPC);
        assert_eq!(call(3, [EXEC_ARGS | 4 << 16, 0, 0, 0]), [0; 4]);
        assert_eq!(call(3, [GETEUID, 0, 0, 0]), [0, 123, 0, 0]);
        assert_eq!(call(1, open), [0; 4]);
        assert_eq!(call(1, path(OPEN_CHUNK, new))[0], ENOSPC);
        server.process_exited(3);
        assert_eq!(server.dispatch(1,open,|_|panic!(),|_|panic!()),[0;4]);
        assert_eq!(server.dispatch(1,path(OPEN_CHUNK,new),|_|panic!(),|_|panic!()),[0,3,0,0]);
    }

    #[test]
    fn remote_exec_holds_the_selected_file_until_commit_or_error() {
        use core::cell::Cell;

        struct Archive<'a> {
            entry: &'a Cell<usize>,
            opened: &'a Cell<Option<usize>>,
        }

        impl ArchivePort for Archive<'_> {
            fn stat(&mut self, path: &[u8]) -> Result<Stat, u32> {
                assert_eq!(path, b"exec");
                let mut stat = Stat::default();
                stat.st_ino = self.entry.get() as u64 + 1;
                stat.st_size = 3;
                stat.st_mode = crate::stat::S_IFREG | 0o111;
                Ok(stat)
            }

            fn read_link(&mut self, _: &[u8], _: &mut [u8]) -> Result<usize, u32> { unreachable!() }

            fn open(&mut self, path: &[u8], stat: Stat, directory: bool) -> Result<RemoteHandle, u32> {
                assert_eq!(stat, self.stat(path)?);
                assert!(!directory);
                assert_eq!(self.opened.replace(Some(self.entry.get())), None);
                Ok(RemoteHandle::new(0))
            }

            fn read(&mut self, handle: RemoteHandle, offset: u64, output: &mut [u8]) -> Result<usize, u32> {
                assert_eq!((handle.index(), offset), (0, 0));
                output.copy_from_slice([b"old", b"new"][self.opened.get().unwrap()]);
                Ok(output.len())
            }

            fn read_dir(&mut self, _: RemoteHandle, _: u64, _: &mut [u8], _: &[&[u8]]) -> Result<(usize, u64, bool), u32> {
                unreachable!()
            }

            fn directory<'a>(&mut self, _: RemoteHandle, _: &'a mut [u8; ABSOLUTE_MEMBER_MAX]) -> Result<&'a [u8], u32> {
                unreachable!()
            }

            fn close(&mut self, handle: RemoteHandle) {
                assert_eq!(handle.index(), 0);
                assert!(self.opened.take().is_some());
            }
        }

        let entry = Cell::new(0);
        let opened = Cell::new(None);
        let mut archive = Archive { entry: &entry, opened: &opened };
        let mut scratch = [0; 16];
        let mut server = Server::with_process_ops(NoDisk, |_, _| panic!(), |_, elf, _| {
            assert_eq!(elf, b"old");
            Ok(())
        }, &mut scratch).with_archive(&mut archive);
        let mut call = |message| server.dispatch(1, message, |_| panic!(), |_| panic!());
        let begin = [EXEC_BEGIN | 5 << 16, 4, 0, 0];
        let path = [EXEC_PATH | 5 << 16, 0, u32::from_le_bytes(*b"/exe"), u32::from(b'c')];
        assert_eq!(call(begin), [0; 4]);
        assert_eq!(call(path), [0; 4]);
        assert_eq!(opened.get(), Some(0));
        assert_eq!(call([EXEC_ARGS | 4 << 16, 1, 0, 0])[0], EINVAL);
        assert_eq!(opened.get(), None);

        assert_eq!(call(begin), [0; 4]);
        assert_eq!(call(path), [0; 4]);
        entry.set(1);
        assert_eq!(call([EXEC_ARGS | 4 << 16, 0, 0, 0]), [0; 4]);
        assert_eq!(opened.get(), None);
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
        let mut expected = Termios::INITIAL;
        expected.c_iflag = 0;
        expected.c_lflag = 0;
        expected.c_cc[crate::termios::VINTR] = 0;
        let (flags, _) = expected.encode();
        assert_eq!(
            server.dispatch(1, [TCGETATTR, 2, 0, 0], |_| panic!(), |_| panic!()),
            [0, flags, chars, READ_CONTROLS_PRESENT | 1]
        );
        let reply = server.dispatch(1, [READ | 1 << 16, 0, 0, 0], |_| panic!(), |block| {
            assert!(!block);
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
    fn authenticated_tasks_share_only_their_own_process_descriptors() {
        let mut server = Server::new();
        let mut call = |endpoint, process, request| {
            server.request_for_process(endpoint, process, request, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(3, 1, [GETPID, 99, 0, 0]), Some([0, 1, 0, 0]));
        assert_eq!(call(3, 1, [DUP, 2, 0, 0]), Some([0, 3, 0, 0]));
        assert_eq!(call(4, 4, [CLOSE, 3, 0, 0]), Some([EBADF, 0, 0, 0]));
        assert_eq!(call(1, 1, [CLOSE, 3, 0, 0]), Some([0; 4]));
        assert_eq!(call(3, 1, [CLOSE, 3, 0, 0]), Some([EBADF, 0, 0, 0]));
        assert_eq!(call(3, 1, [DUP, 2, 0, 0]), Some([0, 3, 0, 0]));
    }

    #[test]
    fn sibling_path_transfers_are_independent_and_share_the_working_directory() {
        let mut ram = [0; 64 * 1024];
        let mut scratch = [];
        let mut server = Server::with_process_ops(NoDisk, |_, _| panic!(), |_, _, _| panic!(), &mut scratch)
            .with_tmpfs(&mut ram).with_buffer_copy(|endpoint, bytes| {
                let mode_offset = core::mem::offset_of!(Stat, st_mode);
                let mode = u32::from_ne_bytes(bytes[mode_offset..mode_offset + 4].try_into().unwrap());
                assert_eq!(mode & crate::stat::S_IFMT, match endpoint {
                    1 => crate::stat::S_IFDIR,
                    3 => crate::stat::S_IFREG,
                    _ => panic!("unexpected reply endpoint {endpoint}"),
                });
                Ok(())
            });
        let mut call = |endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!())
        };
        let tmp = u32::from_le_bytes(*b"/tmp");
        let file = u32::from_le_bytes(*b"file");
        assert_eq!(call(1, [OPEN_BEGIN | 9 << 16, O_CREAT | crate::O_WRONLY, 0o600, 0]), Some([0; 4]));
        assert_eq!(call(1, [OPEN_CHUNK | 8 << 16, 0, tmp, u32::from_le_bytes(*b"/fil")]), Some([0; 4]));
        assert_eq!(call(1, [OPEN_CHUNK | 1 << 16, 8, u32::from(b'e'), 0]), Some([0, 3, 0, 0]));
        assert_eq!(call(3, [CHDIR_BEGIN | 4 << 16, 0, 0, 0]), Some([0; 4]));
        assert_eq!(call(3, [CHDIR_PATH | 4 << 16, 0, tmp, 0]), Some([0; 4]));

        assert_eq!(call(1, [STAT_BEGIN | 1 << 16, 0, 0, 0]), Some([0; 4]));
        assert_eq!(call(3, [STAT_BEGIN | 4 << 16, 0, 0, 0]), Some([0; 4]));
        assert_eq!(call(1, [STAT_PATH | 1 << 16, 0, u32::from(b'.'), 0]), Some([0; 4]));
        assert_eq!(call(3, [STAT_PATH | 4 << 16, 0, file, 0]), Some([0; 4]));
        let fetch = [STAT_FETCH, 0, 0, STAT_BYTES as u32];
        assert_eq!(call(3, fetch), Some([0; 4]));
        assert_eq!(call(1, fetch), Some([0; 4]));

        assert_eq!(call(3, [STAT_BEGIN | 4 << 16, 0, 0, 0]), Some([0; 4]));
        assert_eq!(call(3 + MAX_TASKS as u32, [STAT_PATH | 4 << 16, 0, file, 0]), Some([EINVAL, 0, 0, 0]));
    }

    #[test]
    fn sibling_fifo_open_publishes_only_on_completion_and_cancels_by_endpoint() {
        let mut ram = [0; 64 * 1024];
        let mut scratch = [];
        let mut server = Server::with_process_ops(NoDisk, |_, _| panic!(), |_, _, _| panic!(), &mut scratch)
            .with_tmpfs(&mut ram).with_input_copy(|endpoint, message| {
                let argument: u32 = match endpoint {
                    4 => 0o600,
                    1 => crate::O_WRONLY | crate::O_NONBLOCK,
                    _ => panic!("unexpected caller endpoint {endpoint}"),
                };
                message[..4].copy_from_slice(&argument.to_le_bytes());
                message[4..8].fill(0);
                message[8..].copy_from_slice(b"/tmp/f");
                Ok(())
            });
        let call = |server: &mut Server<'_>, endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(&mut server, 1, [GETPID, 0, 0, 0]), Some([0, 1, 0, 0]));
        assert_eq!(server.dispatch(4, [MKSPECIALAT, AT_FDCWD as u32, 0, 14], |_| panic!(), |_| panic!()), [0; 4]);
        let read_begin = [OPEN_BEGIN | 6 << 16, O_RDONLY | crate::O_CLOEXEC, 0, 0];
        let read_open = [OPEN_CHUNK | 6 << 16, 0, u32::from_le_bytes(*b"/tmp"), u32::from_le_bytes(*b"/f\0\0")];
        let write_open = [OPENAT, AT_FDCWD as u32, 0, 14];
        assert_eq!(call(&mut server, 3, read_begin), Some([0; 4]));
        assert_eq!(call(&mut server, 3, read_open), None);
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(call(&mut server, 1, [CLOSE, 3, 0, 0]), Some([EBADF, 0, 0, 0]));
        assert_eq!(call(&mut server, 1, [DUP, 2, 0, 0]), Some([0, 3, 0, 0]));
        assert!(!server.cancel_io(3 + MAX_TASKS as u32));
        assert!(server.cancel_io(3));
        assert_eq!(call(&mut server, 1, write_open), Some([ENXIO, 0, 0, 0]));

        assert_eq!(call(&mut server, 3, read_begin), Some([0; 4]));
        assert_eq!(call(&mut server, 3, read_open), None);
        assert_eq!(call(&mut server, 1, write_open), Some([0, 4, 0, 0]));
        assert_eq!(server.next_pipe_reply(), Some((3, [0, 5, 0, 0])));
        assert_eq!(call(&mut server, 1, [FCNTL, 5, crate::F_GETFD, 0]), Some([0, crate::FD_CLOEXEC, 0, 0]));
        assert_eq!(call(&mut server, 1, [CLOSE, 3, 0, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [CLOSE, 4, 0, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [CLOSE, 5, 0, 0]), Some([0; 4]));

        assert_eq!(call(&mut server, 3, read_begin), Some([0; 4]));
        assert_eq!(call(&mut server, 3, read_open), None);
        for fd in 3..31 {
            assert_eq!(call(&mut server, 1, [DUP, 2, 0, 0]), Some([0, fd, 0, 0]));
        }
        assert_eq!(call(&mut server, 1, write_open), Some([0, 31, 0, 0]));
        assert_eq!(server.next_pipe_reply(), Some((3, [EMFILE, 0, 0, 0])));
        assert_eq!(call(&mut server, 1, [CLOSE, 31, 0, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, write_open), Some([ENXIO, 0, 0, 0]));
    }

    #[test]
    fn sibling_pipe_requests_keep_the_original_open_description() {
        let mut server = Server::new();
        let call = |server: &mut Server<'_>, endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        let read = [READ | 1 << 16, 3, 0, 0];
        assert_eq!(call(&mut server, 3, read), None);
        assert_eq!(call(&mut server, 4, read), None);
        assert!(server.cancel_io(4));
        assert_eq!(call(&mut server, 1, [CLOSE, 3, 0, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [PIPE, crate::O_NONBLOCK, 0, 0]), Some([0, 3, 5, 0]));
        assert_eq!(call(&mut server, 1, [WRITE | 1 << 16, 4, 42, 0]), Some([0, 1, 0, 0]));
        assert_eq!(server.next_pipe_reply(), Some((3, [0, READ_PIPE | 1, 42, 0])));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(call(&mut server, 1, read), Some([crate::EAGAIN, 0, 0, 0]));

        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 6, 7, 0]));
        assert_eq!(call(&mut server, 3, [PIPE_WRITE_BEGIN | 2 << 16, 7, 0, 0]), Some([0, 1, 0, 0]));
        assert_eq!(call(&mut server, 1, [CLOSE, 7, 0, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [DUP, 5, 0, 0]), Some([0, 7, 0, 0]));
        assert_eq!(call(&mut server, 3, [PIPE_WRITE_CHUNK | 2 << 16, 0, 0x4241, 0]), Some([0, 2, 0, 0]));
        assert_eq!(call(&mut server, 1, [READ | 2 << 16, 6, 0, 0]), Some([0, READ_PIPE | 2, 0x4241, 0]));
        assert_eq!(call(&mut server, 1, read), Some([crate::EAGAIN, 0, 0, 0]));
    }

    #[test]
    fn only_a_committed_worker_exit_drops_its_staged_transfer() {
        let mut server = Server::new();
        for caller in [1, 3] {
            let begin = [OPEN_BEGIN | (4 << 16), O_RDONLY, 0, 0];
            assert_eq!(server.request_for_process(caller, 1, begin, |_| (), |_| Ok(None)), Some([0; 4]));
        }
        let exit = [THREAD_EXIT, 73, 0, 0];
        assert_eq!(server.thread_request(3, exit, |_, _| unreachable!(), |_, _| Err(EPERM)), Some(Err(EPERM)));
        assert_eq!(server.transfers[2].endpoint, 3);
        assert_eq!(server.thread_request(3, exit, |_, _| unreachable!(), |caller, value| {
            assert_eq!((caller, value), (3, 73));
            Ok(())
        }), Some(Ok(())));
        assert_eq!(server.transfers[2].endpoint, 0);
        assert_eq!(server.transfers[0].endpoint, 1);
    }

    #[test]
    fn accepted_exec_clears_sibling_transfers_and_keeps_process_descriptors() {
        let mut server = Server::new();
        let call = |server: &mut Server<'_>, endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        assert_eq!(call(&mut server, 3, [READ | 1 << 16, 3, 0, 0]), None);
        server.shared_exec_prepared = Some(1);
        server.complete_shared_memory_reply(1, 1, [EXEC_ARGS, 0, 0, 0], [0; 4]).unwrap();
        assert!(!server.cancel_io(3));
        assert_eq!(call(&mut server, 1, [WRITE | 1 << 16, 4, 42, 0]), Some([0, 1, 0, 0]));
        assert_eq!(server.next_pipe_reply(), None);
        assert_eq!(call(&mut server, 1, [READ | 1 << 16, 3, 0, 0]), Some([0, READ_PIPE | 1, 42, 0]));
    }

    #[test]
    fn worker_exec_moves_its_private_descriptor_table_back_to_the_process() {
        let mut server = Server::new();
        let call = |server: &mut Server<'_>, endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!())
        };
        assert_eq!(call(&mut server, 1, [PIPE, 0, 0, 0]), Some([0, 3, 4, 0]));
        server.start_fd_member(1, 3, 1);
        server.unshare_fds(3, 1);
        server.restore_fds();
        assert_eq!(call(&mut server, 3, [DUP3, 4, 5, 0]), Some([0, 5, 0, 0]));
        assert_eq!(call(&mut server, 3, [DUP3, 4, 6, crate::O_CLOEXEC]), Some([0, 6, 0, 0]));
        assert_eq!(call(&mut server, 1, [FCNTL, 5, crate::F_GETFD, 0]), Some([EBADF, 0, 0, 0]));

        let request = [EXEC_ARGS, 0, 0, 0];
        let reply = [0; 4];
        assert!(server.reply_credentials_for_process(3, 1, request, reply).is_none());
        server.shared_exec_prepared = Some(3);
        assert!(server.reply_credentials_for_process(3, 1, request, reply).is_some());
        assert!(server.reply_credentials_for_process(3, 1, [SETEUID, 0, 0, 0], reply).is_none());
        server.complete_shared_memory_reply(3, 1, request, reply).unwrap();

        assert_eq!(call(&mut server, 1, [FCNTL, 5, crate::F_GETFD, 0]), Some([0; 4]));
        assert_eq!(call(&mut server, 1, [FCNTL, 6, crate::F_GETFD, 0]), Some([EBADF, 0, 0, 0]));
        assert_eq!(call(&mut server, 1, [WRITE | 1 << 16, 5, 42, 0]), Some([0, 1, 0, 0]));
        assert_eq!(call(&mut server, 1, [READ | 1 << 16, 3, 0, 0]), Some([0, READ_PIPE | 1, 42, 0]));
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
    fn worker_duplicates_share_status_flags_and_keep_descriptor_flags_separate() {
        use crate::{FD_CLOEXEC, F_GETFD, F_GETFL, F_SETFL, O_NONBLOCK};
        let mut server = Server::new();
        let mut call = |endpoint, request| {
            server.request_for_process(endpoint, 1, request, |_| panic!(), |_| panic!()).unwrap()
        };
        assert_eq!(call(1, [PIPE, 0, 0, 0]), [0, 3, 4, 0]);
        assert_eq!(call(3, [DUP3, 4, 5, crate::O_CLOEXEC]), [0, 5, 0, 0]);
        assert_eq!(call(1, [FCNTL, 5, F_GETFD, 0]), [0, FD_CLOEXEC, 0, 0]);
        assert_eq!(call(3, [FCNTL, 5, F_SETFL, O_NONBLOCK]), [0; 4]);
        assert_ne!(call(1, [FCNTL, 4, F_GETFL, 0])[1] & O_NONBLOCK, 0);
        assert_eq!(call(3, [DUP2, 4, 5, 0]), [0, 5, 0, 0]);
        assert_eq!(call(1, [FCNTL, 5, F_GETFD, 0]), [0; 4]);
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
    fn raw_terminal_waits_for_the_first_byte_and_returns_the_available_prefix() {
        let mut server = Server::new();
        let mut read = |size: u32, fd| {
            server.dispatch(1, [READ | (size << 16), fd, 0, 0], |_| panic!(), |_| panic!())
        };
        assert_eq!(read(0u32, 0), [0; 4]);
        assert_eq!(read(1, 1), [EBADF, 0, 0, 0]);
        server.terminal.attrs.c_lflag = 0;
        server.terminal.attrs.c_iflag = 0;
        let request = [READ | 8 << 16, 0, 0, 0];
        assert_eq!(server.request(1, request, |_| panic!(), |block| {
            assert!(!block);
            Ok(None)
        }), None);
        let mut input = [Some(0xff), Some(0), None].into_iter();
        let reply = server.next_terminal_reply(|_| panic!(), || Ok(input.next().unwrap()));
        assert_eq!(reply, Some((1, [0, 2, 0xff, 0])));
        assert!(input.next().is_none());
    }
}
