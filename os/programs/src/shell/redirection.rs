//! Apply parsed shell redirections through the guest descriptor API.
use super::syntax::{descriptor_number, Error, RedirectKind, Redirection, REDIRECT_FDS};
use crate::io::{diagnostic, write_all};
use dcpu32_user::{
    close, dup2, fcntl, fstat, lseek, open, pipe, stat, temporary::unnamed_file, EBADF, EEXIST, ENOENT,
    F_DUPFD_CLOEXEC, F_GETFD, F_GETFL, F_SETFD, F_SETFL, O_ACCMODE, O_APPEND, O_CREAT, O_EXCL,
    O_NONBLOCK, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, PIPE_BUF, SEEK_SET,
};

pub(super) enum Failure {
    Io,
    Expansion(Error),
}

pub(super) fn apply<'a>(
    redirects: impl Iterator<Item = (Redirection<'a>, Option<usize>)>,
    noclobber: bool,
    mut save: impl FnMut(i32) -> Result<(), u32>,
    mut document: impl FnMut(i32, usize) -> Result<Option<u8>, Failure>,
) -> Result<Option<u8>, Failure> {
    let mut status = None;
    for (redirect, key) in redirects {
        let result = save(redirect.fd).map_err(|_| Failure::Io).and_then(|()| {
            if let Some(key) = key {
                document(redirect.fd, key)
            } else {
                redirect.apply(noclobber).map(|()| None).map_err(|_| Failure::Io)
            }
        });
        match result {
            Ok(last) => status = last.or(status),
            Err(Failure::Expansion(error)) => return Err(Failure::Expansion(error)),
            Err(Failure::Io) => {
                let message = match redirect.kind {
                    RedirectKind::Input => b"cannot open input".as_slice(),
                    RedirectKind::ReadWrite => b"cannot open for reading and writing",
                    RedirectKind::HereDocument | RedirectKind::HereDocumentTabs => b"cannot install here-document",
                    RedirectKind::DuplicateInput | RedirectKind::DuplicateOutput => b"cannot redirect descriptor",
                    _ => b"cannot open output",
                };
                diagnostic(b"sh", redirect.operand, message);
                return Err(Failure::Io);
            }
        }
    }
    Ok(status)
}

// Feed the bounded document before installing its read end. Nonblocking
// writes prevent a full pipe from stalling the interpreter before execution.
pub(super) fn document(target: i32, bytes: &[u8]) -> Result<(), Failure> {
    if bytes.len() > PIPE_BUF {
        let file = unnamed_file().map_err(|_| Failure::Io)?;
        let written = write_all(file, bytes).and_then(|_| lseek(file, 0, SEEK_SET).map(|_| ()));
        let installed = written.and_then(|_| {
            if file == target {
                fcntl(file, F_SETFD, 0).map(|_| ())
            } else {
                dup2(file, target).map(|_| ())
            }
        });
        if file == target && installed.is_ok() {
            return Ok(());
        }
        return installed.and(close(file)).map_err(|_| Failure::Io);
    }
    let (reader, writer) = pipe().map_err(|_| Failure::Io)?;
    let written = fcntl(writer, F_SETFL, O_NONBLOCK).and_then(|_| write_all(writer, bytes));
    if written.and(close(writer)).is_err() {
        let _ = close(reader);
        return Err(Failure::Io);
    }
    if reader == target {
        return Ok(());
    }
    let installed = dup2(reader, target).map(|_| ());
    installed.and(close(reader)).map_err(|_| Failure::Io)
}

fn open_noclobber(path: &[u8]) -> Result<i32, u32> {
    use dcpu32_user::stat::{S_IFMT, S_IFREG};

    match stat(path) {
        Ok(info) if info.st_mode & S_IFMT == S_IFREG => return Err(EEXIST),
        Ok(_) => (),
        Err(ENOENT) => return open(path, O_WRONLY | O_CREAT | O_EXCL),
        Err(error) => return Err(error),
    }
    // A rename can replace a device or FIFO between stat and open.
    let fd = open(path, O_WRONLY)?;
    match fstat(fd) {
        Ok(info) if info.st_mode & S_IFMT != S_IFREG => Ok(fd),
        result => {
            let _ = close(fd);
            Err(result.err().unwrap_or(EEXIST))
        }
    }
}

impl Redirection<'_> {
    fn apply(self, noclobber: bool) -> Result<(), u32> {
        use RedirectKind::*;
        let fd = match self.kind {
            Input => open(self.operand, O_RDONLY),
            Output if noclobber => open_noclobber(self.operand),
            Output | Clobber => open(self.operand, O_WRONLY | O_CREAT | O_TRUNC),
            Append => open(self.operand, O_WRONLY | O_CREAT | O_APPEND),
            ReadWrite => open(self.operand, O_RDWR | O_CREAT),
            HereDocument | HereDocumentTabs => return Err(EBADF),
            DuplicateInput | DuplicateOutput => {
                if self.operand == b"-" {
                    return close_if_open(self.fd);
                }
                let source = descriptor_number(self.operand).ok_or(EBADF)?;
                let access = fcntl(source, F_GETFL, 0)? as u32 & O_ACCMODE;
                if (self.kind == DuplicateInput && access == O_WRONLY)
                    || (self.kind == DuplicateOutput && access == O_RDONLY)
                {
                    return Err(EBADF);
                }
                return dup2(source, self.fd).map(|_| ());
            }
        }?;
        if fd == self.fd {
            return Ok(());
        }
        let installed = dup2(fd, self.fd).map(|_| ());
        let closed = close(fd);
        installed.and(closed)
    }
}

#[derive(Clone, Copy)]
enum Saved {
    Closed,
    Open { copy: i32, flags: u32 },
}

pub(super) struct SavedDescriptors([Option<Saved>; REDIRECT_FDS]);

impl SavedDescriptors {
    pub(super) fn new() -> Self {
        Self([None; REDIRECT_FDS])
    }

    pub(super) fn save(&mut self, target: i32) -> Result<(), u32> {
        let entry = &mut self.0[target as usize];
        if entry.is_none() {
            *entry = Some(match fcntl(target, F_GETFD, 0) {
                Ok(flags) => Saved::Open {
                    copy: fcntl(target, F_DUPFD_CLOEXEC, REDIRECT_FDS as u32)?,
                    flags: flags as u32,
                },
                Err(EBADF) => Saved::Closed,
                Err(errno) => return Err(errno),
            });
        }
        Ok(())
    }

    pub(super) fn restore(self) -> Result<(), u32> {
        let mut result = Ok(());
        for (target, saved) in self.0.into_iter().enumerate() {
            let target = target as i32;
            let restored = match saved {
                None => continue,
                Some(Saved::Closed) => close_if_open(target),
                Some(Saved::Open { copy, flags }) => {
                    let restored = dup2(copy, target).and_then(|_| fcntl(target, F_SETFD, flags));
                    let closed = close(copy);
                    restored.map(|_| ()).and(closed)
                }
            };
            result = result.and(restored);
        }
        result
    }

    pub(super) fn discard(self) -> Result<(), u32> {
        let mut result = Ok(());
        for saved in self.0.into_iter().flatten() {
            if let Saved::Open { copy, .. } = saved {
                result = result.and(close(copy));
            }
        }
        result
    }
}

fn close_if_open(fd: i32) -> Result<(), u32> {
    match close(fd) {
        Err(EBADF) => Ok(()),
        result => result,
    }
}
