//! Filesystem statistics shared by the POSIX service and the ILP32 C ABI.

pub const ST_RDONLY: u32 = 1;
pub const ST_NOSUID: u32 = 2;

/// Buffer capacity for the current boot namespace's mount point list.
pub const MOUNT_POINTS_MAX: usize = dcpu32_os_abi::BOOT_MOUNT_PATH_BYTES + b"/\0/tmp\0/dev\0/net\0/proc\0/sys/fs/cgroup\0".len();
const _: () = assert!(MOUNT_POINTS_MAX <= dcpu32_os_abi::IO_BUFFER_MAX);

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(C)]
pub struct StatVfs {
    pub f_bsize: u32,
    pub f_frsize: u32,
    pub f_blocks: u64,
    pub f_bfree: u64,
    pub f_bavail: u64,
    pub f_files: u64,
    pub f_ffree: u64,
    pub f_favail: u64,
    pub f_fsid: u32,
    pub f_flag: u32,
    pub f_namemax: u32,
    pub(crate) reserved: u32,
}

pub(crate) const BYTES: usize = 72;
const _: () = assert!(core::mem::size_of::<StatVfs>() == BYTES);

impl StatVfs {
    pub(crate) fn bytes(&self) -> &[u8] {
        // The C layout contains only initialized fields and has no padding.
        unsafe { core::slice::from_raw_parts(core::ptr::from_ref(self).cast(), BYTES) }
    }
}
