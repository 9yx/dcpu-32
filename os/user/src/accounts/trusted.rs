//! Pinned account records for utilities that can change credentials.

use super::{group::scan_group, memberships, scan_passwd, uninit_bytes, Group, Key, Passwd};
use crate::{
    close, fstat, openat, stat::{S_IFDIR, S_IFMT, S_IFREG}, AT_FDCWD, EACCES, O_CLOEXEC,
    O_DIRECTORY, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_SEARCH,
};

struct File(i32);

impl File {
    fn open(at: i32, name: &[u8], flags: u32, kind: u32) -> Result<Self, u32> {
        let file = Self(openat(at, name, flags | O_CLOEXEC | O_NOFOLLOW, 0)?);
        let info = fstat(file.0)?;
        if info.st_uid != 0 || info.st_mode & S_IFMT != kind || info.st_mode & 0o022 != 0 {
            return Err(EACCES);
        }
        Ok(file)
    }

    fn reader(&self) -> impl FnMut(&mut [u8]) -> Result<usize, u32> {
        super::database::read_at(self.0, 0)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

pub struct TrustedAccounts {
    passwd: File,
    group: File,
}

impl TrustedAccounts {
    /// Open account databases without following links and require root ownership.
    pub fn open() -> Result<Self, u32> {
        let root = File::open(AT_FDCWD, b"/", O_SEARCH | O_DIRECTORY, S_IFDIR)?;
        #[cfg(target_arch = "aarch64")]
        let root = File::open(root.0, b"data", O_SEARCH | O_DIRECTORY, S_IFDIR)?;
        let etc = File::open(root.0, b"etc", O_SEARCH | O_DIRECTORY, S_IFDIR)?;
        let passwd = File::open(etc.0, b"passwd", O_RDONLY | O_NONBLOCK, S_IFREG)?;
        let group = File::open(etc.0, b"group", O_RDONLY | O_NONBLOCK, S_IFREG)?;
        Ok(Self { passwd, group })
    }

    pub fn user<'a>(&self, uid: u32, output: &'a mut [u8]) -> Result<Option<Passwd<'a>>, u32> {
        scan_passwd(Key::Id(uid), uninit_bytes(output), self.passwd.reader())
            .map(|record| record.map(|(user, _)| user))
    }

    pub fn group<'a>(&self, name: &[u8], output: &'a mut [u8]) -> Result<Option<Group<'a>>, u32> {
        let key = if scan_group(Key::Login(name), uninit_bytes(output), self.group.reader())?.is_some() {
            Key::Login(name)
        } else if let Some(gid) = numeric_gid(name) {
            Key::Id(gid)
        } else {
            return Ok(None);
        };
        scan_group(key, uninit_bytes(output), self.group.reader()).map(|record| record.map(|(group, _, _)| group))
    }

    pub fn for_each_group(&self, login: &[u8], mut add: impl FnMut(u32) -> Result<(), u32>) -> Result<(), u32> {
        memberships(login, &mut add, self.group.reader())
    }
}

pub fn numeric_gid(name: &[u8]) -> Option<u32> {
    if name.is_empty() || !name.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let gid = core::str::from_utf8(name).ok()?.parse().ok()?;
    (gid != u32::MAX).then_some(gid)
}
