//! POSIX file adapter for make archive member targets.
#[path = "../common/ar_archive.rs"]
#[allow(dead_code)]
mod ar_archive;
#[path = "../common/ar_encode.rs"]
mod ar_encode;
#[path = "../common/ar_file.rs"]
mod ar_file;
#[path = "../common/atomic_file.rs"]
mod atomic_file;
#[path = "../common/elf32.rs"]
#[allow(dead_code)]
mod elf32;
#[path = "../common/object_file.rs"]
mod object_file;

use alloc::format;
use dcpu32_user::{close, fstat, open, pread, pwrite, time::{clock_gettime, CLOCK_REALTIME}, EINTR, ENOENT, O_RDONLY, O_RDWR};

use ar_archive::{MemberHeader, MTIME_LENGTH};
use super::build::Timestamp;

pub(super) fn modified(path: &[u8], name: &[u8]) -> Result<Option<Timestamp>, ()> {
    with_member(path, name, O_RDONLY, |_, member| Ok((member.metadata.mtime, 0)))
}

pub(super) fn touch(path: &[u8], name: &[u8]) -> Result<(), ()> {
    with_member(path, name, O_RDWR, |fd, member| {
        let now = clock_gettime(CLOCK_REALTIME).map_err(|_| ())?;
        let seconds = format!("{}", now.tv_sec);
        let mut field = [b' '; MTIME_LENGTH];
        field.get_mut(..seconds.len()).ok_or(())?.copy_from_slice(seconds.as_bytes());
        let offset = i64::try_from(member.mtime_offset).map_err(|_| ())?;
        let mut written = 0;
        while written < field.len() {
            match pwrite(fd, &field[written..], offset + written as i64) {
                Ok(0) => return Err(()),
                Ok(count) => written += count,
                Err(EINTR) => (),
                Err(_) => return Err(()),
            }
        }
        Ok(())
    })?.ok_or(())
}

pub(super) fn remove_changed(path: &[u8], name: &[u8], original: Option<Timestamp>) -> Result<bool, &'static [u8]> {
    let (source, info) = match object_file::load(path) {
        Ok(file) => file,
        Err(ENOENT) => return Ok(false),
        Err(_) => return Err(b"cannot read archive for interrupted target"),
    };
    let mut members = ar_archive::decode(&source).ok_or(b"invalid archive for interrupted target".as_slice())?;
    let Some(index) = members.iter().position(|member| member.name == name) else { return Ok(false); };
    if original == Some((members[index].metadata.mtime, 0)) { return Ok(false); }
    members.remove(index);
    ar_file::publish(path, Some(info.st_mode & 0o777), &members)?;
    Ok(true)
}

fn with_member<T>(
    path: &[u8], name: &[u8], access: u32,
    operation: impl FnOnce(i32, MemberHeader) -> Result<T, ()>,
) -> Result<Option<T>, ()> {
    let fd = match open(path, access) {
        Ok(fd) => fd,
        Err(ENOENT) => return Ok(None),
        Err(_) => return Err(()),
    };
    let result = lookup(fd, name).and_then(|member| member.map(|member| operation(fd, member)).transpose());
    let closed = close(fd).map_err(|_| ());
    result.and_then(|result| closed.map(|()| result))
}

fn lookup(fd: i32, name: &[u8]) -> Result<Option<MemberHeader>, ()> {
    let end = u64::try_from(fstat(fd).map_err(|_| ())?.st_size).map_err(|_| ())?;
    let mut found = None;
    ar_archive::walk(end, |offset, output| {
        let mut offset = i64::try_from(offset).ok()?;
        let mut remaining = output;
        while !remaining.is_empty() {
            match pread(fd, remaining, offset) {
                Ok(0) => return None,
                Ok(count) => {
                    offset += count as i64;
                    remaining = remaining.get_mut(count..)?;
                }
                Err(EINTR) => (),
                Err(_) => return None,
            }
        }
        Some(())
    }, |header| {
        if header.name == name {
            found = Some(header);
            false
        } else {
            true
        }
    }).ok_or(())?;
    Ok(found)
}
