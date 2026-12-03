//! Publish a complete replacement with its mode, using a temporary sibling.
use dcpu32_programs::io::write_all;
use dcpu32_user::{
    EINVAL, ENAMETOOLONG, PATH_MAX, close, current_umask, fchmod, fsync, link, rename,
    temporary::mkstemp, unlink,
};

pub(super) fn publish(path: &[u8], mode: Option<u32>, bytes: &[u8], suffix: &[u8]) -> Result<(), u32> {
    publish_with(path, mode, bytes, suffix, false)
}

pub(super) fn publish_with(
    path: &[u8], mode: Option<u32>, bytes: &[u8], suffix: &[u8], exclusive: bool,
) -> Result<(), u32> {
    let mode = match mode {
        Some(mode) => mode,
        None => 0o666 & !current_umask()?,
    };
    let parent_length = path.iter().rposition(|&byte| byte == b'/').ok_or(EINVAL)? + 1;
    let length = parent_length + suffix.len();
    let mut temporary = [0; PATH_MAX - 1];
    let temporary = temporary.get_mut(..length).ok_or(ENAMETOOLONG)?;
    temporary[..parent_length].copy_from_slice(&path[..parent_length]);
    temporary[parent_length..].copy_from_slice(suffix);

    let fd = mkstemp(temporary)?;
    let result = write_all(fd, bytes).and_then(|()| fchmod(fd, mode)).and_then(|()| fsync(fd));
    let closed = close(fd);
    let result = result.and(closed).and_then(|()| {
        if exclusive { link(temporary, path) } else { rename(temporary, path) }
    });
    if exclusive || result.is_err() {
        let _ = unlink(temporary);
    }
    result
}
