//! Shared PM print queue policy. Callers supply the publication adapter.
use super::{
    alloc::{format, vec::Vec},
    files,
};
use dcpu32_gpi::metafile::Metafile;
use dcpu32_user::{
    close, fchdir, fstat, geteuid, mkdir, open,
    stat::{S_IFDIR, S_IFMT},
    EACCES, EEXIST, EINVAL, O_CLOEXEC, O_DIRECTORY, O_NOFOLLOW, O_RDONLY,
};

pub fn enter(first: Option<&[u8]>) -> Result<(), u32> {
    let uid = geteuid()?;
    let path = format!("/tmp/pm-print-{uid}");
    let path = first.unwrap_or(path.as_bytes());
    if let Err(error) = mkdir(path, 0o700) {
        if error != EEXIST {
            return Err(error);
        }
    }
    let fd = open(path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)?;
    let result = fstat(fd).and_then(|info| {
        if info.st_mode & S_IFMT != S_IFDIR || info.st_uid != uid || info.st_mode & 0o077 != 0 {
            return Err(EACCES);
        }
        fchdir(fd)
    });
    let closed = close(fd);
    result.and(closed)
}

pub fn submit(
    path: &[u8],
    publish_standard_spool: impl Fn(&[u8], &[u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    let mut bytes = files::regular_file(path, 8 * 1024 * 1024)?;
    let spool = Metafile::load(&mut bytes).map_err(|_| EINVAL)?;
    let mut scratch = Vec::new();
    scratch
        .try_reserve_exact(spool.bytes().len())
        .map_err(|_| dcpu32_user::ENOMEM)?;
    scratch.resize(spool.bytes().len(), 0);
    spool.spool_clip_slots(&mut scratch).map_err(|_| EINVAL)?;
    queue_job(|name| publish_standard_spool(name, spool.bytes()))
}

pub fn job_state(name: &[u8]) -> Option<&'static [u8]> {
    if name.starts_with(b".failed-") {
        Some(b"Failed   ")
    } else if name.starts_with(b".printing-") {
        Some(b"Printing ")
    } else if name.ends_with(b".met") && !name.starts_with(b".") {
        Some(b"Queued   ")
    } else {
        None
    }
}

pub fn queue_job(mut publish: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    let sequence = dcpu32_user::time::monotonic_micros()?;
    let pid = dcpu32_user::getpid()?;
    for attempt in 0..32 {
        let name = format!("{sequence:016x}-{pid:08x}-{attempt:02x}.met");
        match publish(name.as_bytes()) {
            Err(EEXIST) => (),
            result => return result,
        }
    }
    Err(EEXIST)
}
