//! Shared validation before overwriting a regular output file.
use dcpu32_user::{EINVAL, fstat, ftruncate, stat::{S_IFMT, S_IFREG, Stat}};

pub(super) fn same_file(a: Stat, b: Stat) -> bool {
    (a.st_dev, a.st_ino) == (b.st_dev, b.st_ino)
}

pub(super) fn truncate_output(fd: i32, source: Stat) -> Result<(), u32> {
    let output = fstat(fd)?;
    if output.st_mode & S_IFMT != S_IFREG || same_file(output, source) {
        return Err(EINVAL);
    }
    ftruncate(fd, 0)
}
