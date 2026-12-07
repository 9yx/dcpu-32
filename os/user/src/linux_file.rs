//! Linux file metadata and descriptor-to-descriptor transfer interfaces.
use crate::stat::{Stat, Timespec};

pub const STATX_BASIC_STATS: u32 = 0x7ff;
pub const STATX_BTIME: u32 = 0x800;
pub const STATX_MNT_ID: u32 = 0x1000;
pub const STATX_MNT_ID_UNIQUE: u32 = 0x4000;
pub const AT_EMPTY_PATH: u32 = 0x1000;
pub const CLOSE_RANGE_UNSHARE: u32 = 2;
pub const CLOSE_RANGE_CLOEXEC: u32 = 4;
pub const SPLICE_F_NONBLOCK: u32 = 2;
pub(crate) const SENDFILE: u32 = 16;

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub struct Statx {
    pub stx_mask: u32,
    pub stx_blksize: u32,
    pub stx_attributes: u64,
    pub stx_nlink: u32,
    pub stx_uid: u32,
    pub stx_gid: u32,
    pub stx_mode: u16,
    spare0: u16,
    pub stx_ino: u64,
    pub stx_size: u64,
    pub stx_blocks: u64,
    pub stx_attributes_mask: u64,
    pub stx_atime: Timespec,
    pub stx_btime: Timespec,
    pub stx_ctime: Timespec,
    pub stx_mtime: Timespec,
    pub stx_rdev_major: u32,
    pub stx_rdev_minor: u32,
    pub stx_dev_major: u32,
    pub stx_dev_minor: u32,
    pub stx_mnt_id: u64,
    pub stx_dio_mem_align: u32,
    pub stx_dio_offset_align: u32,
    pub stx_subvol: u64,
    pub stx_atomic_write_unit_min: u32,
    pub stx_atomic_write_unit_max: u32,
    pub stx_atomic_write_segments_max: u32,
    pub stx_dio_read_offset_align: u32,
    pub stx_atomic_write_unit_max_opt: u32,
    spare1: u32,
    spare: [u64; 8],
}
const _: () = assert!(size_of::<Statx>() == 256);

impl Statx {
    pub(crate) fn bytes(&self) -> &[u8] {
        // The fixed ABI structure has explicit padding initialized by Default.
        unsafe { core::slice::from_raw_parts(core::ptr::from_ref(self).cast(), size_of::<Self>()) }
    }
}

impl From<Stat> for Statx {
    fn from(s: Stat) -> Self {
        let major = |d: u32| d >> 16;
        let minor = |d: u32| d & 0xffff;
        Self {
            stx_mask: STATX_BASIC_STATS,
            stx_blksize: s.st_blksize as u32,
            stx_nlink: s.st_nlink,
            stx_uid: s.st_uid,
            stx_gid: s.st_gid,
            stx_mode: s.st_mode as u16,
            stx_ino: s.st_ino,
            stx_size: s.st_size as u64,
            stx_blocks: s.st_blocks as u64,
            stx_atime: s.st_atim,
            stx_ctime: s.st_ctim,
            stx_mtime: s.st_mtim,
            stx_rdev_major: major(s.st_rdev),
            stx_rdev_minor: minor(s.st_rdev),
            stx_dev_major: major(s.st_dev),
            stx_dev_minor: minor(s.st_dev),
            ..Self::default()
        }
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn statx(dirfd: i32, path: &[u8], flags: u32, mask: u32) -> Result<Statx, u32> {
    let nofollow = crate::AT_SYMLINK_NOFOLLOW;
    let sync = 0x6000;
    if flags & !(nofollow | 0x800 | AT_EMPTY_PATH | sync) != 0
        || flags & sync == sync
        || mask >> 31 != 0
    {
        return Err(crate::EINVAL);
    }
    let (op, fd) = if path.is_empty() && flags & AT_EMPTY_PATH == 0 {
        return Err(crate::ENOENT);
    } else if path.is_empty() && dirfd != crate::AT_FDCWD {
        (crate::protocol::FSTAT, dirfd)
    } else {
        crate::client::stage_inspection_path(if path.is_empty() { b"." } else { path })?;
        (crate::protocol::FSTATAT_FETCH, dirfd)
    };
    let options = (flags & nofollow) | (mask & (STATX_BTIME | STATX_MNT_ID_UNIQUE));
    let mut result = Statx::default();
    unsafe {
        crate::transport::call_buffer(op | (options << 16), fd, core::ptr::from_mut(&mut result).cast(), size_of::<Statx>())?;
    }
    Ok(result)
}

#[cfg(target_arch = "dcpu32")]
pub fn close_range(first: u32, last: u32, flags: u32) -> Result<(), u32> {
    crate::transport::call_words([crate::protocol::CLOSE_RANGE, first, last, flags]).map(|_| ())
}

#[cfg(target_arch = "dcpu32")]
pub fn sendfile(out: i32, input: i32, offset: Option<&mut i64>, size: usize) -> Result<usize, u32> {
    transfer(input, offset, out, None, size, SENDFILE)
}

#[cfg(target_arch = "dcpu32")]
pub fn splice(
    input: i32,
    offset: Option<&mut i64>,
    out: i32,
    out_offset: Option<&mut i64>,
    size: usize,
    flags: u32,
) -> Result<usize, u32> {
    if flags & !15 != 0 {
        return Err(crate::EINVAL);
    }
    transfer(input, offset, out, out_offset, size, flags)
}

#[cfg(target_arch = "dcpu32")]
fn transfer(
    input: i32,
    offset: Option<&mut i64>,
    out: i32,
    out_offset: Option<&mut i64>,
    size: usize,
    flags: u32,
) -> Result<usize, u32> {
    use crate::protocol::FILE_TRANSFER;
    let mut wire = [0; 32];
    wire[0..4].copy_from_slice(&input.to_le_bytes());
    wire[4..8].copy_from_slice(&out.to_le_bytes());
    wire[8..12].copy_from_slice(&(size.min(0x7ffff000) as u32).to_le_bytes());
    let presence = (u32::from(offset.is_some()) << 8) | (u32::from(out_offset.is_some()) << 9);
    wire[12..16].copy_from_slice(&(flags | presence).to_le_bytes());
    for (field, value) in [(16, offset.as_deref()), (24, out_offset.as_deref())] {
        if let Some(position) = value {
            wire[field..field + 8].copy_from_slice(&position.to_le_bytes());
        }
    }
    let n = crate::transport::call_read_buffer(FILE_TRANSFER, 0, &wire)?;
    if let Some(pos) = offset {
        *pos += n as i64;
    }
    if let Some(pos) = out_offset {
        *pos += n as i64;
    }
    Ok(n)
}
