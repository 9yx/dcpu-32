//! Linux anonymous-file policy shared by the POSIX broker and tmpfs.
pub const MFD_CLOEXEC: u32 = 1;
pub const MFD_ALLOW_SEALING: u32 = 2;
pub const MFD_NOEXEC_SEAL: u32 = 8;
pub const MFD_EXEC: u32 = 16;
pub const F_ADD_SEALS: u32 = 1033;
pub const F_GET_SEALS: u32 = 1034;
pub const F_SEAL_SEAL: u32 = 1;
pub const F_SEAL_SHRINK: u32 = 2;
pub const F_SEAL_GROW: u32 = 4;
pub const F_SEAL_WRITE: u32 = 8;
pub const F_SEAL_FUTURE_WRITE: u32 = 16;
pub const F_SEAL_EXEC: u32 = 32;
pub(crate) const WRITE_SEALS: u32 = F_SEAL_WRITE | F_SEAL_FUTURE_WRITE;
pub(crate) const NAME_MAX: usize = 249;
pub(crate) const INIT: u32 = 1;

pub(crate) fn validate_flags(flags: u32) -> Result<(), u32> {
    if flags & !(MFD_CLOEXEC | MFD_ALLOW_SEALING | MFD_EXEC | MFD_NOEXEC_SEAL) != 0
        || flags & (MFD_EXEC | MFD_NOEXEC_SEAL) == (MFD_EXEC | MFD_NOEXEC_SEAL)
    {
        return Err(crate::EINVAL);
    }
    Ok(())
}

pub(crate) fn merged(current: u32, mut add: u32, executable: bool) -> Result<u32, u32> {
    if add & !63 != 0 {
        return Err(crate::EINVAL);
    }
    if current & F_SEAL_SEAL != 0 {
        return Err(crate::EPERM);
    }
    if add & F_SEAL_EXEC != 0 && executable {
        add |= F_SEAL_GROW | F_SEAL_SHRINK | WRITE_SEALS;
    }
    Ok(current | add)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn memfd_create(name: &[u8], flags: u32) -> Result<i32, u32> {
    validate_flags(flags)?;
    if name.len() > NAME_MAX || name.contains(&0) {
        return Err(crate::EINVAL);
    }
    // A one-byte terminator also grants a valid nonempty request for an empty name.
    let mut buffer = [0; NAME_MAX + 1];
    buffer[..name.len()].copy_from_slice(name);
    crate::transport::call_read_buffer(
        crate::protocol::MEMFD_CREATE,
        flags,
        &buffer[..name.len() + 1],
    )
    .map(|fd| fd as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        credentials::FileAccess,
        stat::Timespec,
        tmpfs::{TmpFs, TmpPins, FILE_BYTES},
        EPERM,
    };

    #[test]
    fn growth_past_a_tmpfs_slot_keeps_holes_zero_and_obeys_seals() {
        let mut bytes = [0; FILE_BYTES];
        let mut tmp = TmpFs::new(&mut bytes);
        let node = tmp.create_unnamed(FileAccess::root(0o600), || TmpPins::EMPTY).unwrap();
        tmp.file_seals(node, INIT, MFD_ALLOW_SEALING).unwrap();
        let boundary = FILE_BYTES as u64;
        assert_eq!(tmp.write(node, boundary - 2, b"abcd", false), Ok((4, boundary + 2)));
        let mut out = [0xff; 8];
        assert_eq!(tmp.read(node, boundary - 6, &mut out), Ok(8));
        assert_eq!(&out, b"\0\0\0\0abcd");
        tmp.resize(node, boundary - 1, Timespec::default()).unwrap();
        tmp.allocate(node, boundary + 2).unwrap();
        tmp.read(node, boundary - 6, &mut out).unwrap();
        assert_eq!(&out, b"\0\0\0\0a\0\0\0");
        tmp.file_seals(node, F_ADD_SEALS, F_SEAL_GROW).unwrap();
        assert_eq!(tmp.write(node, boundary + 2, b"x", false), Err(EPERM));
        assert!(tmp.release_memfd(node));
    }

    #[test]
    fn growth_and_exec_seals_apply_at_the_storage_inode() {
        let mut bytes = [0; FILE_BYTES];
        let mut tmp = TmpFs::new(&mut bytes);
        let node = tmp.create_unnamed(FileAccess::root(0o600), || TmpPins::EMPTY).unwrap();
        let now = Timespec::default();
        tmp.file_seals(node, INIT, MFD_ALLOW_SEALING).unwrap();
        tmp.resize(node, 4, now).unwrap();
        tmp.file_seals(node, F_ADD_SEALS, F_SEAL_GROW).unwrap();
        assert_eq!(tmp.write(node, 1, b"abc", false), Ok((3, 4)));
        assert_eq!(tmp.write(node, 0, b"x", true), Err(EPERM));
        assert_eq!(tmp.allocate(node, 5), Err(EPERM));
        tmp.resize(node, 2, now).unwrap();
        let all_write = F_SEAL_SHRINK | F_SEAL_GROW | WRITE_SEALS | F_SEAL_EXEC;
        assert_eq!(
            tmp.file_seals(node, F_ADD_SEALS, F_SEAL_EXEC),
            Ok(all_write)
        );
        assert_eq!(tmp.resize(node, 0, now), Err(EPERM));
        assert_eq!(tmp.check_chmod(node, 0o600), Err(EPERM));
        assert_eq!(tmp.write(node, 0, b"a", false), Err(EPERM));
        let next = tmp.create_unnamed(FileAccess::root(0o600), || TmpPins::EMPTY).unwrap();
        assert_eq!(next, node);
        assert_eq!(tmp.file_seals(next, F_GET_SEALS, 0), Err(crate::EINVAL));
        assert_eq!(tmp.write(next, 0, b"b", false), Ok((1, 1)));
    }
}
