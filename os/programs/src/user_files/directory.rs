use dcpu32_user::{
    close,
    dirent::DirEntry,
    fchdir, fstatat, getcwd, lseek, open, read_dir,
    stat::{S_IFDIR, S_IFMT, S_IFREG},
    EIO, ENOENT, ENOTDIR, O_CLOEXEC, O_DIRECTORY, O_RDONLY, SEEK_SET,
};
use dcpu32_win_user::{Directory, DirectoryEntry, RewindableDirectory, DDL_DIRECTORY, DDL_HIDDEN, DDL_READONLY};

pub struct PosixDirectory {
    fd: i32,
    entry: DirEntry,
}

impl PosixDirectory {
    pub fn open(path: &[u8]) -> Result<Self, u32> {
        Ok(Self {
            fd: open(path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)?,
            entry: DirEntry::EMPTY,
        })
    }

    pub fn open_for_dialog(path: &[u8]) -> Result<Option<Self>, u32> {
        match Self::open(path) {
            Ok(directory) => Ok(Some(directory)),
            Err(ENOENT | ENOTDIR) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl Directory for PosixDirectory {
    fn next_entry(&mut self) -> Result<Option<DirectoryEntry<'_>>, u32> {
        let attributes = loop {
            if read_dir(self.fd, core::slice::from_mut(&mut self.entry), 0)? == 0 {
                return Ok(None);
            }
            let name = self.entry.name();
            if name.is_empty() || name.contains(&b'/') {
                return Err(EIO);
            }
            if name == b"." {
                continue;
            }
            let mode = match fstatat(self.fd, name, 0) {
                Ok(info) => info.st_mode,
                Err(ENOENT) => continue,
                Err(error) => return Err(error),
            };
            let mut attributes = match mode & S_IFMT {
                S_IFDIR => DDL_DIRECTORY,
                S_IFREG if mode & 0o222 == 0 => DDL_READONLY,
                S_IFREG => 0,
                _ => continue,
            };
            if name.starts_with(b".") && name != b".." {
                attributes |= DDL_HIDDEN;
            }
            break attributes;
        };
        Ok(Some(DirectoryEntry {
            name: self.entry.name(),
            attributes,
        }))
    }

    fn enter(&mut self, caption: Option<&mut [u8]>) -> Result<usize, u32> {
        fchdir(self.fd)?;
        caption.map_or(Ok(0), |output| getcwd(output).map(|path| path.len()))
    }
}

impl Drop for PosixDirectory {
    fn drop(&mut self) {
        let _ = close(self.fd);
    }
}

impl RewindableDirectory for PosixDirectory {
    fn rewind(&mut self) -> Result<(), u32> {
        lseek(self.fd, 0, SEEK_SET).map(|_| ())
    }
}
