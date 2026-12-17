//! Path and descriptor limits exposed by the POSIX service.
use crate::{EINVAL, PATH_MAX, PIPE_BUF};
use dcpu32_os_abi::{vm::PAGE_SIZE, IO_BUFFER_MAX};

// Guest selectors shared with <unistd.h>.
pub const PC_NAME_MAX: i32 = 1;
pub const PC_PATH_MAX: i32 = 2;
pub const PC_PIPE_BUF: i32 = 3;
pub const PC_MAX_CANON: i32 = 4;
pub const PC_MAX_INPUT: i32 = 5;
pub const PC_VDISABLE: i32 = 6;
pub const PC_CHOWN_RESTRICTED: i32 = 7;
pub const PC_NO_TRUNC: i32 = 8;
pub const PC_2_SYMLINKS: i32 = 9;
pub const PC_ASYNC_IO: i32 = 10;
pub const PC_LINK_MAX: i32 = 11;
pub const PC_SYMLINK_MAX: i32 = 12;
pub const PC_FILESIZEBITS: i32 = 13;
pub const PC_TIMESTAMP_RESOLUTION: i32 = 14;
pub const PC_SYNC_IO: i32 = 15;
pub const PC_FALLOC: i32 = 16;
pub const PC_TEXTDOMAIN_MAX: i32 = 17;
pub const PC_ALLOC_SIZE_MIN: i32 = 18;
pub const PC_REC_INCR_XFER_SIZE: i32 = 19;
pub const PC_REC_MAX_XFER_SIZE: i32 = 20;
pub const PC_REC_MIN_XFER_SIZE: i32 = 21;
pub const PC_REC_XFER_ALIGN: i32 = 22;
pub const PC_PRIO_IO: i32 = 23;

pub(crate) const PATH_CONF_UNAVAILABLE: u32 = u32::MAX;

pub(crate) fn validate_path_variable(name: i32) -> Result<(), u32> {
    if (PC_NAME_MAX..=PC_PRIO_IO).contains(&name) { Ok(()) } else { Err(EINVAL) }
}

#[derive(Clone, Copy)]
pub enum VolumeLimit {
    NameBytes,
    Links,
    CreateSymlinks,
    SymlinkBytes,
    FileSizeBits,
    TimestampResolution,
    AllocationBytes,
}

pub(crate) fn signed_file_size_bits(size: u64) -> u32 {
    u64::BITS - size.min(i64::MAX as u64).leading_zeros() + 1
}

#[derive(Clone, Copy)]
pub(crate) enum PathObject {
    Directory,
    Fifo,
    Terminal,
    Regular,
    Other,
}

pub(crate) fn path_value(
    name: i32, object: PathObject, volume: impl FnOnce(VolumeLimit) -> Result<u32, u32>,
) -> Result<u32, u32> {
    use PathObject::*;
    match (name, object) {
        (PC_NAME_MAX, Directory) => volume(VolumeLimit::NameBytes),
        (PC_TEXTDOMAIN_MAX, Directory) => volume(VolumeLimit::NameBytes)
            .map(|bytes| bytes.saturating_sub(crate::message_catalog::mo::FILE_SUFFIX.len() as u32)),
        (PC_LINK_MAX, Directory | Fifo | Regular | Other) => volume(VolumeLimit::Links),
        (PC_2_SYMLINKS, Directory) => volume(VolumeLimit::CreateSymlinks),
        (PC_SYMLINK_MAX, Directory) => volume(VolumeLimit::SymlinkBytes),
        (PC_FILESIZEBITS, Directory | Regular | Other) => volume(VolumeLimit::FileSizeBits),
        (PC_TIMESTAMP_RESOLUTION, Directory | Fifo | Regular | Other) => volume(VolumeLimit::TimestampResolution),
        (PC_ALLOC_SIZE_MIN, Regular) => volume(VolumeLimit::AllocationBytes),
        (PC_REC_INCR_XFER_SIZE | PC_REC_MIN_XFER_SIZE | PC_REC_MAX_XFER_SIZE, Regular) => {
            let capacity = IO_BUFFER_MAX as u32;
            let unit = volume(VolumeLimit::AllocationBytes)?.clamp(1, capacity);
            Ok(if name == PC_REC_MAX_XFER_SIZE { capacity - capacity % unit } else { unit })
        }
        (PC_REC_XFER_ALIGN, Regular) => Ok(PAGE_SIZE),
        (PC_PATH_MAX, Directory) => Ok(PATH_MAX as u32),
        (PC_PIPE_BUF, Directory | Fifo) => Ok(PIPE_BUF as u32),
        (PC_MAX_CANON, Terminal) => Ok(crate::terminal::MAX_CANON as u32),
        (PC_MAX_INPUT, Terminal) => Ok(crate::terminal::INPUT_BYTES as u32),
        (PC_VDISABLE, Terminal) => Ok(0),
        (PC_NO_TRUNC, Directory) => Ok(1),
        (PC_CHOWN_RESTRICTED, _) => Ok(1),
        (PC_ASYNC_IO | PC_SYNC_IO | PC_FALLOC | PC_PRIO_IO, _) => Ok(PATH_CONF_UNAVAILABLE),
        _ => Err(EINVAL),
    }
}

/// Query a limit in the caller's pathname namespace.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn pathconf(path: &[u8], name: i32) -> Result<Option<i32>, u32> {
    validate_path_variable(name)?;
    crate::client::stage_inspection_path(path)?;
    read(crate::protocol::PATHCONF_FETCH, 0, name)
}

/// Query the object held by an open descriptor, including a pipe or terminal.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn fpathconf(fd: i32, name: i32) -> Result<Option<i32>, u32> {
    validate_path_variable(name)?;
    read(crate::protocol::FPATHCONF, fd, name)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn read(op: u32, fd: i32, name: i32) -> Result<Option<i32>, u32> {
    match crate::posix_ipc::call([op, fd as u32, name as u32, 0])? {
        PATH_CONF_UNAVAILABLE => Ok(None),
        value => i32::try_from(value).map(Some).map_err(|_| crate::EOVERFLOW),
    }
}
