//! Locked access to the guest user-accounting file.

use super::{Utmpx, RECORD_BYTES};
use crate::{
    lock::{fcntl_lock_request, Flock, F_OFD_SETLKW, F_RDLCK, F_WRLCK},
    stat::{S_IFDIR, S_IFMT, S_IFREG},
    EACCES, EEXIST, EFBIG, EILSEQ, EINTR, EIO, ENOENT, EPERM, O_CLOEXEC, O_CLOFORK, O_CREAT,
    O_DIRECTORY, O_NOFOLLOW, O_NONBLOCK, O_RDONLY, O_RDWR, SEEK_SET,
};

const DIRECTORY: &[u8] = b"/tmp/.dcpu32-accounting";
const FILE: &[u8] = b"utmpx";
const SAFE_OPEN: u32 = O_CLOEXEC | O_CLOFORK | O_NOFOLLOW | O_NONBLOCK;
// Each slot has a one-byte selector followed by two versions of the record.
// A short overwrite leaves the previous version selected.
const SLOT_BYTES: usize = 1 + 2 * RECORD_BYTES;
pub(crate) const SLOT: i64 = SLOT_BYTES as i64;

struct Descriptor(i32);

impl Drop for Descriptor {
    fn drop(&mut self) {
        let _ = crate::close(self.0);
    }
}

pub(crate) struct Database {
    fd: Descriptor,
    pub(crate) size: i64,
}

impl Database {
    pub(crate) fn open(writing: bool) -> Result<Self, u32> {
        if writing && crate::geteuid()? != 0 {
            return Err(EPERM);
        }
        let directory_flags = O_RDONLY | O_DIRECTORY | SAFE_OPEN;
        let directory = Descriptor(match crate::client::open_internal(DIRECTORY, directory_flags) {
            Err(ENOENT) if writing => {
                match crate::mkdir(DIRECTORY, 0o755) {
                    Ok(()) | Err(EEXIST) => {}
                    Err(errno) => return Err(errno),
                }
                crate::client::open_internal(DIRECTORY, directory_flags)?
            }
            result => result?,
        });
        let stat = crate::fstat(directory.0)?;
        if stat.st_uid != 0 || stat.st_mode & S_IFMT != S_IFDIR || stat.st_mode & 0o022 != 0 {
            return Err(EACCES);
        }
        let access = if writing { O_RDWR | O_CREAT } else { O_RDONLY };
        let fd = Descriptor(crate::client::openat_internal(directory.0, FILE, access | SAFE_OPEN, 0o644)?);
        let stat = crate::fstat(fd.0)?;
        if stat.st_uid != 0 || stat.st_mode & S_IFMT != S_IFREG
            || stat.st_mode & 0o022 != 0 || stat.st_nlink != 1
        {
            return Err(EACCES);
        }
        Self::lock(fd, writing, stat.st_mode)
    }

    pub(super) fn open_path(path: &[u8]) -> Result<Self, u32> {
        let fd = Descriptor(crate::open(path, O_RDONLY | O_CLOEXEC | O_CLOFORK | O_NONBLOCK)?);
        let mode = crate::fstat(fd.0)?.st_mode;
        Self::lock(fd, false, mode)
    }

    fn lock(fd: Descriptor, writing: bool, mode: u32) -> Result<Self, u32> {
        if mode & S_IFMT != S_IFREG {
            return Err(crate::EINVAL);
        }
        let mut lock = Flock {
            l_type: if writing { F_WRLCK } else { F_RDLCK },
            l_whence: SEEK_SET as i16,
            l_start: 0,
            l_len: 0,
            l_pid: 0,
        };
        fcntl_lock_request(fd.0, F_OFD_SETLKW, &mut lock, 0)?;
        let length = crate::fstat(fd.0)?.st_size;
        if length < 0 {
            return Err(EILSEQ);
        }
        let size = length - length % SLOT;
        if writing && size < length {
            crate::ftruncate(fd.0, size)?;
        }
        Ok(Self { fd, size })
    }

    fn read_exact(&self, mut offset: i64, mut output: &mut [u8]) -> Result<(), u32> {
        while !output.is_empty() {
            match crate::pread(self.fd.0, output, offset) {
                Ok(0) => return Err(EIO),
                Ok(count) => {
                    output = &mut output[count..];
                    offset += count as i64;
                }
                Err(EINTR) => continue,
                Err(errno) => return Err(errno),
            }
        }
        Ok(())
    }

    pub(crate) fn read(&self, offset: i64) -> Result<Utmpx, u32> {
        let mut slot = [0; SLOT_BYTES];
        self.read_exact(offset, &mut slot)?;
        let bank = bank_offset(slot[0])?;
        Utmpx::decode(slot[bank..bank + RECORD_BYTES].try_into().unwrap()).ok_or(EILSEQ)
    }

    pub(crate) fn find(&self, start: i64, matches: impl Fn(Utmpx) -> bool) -> Result<Option<(i64, Utmpx)>, u32> {
        let mut offset = start;
        while offset < self.size {
            let record = self.read(offset)?;
            if matches(record) {
                return Ok(Some((offset, record)));
            }
            offset += SLOT;
        }
        Ok(None)
    }

    fn write_exact(&self, mut offset: i64, mut input: &[u8]) -> Result<(), u32> {
        while !input.is_empty() {
            match crate::pwrite(self.fd.0, input, offset) {
                Ok(0) => return Err(EIO),
                Ok(count) => {
                    input = &input[count..];
                    offset += count as i64;
                }
                Err(EINTR) => continue,
                Err(errno) => return Err(errno),
            }
        }
        Ok(())
    }

    pub(crate) fn write(&mut self, offset: i64, record: Utmpx) -> Result<(), u32> {
        let bytes = record.encode();
        if offset == self.size {
            let size = offset.checked_add(SLOT).ok_or(EFBIG)?;
            let mut slot = [0; SLOT_BYTES];
            slot[1..1 + RECORD_BYTES].copy_from_slice(&bytes);
            if let Err(error) = self.write_exact(offset, &slot) {
                let _ = crate::ftruncate(self.fd.0, self.size);
                return Err(error);
            }
            self.size = size;
            return Ok(());
        }

        let mut selector = [0];
        self.read_exact(offset, &mut selector)?;
        selector[0] ^= 1;
        let bank = bank_offset(selector[0])? as i64;
        self.write_exact(offset + bank, &bytes)?;
        self.write_exact(offset, &selector)
    }
}

fn bank_offset(selector: u8) -> Result<usize, u32> {
    match selector {
        0 => Ok(1),
        1 => Ok(1 + RECORD_BYTES),
        _ => Err(EILSEQ),
    }
}
