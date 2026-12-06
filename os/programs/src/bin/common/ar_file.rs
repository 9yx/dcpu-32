//! Publish regular archives through the guest POSIX filesystem.
use dcpu32_user::{realpath_allow_missing, PATH_MAX};

use super::{ar_archive::Member, ar_encode, atomic_file};

pub(super) fn publish(path: &[u8], mode: Option<u32>, members: &[Member<'_>]) -> Result<(), &'static [u8]> {
    let data = ar_encode::encode(members)?;
    let mut buffer = [0; PATH_MAX];
    let resolved = realpath_allow_missing(path, &mut buffer)
        .map_err(|_| b"cannot resolve archive path".as_slice())?;
    atomic_file::publish(resolved, mode, &data, b".ar.XXXXXX")
        .map_err(|_| b"cannot publish archive".as_slice())
}
