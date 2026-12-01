//! Exclusive creation of temporary files and directories through POSIX.

use crate::{EEXIST, EINVAL};

const PLACEHOLDER: &[u8; 6] = b"XXXXXX";
const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ATTEMPTS: usize = 128;
const STEP: u32 = 0x9e37_79b9;

/// Replace the last six `X` bytes with a unique suffix and open a new file in
/// read/write mode. The requested permissions are `0600`, subject to umask.
#[cfg(target_arch = "dcpu32")]
pub fn mkstemp(template: &mut [u8]) -> Result<i32, u32> {
    mkostemp(template, 0)
}

/// Like mkstemp, with optional descriptor and file status flags set at open.
#[cfg(target_arch = "dcpu32")]
pub fn mkostemp(template: &mut [u8], flags: u32) -> Result<i32, u32> {
    use crate::{O_APPEND, O_CLOEXEC, O_CLOFORK, O_CREAT, O_DSYNC, O_EXCL, O_RDWR, O_RSYNC, O_SYNC};

    if flags & !(O_APPEND | O_CLOEXEC | O_CLOFORK | O_DSYNC | O_RSYNC | O_SYNC) != 0 {
        return Err(EINVAL);
    }
    create_name(template, seed()?, |path| {
        crate::open_mode(path, flags | O_RDWR | O_CREAT | O_EXCL, 0o600)
    })
}

#[cfg(target_arch = "dcpu32")]
pub(crate) fn unnamed_file() -> Result<i32, u32> {
    let mut name = *b"/.tmpfile-XXXXXX";
    create_name(&mut name, seed()?, |path| {
        crate::client::path_at(crate::protocol::TMPFILE, crate::AT_FDCWD, path, 0, 0)
            .map(|fd| fd as i32)
    })
}

/// Replace the last six `X` bytes and create a new directory with requested
/// permissions `0700`, subject to umask.
#[cfg(target_arch = "dcpu32")]
pub fn mkdtemp(template: &mut [u8]) -> Result<(), u32> {
    create_name(template, seed()?, |path| crate::mkdir(path, 0o700))
}

#[cfg(target_arch = "dcpu32")]
fn seed() -> Result<u32, u32> {
    use core::sync::atomic::{AtomicU32, Ordering};

    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let pid = crate::getpid()?;
    let time = crate::time::monotonic_micros().unwrap_or(0) as u32;
    Ok(time ^ pid.wrapping_mul(STEP) ^ SEQUENCE.fetch_add(STEP, Ordering::Relaxed))
}

fn create_name<T>(
    template: &mut [u8], mut candidate: u32, mut create: impl FnMut(&[u8]) -> Result<T, u32>,
) -> Result<T, u32> {
    let start = template.len().checked_sub(PLACEHOLDER.len()).ok_or(EINVAL)?;
    if &template[start..] != PLACEHOLDER {
        return Err(EINVAL);
    }
    let mut result = Err(EEXIST);
    for _ in 0..ATTEMPTS {
        let mut digits = candidate;
        for byte in template[start..].iter_mut().rev() {
            *byte = ALPHABET[(digits % ALPHABET.len() as u32) as usize];
            digits /= ALPHABET.len() as u32;
        }
        result = create(template);
        if !matches!(result, Err(EEXIST)) {
            break;
        }
        candidate = candidate.wrapping_add(STEP);
    }
    if result.is_err() {
        template[start..].copy_from_slice(PLACEHOLDER);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ENOENT;

    #[test]
    fn retries_an_existing_name_and_preserves_the_prefix() {
        let mut template = *b"/tmp/prefix-XXXXXX";
        let mut attempts = 0;
        assert_eq!(create_name(&mut template, 0, |path| {
            attempts += 1;
            if attempts == 1 {
                assert_eq!(path, b"/tmp/prefix-000000");
                Err(EEXIST)
            } else {
                assert!(path.starts_with(b"/tmp/prefix-"));
                assert_ne!(path, b"/tmp/prefix-000000");
                Ok(3)
            }
        }), Ok(3));
        assert_eq!(attempts, 2);
        assert_ne!(&template[12..], PLACEHOLDER);
    }

    #[test]
    fn restores_failed_templates_and_bounds_attempts() {
        let mut template = *b"/tmp/XXXXXX";
        let mut attempts = 0;
        assert_eq!(create_name::<()>(&mut template, 0, |_| {
            attempts += 1;
            Err(EEXIST)
        }), Err(EEXIST));
        assert_eq!(attempts, ATTEMPTS);
        assert_eq!(&template, b"/tmp/XXXXXX");

        assert_eq!(create_name::<()>(&mut template, 24, |_| Err(ENOENT)), Err(ENOENT));
        assert_eq!(&template, b"/tmp/XXXXXX");
        let mut short = *b"XXXXX";
        let mut wrong_suffix = *b"/tmp/XXXXXz";
        assert_eq!(create_name::<()>(&mut short, 0, |_| unreachable!()), Err(EINVAL));
        assert_eq!(create_name::<()>(&mut wrong_suffix, 0, |_| unreachable!()), Err(EINVAL));
    }
}
