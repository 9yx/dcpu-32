//! Process identity and POSIX mode-bit decisions, independent of IPC.
use crate::{stat::{S_IFDIR, S_IFMT, S_ISVTX}, EACCES, EINVAL, EPERM};

pub(crate) const EXECUTE: u32 = 1;
pub(crate) const WRITE: u32 = 2;
pub(crate) const READ: u32 = 4;

#[derive(Clone, Copy, Debug)]
pub(crate) struct FileAccess {
    pub(crate) mode: u32,
    pub(crate) uid: u32,
    pub(crate) gid: u32,
}

impl FileAccess {
    pub(crate) const fn root(mode: u32) -> Self {
        Self { mode, uid: 0, gid: 0 }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Identity {
    pub(crate) real: u32,
    pub(crate) effective: u32,
    saved: u32,
}

impl Identity {
    const ROOT: Self = Self { real: 0, effective: 0, saved: 0 };

    fn set(&mut self, id: u32, effective_only: bool, privileged: bool) -> Result<(), u32> {
        if id == u32::MAX {
            return Err(EINVAL);
        }
        if !privileged && id != self.real && id != self.saved {
            return Err(EPERM);
        }
        self.effective = id;
        if privileged && !effective_only {
            self.real = id;
            self.saved = id;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Credentials {
    pub(crate) user: Identity,
    pub(crate) group: Identity,
    pub(crate) mask: u32,
}

impl Credentials {
    pub(crate) const BOOT: Self = Self { user: Identity::ROOT, group: Identity::ROOT, mask: 0 };

    pub(crate) fn privileged(&self) -> bool {
        self.user.effective == 0
    }

    pub(crate) fn set_user(&mut self, id: u32, effective_only: bool) -> Result<(), u32> {
        let privileged = self.privileged();
        self.user.set(id, effective_only, privileged)
    }

    pub(crate) fn set_group(&mut self, id: u32, effective_only: bool) -> Result<(), u32> {
        let privileged = self.privileged();
        self.group.set(id, effective_only, privileged)
    }

    pub(crate) fn after_exec(&mut self) {
        self.user.saved = self.user.effective;
        self.group.saved = self.group.effective;
    }

    pub(crate) fn permits(&self, file: FileAccess, rights: u32) -> Result<(), u32> {
        if self.privileged() {
            if rights & EXECUTE == 0 || file.mode & S_IFMT == S_IFDIR || file.mode & 0o111 != 0 {
                return Ok(());
            }
            return Err(EACCES);
        }
        let shift = if self.user.effective == file.uid {
            6
        } else if self.group.effective == file.gid {
            3
        } else {
            0
        };
        if (file.mode >> shift) & rights == rights { Ok(()) } else { Err(EACCES) }
    }

    pub(crate) fn owns(&self, file: FileAccess) -> bool {
        self.privileged() || self.user.effective == file.uid
    }

    pub(crate) fn permits_entry_change(&self, parent: FileAccess, entry: Option<FileAccess>) -> Result<(), u32> {
        self.permits(parent, WRITE)?;
        if parent.mode & S_ISVTX != 0 && !self.owns(parent) && entry.is_some_and(|file| !self.owns(file)) {
            return Err(EPERM);
        }
        Ok(())
    }

    pub(crate) fn creation_access(&self, mode: u32, directory: bool) -> FileAccess {
        let allowed = if directory { 0o1777 } else { 0o777 };
        FileAccess {
            mode: mode & allowed & !self.mask, uid: self.user.effective, gid: self.group.effective,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stat::S_IFREG;

    #[test]
    fn mode_bits_choose_one_class_and_root_still_needs_an_execute_bit() {
        let mut credentials = Credentials::BOOT;
        let file = FileAccess { mode: S_IFREG | 0o046, uid: 12, gid: 34 };
        assert_eq!(credentials.permits(file, EXECUTE), Err(EACCES));
        assert_eq!(credentials.permits(FileAccess::root(S_IFDIR), EXECUTE), Ok(()));
        credentials.set_group(34, false).unwrap();
        credentials.set_user(12, false).unwrap();
        assert_eq!(credentials.permits(file, READ), Err(EACCES));
        assert_eq!(credentials.permits(FileAccess { uid: 56, ..file }, READ), Ok(()));
        assert_eq!(credentials.permits(FileAccess { uid: 56, ..file }, WRITE), Err(EACCES));
        assert_eq!(credentials.permits(FileAccess { uid: 56, gid: 78, ..file }, WRITE), Ok(()));
    }
}
