//! Directory entries shared by the POSIX service and its Rust and C clients.

pub const DT_UNKNOWN: u8 = 0;
pub const DT_FIFO: u8 = 1;
pub const DT_CHR: u8 = 2;
pub const DT_DIR: u8 = 4;
pub const DT_BLK: u8 = 6;
pub const DT_REG: u8 = 8;
pub const DT_LNK: u8 = 10;
pub const DT_SOCK: u8 = 12;
pub const DT_FORCE_TYPE: u32 = 1;
pub const NAME_MAX: usize = 3 * 255;
const NAME_BYTES: usize = (NAME_MAX + 1).next_multiple_of(8);

/// Get the current directory cookie, or resume at a saved cookie.
/// A cookie returned after reading a directory is opaque and can use all 64 bits.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn directory_position(fd: i32, cookie: Option<u64>) -> Result<u64, u32> {
    crate::client::directory_position(fd, cookie)
}

#[derive(Clone, Copy)]
#[repr(C)]
pub struct DirEntry {
    pub d_ino: u64,
    pub d_reclen: u16,
    pub d_type: u8,
    reserved: [u8; 5],
    pub d_name: [u8; NAME_BYTES],
}

pub(crate) const LEGACY_DIRENT_BYTES: usize = 272;
pub(crate) const DIRENT_BYTES: usize = 16 + NAME_BYTES;
const _: () = {
    assert!(core::mem::size_of::<DirEntry>() == DIRENT_BYTES);
    assert!(core::mem::offset_of!(DirEntry, d_name) == 16);
};

impl DirEntry {
    pub const EMPTY: Self = Self {
        d_ino: 0,
        d_reclen: 0,
        d_type: DT_UNKNOWN,
        reserved: [0; 5],
        d_name: [0; NAME_BYTES],
    };

    /// Filename bytes up to the terminating NUL. They need not be UTF-8.
    pub fn name(&self) -> &[u8] {
        let end = self
            .d_name
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.d_name.len());
        &self.d_name[..end]
    }

    pub(crate) fn encode(output: &mut [u8], ino: u64, kind: u8, name: &[u8]) {
        output.fill(0);
        output[..8].copy_from_slice(&ino.to_le_bytes());
        output[8..10].copy_from_slice(&(DIRENT_BYTES as u16).to_le_bytes());
        output[10] = kind;
        output[16..16 + name.len()].copy_from_slice(name);
    }
}
