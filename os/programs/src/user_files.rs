//! Access USER files and directories through the guest's POSIX namespace.
mod directory;

use crate::io::read_bounded_file;
use dcpu32_win_user::resources::{InvalidResource, Resources};

pub use directory::PosixDirectory;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceFileError {
    Posix(u32),
    BufferTooSmall,
    InvalidFormat(InvalidResource),
}

pub fn load_resources<'a>(
    path: &[u8],
    storage: &'a mut [u8],
) -> Result<Resources<'a>, ResourceFileError> {
    let length = read_bounded_file(path, storage)
        .map_err(ResourceFileError::Posix)?
        .ok_or(ResourceFileError::BufferTooSmall)?;
    Resources::parse(&storage[..length]).map_err(ResourceFileError::InvalidFormat)
}
