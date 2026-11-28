//! Child setup for POSIX spawn. File actions use the normal POSIX service.
use crate::{
    client::{encode_arguments, exec_encoded},
    descriptors::OPEN_MAX,
    signal::{sigaction, sigfillset, signal_bit, sigprocmask, SigAction, SigSet, SIGKILL,
             SIGSTOP, SIG_BLOCK, SIG_SETMASK},
    EACCES, EBADF, EINVAL, EISDIR, ENAMETOOLONG, ENOENT, ENOTDIR, FD_CLOEXEC, F_GETFD,
    F_SETFD, PATH_MAX,
};
use dcpu32_os_abi::signal::SIGNALS;

pub mod ffi;

pub const POSIX_SPAWN_RESETIDS: u32 = 1;
pub const POSIX_SPAWN_SETPGROUP: u32 = 2;
pub const POSIX_SPAWN_SETSIGDEF: u32 = 4;
pub const POSIX_SPAWN_SETSIGMASK: u32 = 8;
pub const POSIX_SPAWN_SETSID: u32 = 16;
const FLAGS: u32 = POSIX_SPAWN_RESETIDS | POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF
    | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSID;
const GROUP_OR_SESSION: u32 = POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSID;
const DEFAULT_PATH: &[u8] = b"/bin:/usr/bin";
const MAX_ACTIONS: usize = 32;
const PATH_BYTES: usize = 4096;
const ENOMEM: u32 = 12;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Attributes {
    pub flags: u32,
    pub group: i32,
    pub signal_default: SigSet,
    pub signal_mask: SigSet,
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
        check_fd(fd)?;
        self.push(Entry::new(CLOSE, fd), b"")
    }

    pub fn add_dup2(&mut self, fd: i32, target: i32) -> Result<(), u32> {
        check_fd(fd)?;
        check_fd(target)?;
        self.push(Entry { target, ..Entry::new(DUP2, fd) }, b"")
    }

    pub fn add_open(&mut self, fd: i32, path: &[u8], flags: u32, mode: u32) -> Result<(), u32> {
        check_fd(fd)?;
        self.push(Entry { flags, mode, ..Entry::new(OPEN, fd) }, path)
    }

    pub fn add_chdir(&mut self, path: &[u8]) -> Result<(), u32> {
        self.push(Entry::new(CHDIR, 0), path)
    }

    pub fn add_fchdir(&mut self, fd: i32) -> Result<(), u32> {
        check_fd(fd)?;
        self.push(Entry::new(FCHDIR, fd), b"")
    }

    fn apply(&self) -> Result<(), u32> {
        for entry in &self.entries[..self.count as usize] {
            let start = entry.start as usize;
            let path = &self.paths[start..start + entry.len as usize];
            let fd = entry.fd;
            match entry.action {
                CLOSE => close_if_open(fd)?,
                DUP2 if fd == entry.target => {
                    let flags = crate::fcntl(fd, F_GETFD, 0)? as u32;
                    crate::fcntl(fd, F_SETFD, flags & !FD_CLOEXEC)?;
                }
                DUP2 => { crate::dup2(fd, entry.target)?; }
                OPEN => {
                    close_if_open(fd)?;
                    let opened = crate::open_mode(path, entry.flags, entry.mode)?;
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

fn check_fd(fd: i32) -> Result<(), u32> {
    if (0..OPEN_MAX as i32).contains(&fd) { Ok(()) } else { Err(EBADF) }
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
    spawn(path, None, actions, attrs, encode_arguments(argv, envp)?.encoded())
}

/// Search the caller's PATH. A relative directory is evaluated after file actions.
pub fn posix_spawnp(
    file: &[u8], path: Option<&[u8]>, actions: Option<&FileActions>, attrs: Option<&Attributes>,
    argv: &[&[u8]], envp: &[&[u8]],
) -> Result<i32, u32> {
    spawn(file, Some(path.unwrap_or(DEFAULT_PATH)), actions, attrs, encode_arguments(argv, envp)?.encoded())
}

fn spawn(
    file: &[u8], search: Option<&[u8]>, actions: Option<&FileActions>,
    attrs: Option<&Attributes>, args: &[u8],
) -> Result<i32, u32> {
    validate_path(file)?;
    if file.is_empty() {
        return Err(ENOENT);
    }
    let attrs = attrs.copied().unwrap_or_default();
    validate_flags(attrs.flags)?;
    if attrs.flags & POSIX_SPAWN_SETPGROUP != 0 && attrs.group < 0 {
        return Err(EINVAL);
    }

    // Prevent an inherited user handler from running in the intermediate child.
    let mask = sigprocmask(SIG_BLOCK, Some(sigfillset()))?;
    let pid = crate::fork();
    if pid == Ok(0) {
        let _ = prepare_child(attrs, mask, actions).and_then(|()| execute(file, search, args));
        crate::exit(127);
    }
    sigprocmask(SIG_SETMASK, Some(mask))?;
    pid
}

fn prepare_child(attrs: Attributes, mask: SigSet, actions: Option<&FileActions>) -> Result<(), u32> {
    if attrs.flags & POSIX_SPAWN_SETSID != 0 {
        crate::setsid()?;
    }
    if attrs.flags & POSIX_SPAWN_SETPGROUP != 0 {
        crate::setpgid(0, attrs.group)?;
    }
    if attrs.flags & POSIX_SPAWN_RESETIDS != 0 {
        crate::setegid(crate::getgid()?)?;
        crate::seteuid(crate::getuid()?)?;
    }

    for signal in 1..=SIGNALS as i32 {
        if signal == SIGKILL || signal == SIGSTOP {
            continue;
        }
        let reset = attrs.flags & POSIX_SPAWN_SETSIGDEF != 0
            && attrs.signal_default & signal_bit(signal).unwrap_or(0) != 0;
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

fn execute(file: &[u8], search: Option<&[u8]>, args: &[u8]) -> Result<core::convert::Infallible, u32> {
    let Some(path) = search.filter(|_| !file.contains(&b'/')) else {
        return exec_encoded(file, args);
    };
    let mut candidate = [0; PATH_MAX];
    let mut error = ENOENT;
    for directory in path.split(|&byte| byte == b':') {
        let slash = usize::from(!directory.is_empty() && !directory.ends_with(b"/"));
        if directory.len() >= PATH_MAX - file.len() - slash {
            continue;
        }
        let start = directory.len() + slash;
        candidate[..directory.len()].copy_from_slice(directory);
        if slash == 1 {
            candidate[start - 1] = b'/';
        }
        candidate[start..start + file.len()].copy_from_slice(file);
        match exec_encoded(&candidate[..start + file.len()], args) {
            Err(ENOENT | ENOTDIR) => {}
            Err(EACCES | EISDIR) => error = EACCES,
            result => return result,
        }
    }
    Err(error)
}
