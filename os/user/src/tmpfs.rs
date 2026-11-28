//! Volatile regular files mounted under /tmp. The service owns the metadata,
//! and its entry point supplies the bounded RAM backing.
use crate::{
    dirent::{DirEntry, DIRENT_BYTES, DT_DIR, DT_REG},
    stat::{Stat, S_IFDIR, S_IFREG},
    EFBIG, ENOENT, ENOSPC,
};

const FILES: usize = 16;
const _: () = assert!(FILES <= u32::BITS as usize);
const FILE_BYTES: usize = 64 * 1024;
pub const TMPFS_BYTES: usize = FILES * FILE_BYTES;
const NAME_BYTES: usize = 255;
const DEVICE: u32 = 4;

#[derive(Clone, Copy)]
struct File {
    allocated: bool,
    name: [u8; NAME_BYTES],
    name_len: usize,
    mode: u32,
    size: usize,
}

impl File {
    const EMPTY: Self = Self { allocated: false, name: [0; NAME_BYTES], name_len: 0, mode: 0, size: 0 };
}

pub(crate) struct TmpFs<'a> {
    files: [File; FILES],
    ram: &'a mut [u8],
}

impl<'a> TmpFs<'a> {
    pub(crate) const fn new(ram: &'a mut [u8]) -> Self {
        Self { files: [File::EMPTY; FILES], ram }
    }

    pub(crate) fn find(&self, name: &[u8]) -> Result<usize, u32> {
        self.files.iter().position(|file| file.name_len != 0 && file.name[..file.name_len] == *name)
            .ok_or(ENOENT)
    }

    pub(crate) fn create(&mut self, name: &[u8], mode: u32, live: impl FnOnce() -> u32) -> Result<usize, u32> {
        if name.is_empty() || name.len() > NAME_BYTES {
            return Err(crate::ENAMETOOLONG);
        }
        let slots = &self.files[..FILES.min(self.ram.len() / FILE_BYTES)];
        let index = slots.iter().position(|entry| !entry.allocated).or_else(|| {
            let unlinked = slots.iter().enumerate().filter(|(_, file)| file.name_len == 0)
                .fold(0, |mask, (index, _)| mask | (1u32 << index));
            if unlinked == 0 {
                return None;
            }
            let reusable = unlinked & !live();
            (reusable != 0).then(|| reusable.trailing_zeros() as usize)
        }).ok_or(ENOSPC)?;
        let file = &mut self.files[index];
        *file = File::EMPTY;
        file.allocated = true;
        file.name[..name.len()].copy_from_slice(name);
        file.name_len = name.len();
        file.mode = mode & 0o777;
        Ok(index)
    }

    pub(crate) fn root_stat() -> Stat {
        Stat::device(DEVICE, 1, S_IFDIR | 0o777)
    }

    pub(crate) fn stat(&self, index: usize) -> Stat {
        let file = &self.files[index];
        let mut stat = Stat::device(DEVICE, index as u64 + 2, S_IFREG | file.mode);
        stat.st_nlink = u32::from(file.name_len != 0);
        stat.st_size = file.size as i64;
        stat.st_blocks = file.size.div_ceil(512) as i64;
        stat.st_blksize = 4096;
        stat
    }

    pub(crate) fn unlink(&mut self, index: usize) {
        self.files[index].name_len = 0;
    }

    pub(crate) fn resize(&mut self, index: usize, length: u64) -> Result<(), u32> {
        if length > FILE_BYTES as u64 {
            return Err(EFBIG);
        }
        let length = length as usize;
        let file = &mut self.files[index];
        let base = index * FILE_BYTES;
        self.ram[base + file.size.min(length)..base + length].fill(0);
        file.size = length;
        Ok(())
    }

    pub(crate) fn read(&self, index: usize, offset: u64, output: &mut [u8]) -> usize {
        let end = self.files[index].size;
        let start = offset.min(end as u64) as usize;
        let count = output.len().min(end - start);
        let base = index * FILE_BYTES;
        output[..count].copy_from_slice(&self.ram[base + start..base + start + count]);
        count
    }

    pub(crate) fn write(
        &mut self, index: usize, offset: u64, bytes: &[u8], append: bool,
    ) -> Result<(usize, u64), u32> {
        if bytes.is_empty() {
            return Ok((0, offset));
        }
        let file = &mut self.files[index];
        let start = if append { file.size as u64 } else { offset };
        if start >= FILE_BYTES as u64 {
            return Err(EFBIG);
        }
        let start = start as usize;
        let count = bytes.len().min(FILE_BYTES - start);
        let end = start + count;
        let base = index * FILE_BYTES;
        self.ram[base + file.size.min(start)..base + start].fill(0);
        self.ram[base + start..base + end].copy_from_slice(&bytes[..count]);
        file.size = file.size.max(end);
        Ok((count, end as u64))
    }

    pub(crate) fn read_dir(&self, mut cursor: u64, output: &mut [u8], parent_inode: u64) -> Result<(usize, u64), u32> {
        let end = FILES as u64 + 2;
        if cursor > end {
            return Err(ENOENT);
        }
        let mut written = 0;
        while cursor < end && output.len() - written >= DIRENT_BYTES {
            let (inode, kind, name): (_, _, &[u8]) = match cursor {
                0 => (Self::root_stat().st_ino, DT_DIR, b"."),
                1 => (parent_inode, DT_DIR, b".."),
                index => {
                    let file = &self.files[index as usize - 2];
                    if file.name_len == 0 {
                        cursor += 1;
                        continue;
                    }
                    (index, DT_REG, &file.name[..file.name_len])
                }
            };
            DirEntry::encode(&mut output[written..written + DIRENT_BYTES], inode, kind, name);
            written += DIRENT_BYTES;
            cursor += 1;
        }
        Ok((written, cursor))
    }
}
