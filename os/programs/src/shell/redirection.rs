//! Apply parsed shell redirections through the guest descriptor API.
use super::syntax::{descriptor_number, RedirectKind, Redirection, REDIRECT_FDS};
use crate::io::diagnostic;
use dcpu32_user::{
    close, dup2, fcntl, open, EBADF, F_DUPFD_CLOEXEC, F_GETFD, F_GETFL, F_SETFD,
    O_ACCMODE, O_APPEND, O_CREAT, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY,
};

pub(super) fn apply<'a>(
    redirects: impl Iterator<Item = Redirection<'a>>,
    noclobber: bool,
    mut save: impl FnMut(i32) -> Result<(), u32>,
) -> Result<(), u32> {
    for redirect in redirects {
        let result = save(redirect.fd).and_then(|()| redirect.apply(noclobber));
        if let Err(errno) = result {
            let message = match redirect.kind {
                RedirectKind::Input => b"cannot open input".as_slice(),
                RedirectKind::ReadWrite => b"cannot open for reading and writing",
                RedirectKind::DuplicateInput | RedirectKind::DuplicateOutput => b"cannot redirect descriptor",
                _ => b"cannot open output",
            };
            diagnostic(b"sh", redirect.operand, message);
            return Err(errno);
        }
    }
    Ok(())
}

impl Redirection<'_> {
    fn apply(self, noclobber: bool) -> Result<(), u32> {
        use RedirectKind::*;
        let flags = match self.kind {
            Input => O_RDONLY,
            Output if noclobber => O_WRONLY | O_CREAT | O_EXCL,
            Output | Clobber => O_WRONLY | O_CREAT | O_TRUNC,
            Append => O_WRONLY | O_CREAT | O_APPEND,
            ReadWrite => O_RDWR | O_CREAT,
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
        };
        let fd = open(self.operand, flags)?;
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

    pub(super) fn original(&self, target: i32) -> i32 {
        match self.0.get(target as usize).copied().flatten() {
            Some(Saved::Open { copy, .. }) => copy,
            _ => target,
        }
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
}

fn close_if_open(fd: i32) -> Result<(), u32> {
    match close(fd) {
        Err(EBADF) => Ok(()),
        result => result,
    }
}
