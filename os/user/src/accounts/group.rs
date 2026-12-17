//! Complete group records backed by caller-owned byte storage.
use core::{ffi::CStr, mem::MaybeUninit, slice};

use super::{scan, Capture, Key, GROUP_LAST};
use crate::EIO;

/// One local group. The strings and member list borrow the supplied buffer.
#[derive(Debug, PartialEq, Eq)]
pub struct Group<'a> {
    pub name: &'a CStr,
    pub password: &'a CStr,
    pub gid: u32,
    members: &'a [u8],
}

impl<'a> Group<'a> {
    pub fn members(&self) -> impl Iterator<Item = &'a CStr> {
        self.members.split_inclusive(|&byte| byte == 0).filter_map(|field| {
            CStr::from_bytes_with_nul(field).ok()
        })
    }
}

/// Look up a group by name in the guest namespace.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getgrnam<'a>(name: &[u8], buffer: &'a mut [u8]) -> Result<Option<Group<'a>>, u32> {
    lookup_group(Key::Login(name), super::uninit_bytes(buffer)).map(|found| found.map(|(group, _)| group))
}

/// Look up a group by GID in the guest namespace.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getgrgid(gid: u32, buffer: &mut [u8]) -> Result<Option<Group<'_>>, u32> {
    lookup_group(Key::Id(gid), super::uninit_bytes(buffer)).map(|found| found.map(|(group, _)| group))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn lookup_group<'a>(
    key: Key<'_>, output: &'a mut [MaybeUninit<u8>],
) -> Result<Option<(Group<'a>, &'a mut [MaybeUninit<u8>])>, u32> {
    super::search_database(super::GROUP, |fd| {
        scan_group(key, output, |buffer| super::read_block(fd, buffer))
            .map(|entry| entry.map(|(group, tail, _)| (group, tail)))
    })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn group_at(
    fd: i32, offset: i64, output: &mut [MaybeUninit<u8>],
) -> Result<Option<(Group<'_>, &mut [MaybeUninit<u8>], i64)>, u32> {
    scan_group(Key::First, output, super::database::read_at(fd, offset))
}

pub(super) fn scan_group<'a>(
    key: Key<'_>, output: &'a mut [MaybeUninit<u8>],
    read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<Option<(Group<'a>, &'a mut [MaybeUninit<u8>], i64)>, u32> {
    let Some(entry) = scan(key, GROUP_LAST, Capture::Group { in_member: false }, output, read)? else {
        return Ok(None);
    };
    let (strings, tail) = output.split_at_mut(entry.length);
    // The scan initialized every byte in the packed record.
    let bytes = unsafe { slice::from_raw_parts(strings.as_ptr().cast(), strings.len()) };
    let name = CStr::from_bytes_until_nul(bytes).map_err(|_| EIO)?;
    let rest = &bytes[name.to_bytes_with_nul().len()..];
    let password = CStr::from_bytes_until_nul(rest).map_err(|_| EIO)?;
    let members = &rest[password.to_bytes_with_nul().len()..];
    Ok(Some((Group { name, password, gid: entry.id.ok_or(EIO)?, members }, tail, entry.consumed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ERANGE;

    fn one_byte_at_a_time(mut bytes: &[u8]) -> impl FnMut(&mut [u8]) -> Result<usize, u32> + '_ {
        move |output| match bytes.split_first() {
            Some((&byte, rest)) => {
                bytes = rest;
                output[0] = byte;
                Ok(1)
            }
            None => Ok(0),
        }
    }

    #[test]
    fn group_records_skip_bad_ids_and_store_only_nonempty_members_of_the_match() {
        let fixture = b"oversized:x:42:aaaaaaaaaaaaaaaaaaaaaaaaaaaa\n\
                        staff:x:4294967296:invalid\nstaff:x:18:,alice,,bob,\nempty::21:";
        let mut output = [MaybeUninit::uninit(); 18];
        let read = || one_byte_at_a_time(fixture);
        assert!(matches!(scan_group(Key::Login(b"staff"), &mut output[..17], read()), Err(ERANGE)));
        let (group, tail, _) = scan_group(Key::Id(18), &mut output, read()).unwrap().unwrap();
        assert_eq!((group.name, group.password, group.gid), (c"staff", c"x", 18));
        assert!(group.members().eq([c"alice", c"bob"]));
        assert!(tail.is_empty());
        let (group, tail, _) = scan_group(Key::Login(b"empty"), &mut output, read()).unwrap().unwrap();
        assert!(group.members().next().is_none());
        assert_eq!(tail.len(), 11);
        assert!(scan_group(Key::Id(99), &mut [], read()).unwrap().is_none());
    }
}
