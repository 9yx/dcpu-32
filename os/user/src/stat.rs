//! Metadata returned by the POSIX service. The wire and DCPU-32 C layouts
//! coincide. Explicit reserved fields keep every byte initialized.
pub const S_IFMT: u32 = 0o170000;
pub const S_IFREG: u32 = 0o100000;
pub const S_IFLNK: u32 = 0o120000;
pub const S_IFDIR: u32 = 0o040000;
pub const S_IFCHR: u32 = 0o020000;
pub const S_IFBLK: u32 = 0o060000;
pub const S_IFSOCK: u32 = 0o140000;
pub const S_IFIFO: u32 = 0o010000;
pub const S_ISUID: u32 = 0o4000;
pub const S_ISGID: u32 = 0o2000;
pub const S_ISVTX: u32 = 0o1000;
pub(crate) const SET_ID: u32 = S_ISUID | S_ISGID;
pub const UTIME_NOW: i32 = (1 << 30) - 1;
pub const UTIME_OMIT: i32 = (1 << 30) - 2;

/// Derive an XSI IPC key from a file's identity and the low byte of `id`.
/// Keys can collide, so an application must still validate IPC objects.
#[cfg(target_arch = "dcpu32")]
pub fn ftok(path: &[u8], id: i32) -> Result<i32, u32> {
    let id = u32::from(id as u8);
    if id == 0 {
        return Err(crate::EINVAL);
    }
    let (device, inode) = crate::client::stat_identity(path)?;
    let mixed = inode ^ (inode >> 24) ^ (inode >> 48) ^ u64::from(device.rotate_left(11));
    let key = (id << 24) | (mixed as u32 & 0x00ff_ffff);
    Ok(if key == u32::MAX { -2 } else { key as i32 })
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Timespec {
    pub tv_sec: i64,
    pub tv_nsec: i32,
    reserved: i32,
}

impl Timespec {
    pub const fn new(seconds: i64, nanoseconds: i32) -> Self {
        Self { tv_sec: seconds, tv_nsec: nanoseconds, reserved: 0 }
    }

    pub(crate) fn seconds(value: i64) -> Self {
        Self {
            tv_sec: value,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeUpdate {
    #[default]
    Omit,
    Now,
    Explicit(Timespec),
}

impl TimeUpdate {
    pub(crate) fn from_timespec(time: Timespec) -> Result<Self, u32> {
        match time.tv_nsec {
            UTIME_NOW => Ok(Self::Now),
            UTIME_OMIT => Ok(Self::Omit),
            0..=999_999_999 => Ok(Self::Explicit(time)),
            _ => Err(crate::EINVAL),
        }
    }

    pub(crate) fn resolve(self, now: Timespec) -> Option<Timespec> {
        match self {
            Self::Omit => None,
            Self::Now => Some(now),
            Self::Explicit(time) => Some(time),
        }
    }
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Stat {
    pub st_dev: u32,
    pub st_mode: u32,
    pub st_ino: u64,
    pub st_nlink: u32,
    pub st_uid: u32,
    pub st_gid: u32,
    pub st_rdev: u32,
    pub st_size: i64,
    pub st_blksize: i32,
    reserved: u32,
    pub st_blocks: i64,
    pub st_atim: Timespec,
    pub st_mtim: Timespec,
    pub st_ctim: Timespec,
}

pub(crate) const STAT_BYTES: usize = 104;
const _: () = {
    assert!(core::mem::size_of::<Timespec>() == 16);
    assert!(core::mem::size_of::<Stat>() == STAT_BYTES);
    assert!(core::mem::offset_of!(Stat, st_ino) == 8);
    assert!(core::mem::offset_of!(Stat, st_size) == 32);
    assert!(core::mem::offset_of!(Stat, st_mtim) == 72);
};

impl Stat {
    /// Metadata for a synthetic filesystem node with one link.
    pub fn device(dev: u32, ino: u64, mode: u32) -> Self {
        Self {
            st_dev: dev,
            st_ino: ino,
            st_mode: mode,
            st_nlink: 1,
            ..Self::default()
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        // All fields, including the reserved words, are initialized. These
        // layouts have no implicit padding.
        unsafe { core::slice::from_raw_parts(core::ptr::from_ref(self).cast(), STAT_BYTES) }
    }
}
