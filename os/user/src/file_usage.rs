//! A snapshot of POSIX processes using a file in the guest namespace.

pub const OPEN: u32 = 1;
pub const CURRENT_DIRECTORY: u32 = 2;
pub const ROOT_DIRECTORY: u32 = 4;
pub(crate) const RECORD_BYTES: usize = 12;
pub(crate) const FILESYSTEM: u32 = 1 << 16;
const _: () = assert!(dcpu32_os_abi::MAX_TASKS * RECORD_BYTES <= crate::PATH_MAX);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct User {
    pub pid: u32,
    pub uid: u32,
    pub usage: u32,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn snapshot(path: &[u8], filesystem: bool) -> Result<Snapshot, u32> {
    use crate::{EINVAL, EIO, ENAMETOOLONG, PATH_MAX, protocol::FILE_USAGE, transport::call_exchange_buffer};

    if path.is_empty() || path.contains(&0) {
        return Err(EINVAL);
    }
    let mut buffer = [0; PATH_MAX];
    if path.len() >= PATH_MAX {
        return Err(ENAMETOOLONG);
    }
    buffer[..path.len()].copy_from_slice(path);
    let flags = if filesystem { FILESYSTEM } else { 0 };
    let length = call_exchange_buffer(FILE_USAGE | flags, &mut buffer, path.len())?;
    if length > dcpu32_os_abi::MAX_TASKS * RECORD_BYTES || length % RECORD_BYTES != 0 {
        return Err(EIO);
    }
    Ok(Snapshot { buffer, length })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub struct Snapshot {
    buffer: [u8; crate::PATH_MAX],
    length: usize,
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
impl Snapshot {
    pub fn users(&self) -> impl Iterator<Item = User> + '_ {
        self.buffer[..self.length].chunks_exact(RECORD_BYTES).map(|record| {
            let field = |start: usize| u32::from_le_bytes(record[start..start + 4].try_into().unwrap());
            User { pid: field(0), uid: field(4), usage: field(8) }
        })
    }
}
