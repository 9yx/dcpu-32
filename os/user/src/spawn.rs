//! Child setup for POSIX spawn. File actions use the normal POSIX service.
use crate::{
    client::encode_arguments,
    exec::{exec_path, Arguments, DEFAULT_PATH},
    config::{sysconf, SC_OPEN_MAX},
    process::SchedParam,
    signal::{sigaction, sigfillset, signal_bit, sigprocmask, SigAction, SigSet, SIGKILL,
             SIGSTOP, SIG_BLOCK, SIG_SETMASK},
    EBADF, EINVAL, ENAMETOOLONG, ENOENT, ENOEXEC, ENOMEM, FD_CLOEXEC, F_GETFD, F_SETFD, PATH_MAX,
};
use dcpu32_os_abi::signal::SIGNALS;

#[cfg(target_arch = "dcpu32")]
pub mod ffi;

pub const POSIX_SPAWN_RESETIDS: u32 = 1;
pub const POSIX_SPAWN_SETPGROUP: u32 = 2;
pub const POSIX_SPAWN_SETSIGDEF: u32 = 4;
pub const POSIX_SPAWN_SETSIGMASK: u32 = 8;
pub const POSIX_SPAWN_SETSID: u32 = 16;
pub const POSIX_SPAWN_SETSCHEDPARAM: u32 = 32;
pub const POSIX_SPAWN_SETSCHEDULER: u32 = 64;
const FLAGS: u32 = POSIX_SPAWN_RESETIDS | POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF
    | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSID | POSIX_SPAWN_SETSCHEDPARAM | POSIX_SPAWN_SETSCHEDULER;
const GROUP_OR_SESSION: u32 = POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSID;
const MAX_ACTIONS: usize = 32;
const PATH_BYTES: usize = 4096;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Attributes {
    pub flags: u32,
    pub group: i32,
    pub signal_default: SigSet,
    pub signal_mask: SigSet,
    pub sched_policy: i32,
    pub sched_param: SchedParam,
}

fn validate_flags(flags: u32) -> Result<(), u32> {
    if flags & !FLAGS != 0 || flags & GROUP_OR_SESSION == GROUP_OR_SESSION {
        return Err(EINVAL);
    }
    Ok(())
}

#[derive(Clone, Copy)]
#[repr(C)]
struct Entry {
    action: u32,
    fd: i32,
    target: i32,
    flags: u32,
    mode: u32,
    start: u16,
    len: u16,
}

const CLOSE: u32 = 0;
const DUP2: u32 = 1;
const OPEN: u32 = 2;
const CHDIR: u32 = 3;
const FCHDIR: u32 = 4;

impl Entry {
    const fn new(action: u32, fd: i32) -> Self {
        Self { action, fd, target: 0, flags: 0, mode: 0, start: 0, len: 0 }
    }
}

/// Ordered file actions with owned pathnames.
#[repr(C)]
pub struct FileActions {
    count: u32,
    used: u32,
    entries: [Entry; MAX_ACTIONS],
    paths: [u8; PATH_BYTES],
}

impl Default for FileActions {
    fn default() -> Self {
        Self::new()
    }
}

impl FileActions {
    pub const fn new() -> Self {
        Self { count: 0, used: 0, entries: [Entry::new(CLOSE, 0); MAX_ACTIONS], paths: [0; PATH_BYTES] }
    }

    fn push(&mut self, mut entry: Entry, path: &[u8]) -> Result<(), u32> {
        validate_path(path)?;
        let start = self.used as usize;
        let end = start + path.len();
        if self.count as usize == MAX_ACTIONS || end > PATH_BYTES {
            return Err(ENOMEM);
        }
        self.paths[start..end].copy_from_slice(path);
        entry.start = start as u16;
        entry.len = path.len() as u16;
        self.entries[self.count as usize] = entry;
        self.used = end as u32;
        self.count += 1;
        Ok(())
    }

    pub fn add_close(&mut self, fd: i32) -> Result<(), u32> {
        self.add_descriptor_action(CLOSE, fd)
    }

    pub fn add_dup2(&mut self, fd: i32, target: i32) -> Result<(), u32> {
        check_open_range(&[fd, target])?;
        self.push(Entry { target, ..Entry::new(DUP2, fd) }, b"")
    }

    pub fn add_open(&mut self, fd: i32, path: &[u8], flags: u32, mode: u32) -> Result<(), u32> {
        check_open_range(&[fd])?;
        self.push(Entry { flags, mode, ..Entry::new(OPEN, fd) }, path)
    }

    pub fn add_chdir(&mut self, path: &[u8]) -> Result<(), u32> {
        self.push(Entry::new(CHDIR, 0), path)
    }

    pub fn add_fchdir(&mut self, fd: i32) -> Result<(), u32> {
        self.add_descriptor_action(FCHDIR, fd)
    }

    fn add_descriptor_action(&mut self, action: u32, fd: i32) -> Result<(), u32> {
        if fd < 0 {
            return Err(EBADF);
        }
        self.push(Entry::new(action, fd), b"")
    }

    fn apply(&self) -> Result<(), u32> {
        for entry in &self.entries[..self.count as usize] {
            let start = entry.start as usize;
            let path = &self.paths[start..start + entry.len as usize];
            let fd = entry.fd;
            match entry.action {
                CLOSE => match crate::close(fd) {
                    Err(EBADF) => check_open_range(&[fd])?,
                    result => result?,
                },
                DUP2 if fd == entry.target => {
                    let flags = crate::fcntl(fd, F_GETFD, 0)? as u32;
                    crate::fcntl(fd, F_SETFD, flags & !FD_CLOEXEC)?;
                }
                DUP2 => { crate::dup2(fd, entry.target)?; }
                OPEN => {
                    close_if_open(fd)?;
                    let opened = crate::client::open_mode_internal(path, entry.flags, entry.mode)?;
                    if opened != fd {
                        let flags = crate::fcntl(opened, F_GETFD, 0)? as u32;
                        crate::dup2(opened, fd)?;
                        crate::close(opened)?;
                        crate::fcntl(fd, F_SETFD, flags)?;
                    }
                }
                CHDIR => crate::chdir(path)?,
                FCHDIR => crate::fchdir(fd)?,
                _ => return Err(EINVAL),
            }
        }
        Ok(())
    }
}

fn check_open_range(descriptors: &[i32]) -> Result<(), u32> {
    if descriptors.iter().any(|&fd| fd < 0) {
        return Err(EBADF);
    }
    let limit = sysconf(SC_OPEN_MAX)?.ok_or(EINVAL)?;
    if descriptors.iter().any(|&fd| fd >= limit) {
        return Err(EBADF);
    }
    Ok(())
}

fn close_if_open(fd: i32) -> Result<(), u32> {
    match crate::close(fd) {
        Err(EBADF) => Ok(()),
        result => result,
    }
}

fn validate_path(path: &[u8]) -> Result<(), u32> {
    if path.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    if path.contains(&0) {
        return Err(EINVAL);
    }
    Ok(())
}

pub fn posix_spawn(
    path: &[u8], actions: Option<&FileActions>, attrs: Option<&Attributes>,
    argv: &[&[u8]], envp: &[&[u8]],
) -> Result<i32, u32> {
    let mut args = Arguments::new();
    encode_arguments(&mut args, argv.iter().copied(), envp.iter().copied())?;
    spawn(path, None, actions, attrs, &mut args)
}

/// Search the caller's PATH. A relative directory is evaluated after file actions.
pub fn posix_spawnp(
    file: &[u8], path: Option<&[u8]>, actions: Option<&FileActions>, attrs: Option<&Attributes>,
    argv: &[&[u8]], envp: &[&[u8]],
) -> Result<i32, u32> {
    let mut args = Arguments::new();
    encode_arguments(&mut args, argv.iter().copied(), envp.iter().copied())?;
    spawn(file, Some(path.unwrap_or(DEFAULT_PATH)), actions, attrs, &mut args)
}

fn spawn(
    file: &[u8], search: Option<&[u8]>, actions: Option<&FileActions>,
    attrs: Option<&Attributes>, args: &mut Arguments,
) -> Result<i32, u32> {
    validate_path(file)?;
    if file.is_empty() {
        return Err(ENOENT);
    }
    spawn_with(actions, attrs, || {
        let _ = exec_path(file, search, args, |_, _| Err(ENOEXEC));
    })
}

pub(crate) fn spawn_with(
    actions: Option<&FileActions>, attrs: Option<&Attributes>, load: impl FnOnce(),
) -> Result<i32, u32> {
    let attrs = attrs.copied().unwrap_or_default();
    validate_flags(attrs.flags)?;
    if attrs.flags & POSIX_SPAWN_SETPGROUP != 0 && attrs.group < 0 {
        return Err(EINVAL);
    }

    #[cfg(target_arch = "aarch64")]
    if attrs.flags & !(POSIX_SPAWN_SETSIGDEF | POSIX_SPAWN_SETSIGMASK) != 0 {
        return Err(crate::ENOSYS);
    }

    // Prevent an inherited user handler from running in the intermediate child.
    let mask = sigprocmask(SIG_BLOCK, Some(sigfillset()))?;
    #[cfg(target_arch = "aarch64")]
    let pid = crate::fork();
    #[cfg(target_arch = "dcpu32")]
    let pid = crate::allocator::with_heap_lock(crate::fork_without_handlers);
    if pid == Ok(0) {
        if prepare_child(attrs, mask, actions).is_ok() {
            load();
        }
        crate::exit(127);
    }
    sigprocmask(SIG_SETMASK, Some(mask))?;
    pid
}

fn prepare_child(attrs: Attributes, mask: SigSet, actions: Option<&FileActions>) -> Result<(), u32> {
    #[cfg(target_arch = "dcpu32")]
    prepare_identity(attrs)?;

    for signal in 1..=SIGNALS as i32 {
        let Some(bit) = signal_bit(signal) else { continue; };
        if signal == SIGKILL || signal == SIGSTOP {
            continue;
        }
        let reset = attrs.flags & POSIX_SPAWN_SETSIGDEF != 0
            && attrs.signal_default & bit != 0;
        let current = sigaction(signal, None)?;
        if reset || (!current.is_default() && !current.is_ignored()) {
            sigaction(signal, Some(SigAction::DEFAULT))?;
        }
    }
    let mask = if attrs.flags & POSIX_SPAWN_SETSIGMASK != 0 { attrs.signal_mask } else { mask };
    sigprocmask(SIG_SETMASK, Some(mask))?;
    if let Some(actions) = actions {
        actions.apply()?;
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
fn prepare_identity(attrs: Attributes) -> Result<(), u32> {
    if attrs.flags & POSIX_SPAWN_SETSID != 0 {
        crate::setsid()?;
    }
    if attrs.flags & POSIX_SPAWN_SETPGROUP != 0 {
        crate::setpgid(0, attrs.group)?;
    }
    if attrs.flags & (POSIX_SPAWN_SETSCHEDULER | POSIX_SPAWN_SETSCHEDPARAM) != 0 {
        let policy = (attrs.flags & POSIX_SPAWN_SETSCHEDULER != 0).then_some(attrs.sched_policy);
        crate::process::set_scheduling(0, policy, attrs.sched_param)?;
    }
    if attrs.flags & POSIX_SPAWN_RESETIDS != 0 {
        crate::setegid(crate::getgid()?)?;
        crate::seteuid(crate::getuid()?)?;
    }
    Ok(())
}
