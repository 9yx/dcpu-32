//! Temporary path generation and exclusive creation through POSIX.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::{EEXIST, EINVAL};

const PLACEHOLDER: &[u8; 6] = b"XXXXXX";
const ALPHABET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
const ATTEMPTS: usize = 128;
const STEP: u32 = 0x9e37_79b9;

const NAME_TEMPLATE: &[u8] = b"/tmp/.tn000000000000\0";
pub(crate) const L_TMPNAM: usize = NAME_TEMPLATE.len();
/// Minimum number of distinct temporary pathname candidates.
pub const TMP_MAX: usize = 10000;

#[cfg(target_arch = "dcpu32")]
pub(crate) fn unused_path() -> Result<[u8; L_TMPNAM], u32> {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    suggest_name(crate::getpid()?, &SEQUENCE, |path| match crate::lstat(path) {
        Ok(_) => Ok(true),
        Err(crate::ENOENT) => Ok(false),
        Err(error) => Err(error),
    })
}

fn suggest_name(
    pid: u32, sequence: &AtomicU32, mut exists: impl FnMut(&[u8]) -> Result<bool, u32>,
) -> Result<[u8; L_TMPNAM], u32> {
    let mut name = [0; L_TMPNAM];
    name.copy_from_slice(NAME_TEMPLATE);
    let suffix = L_TMPNAM - 1 - PLACEHOLDER.len();
    encode_suffix(&mut name[suffix - PLACEHOLDER.len()..suffix], pid);
    for _ in 0..ATTEMPTS {
        // Use a distinct suffix even after a collision. Refuse to wrap after
        // exhausting the sequence so no successful call repeats a name.
        let candidate = sequence.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
            value.checked_add(1)
        }).map_err(|_| crate::EOVERFLOW)?;
        encode_suffix(&mut name[suffix..L_TMPNAM - 1], candidate);
        if !exists(&name[..L_TMPNAM - 1])? {
            return Ok(name);
        }
    }
    Err(EEXIST)
}

fn encode_suffix(suffix: &mut [u8], mut value: u32) {
    for byte in suffix.iter_mut().rev() {
        *byte = ALPHABET[(value % ALPHABET.len() as u32) as usize];
        value /= ALPHABET.len() as u32;
    }
}

/// Replace the last six `X` bytes with a unique suffix and open a new file in
/// read/write mode. The requested permissions are `0600`, subject to umask.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkstemp(template: &mut [u8]) -> Result<i32, u32> {
    mkostemp(template, 0)
}

/// Like mkstemp, with optional descriptor and file status flags set at open.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkostemp(template: &mut [u8], flags: u32) -> Result<i32, u32> {
    use crate::{O_APPEND, O_CLOEXEC, O_CLOFORK, O_CREAT, O_DSYNC, O_EXCL, O_RDWR, O_RSYNC, O_SYNC};

    if flags & !(O_APPEND | O_CLOEXEC | O_CLOFORK | O_DSYNC | O_RSYNC | O_SYNC) != 0 {
        return Err(EINVAL);
    }
    create_name(template, seed()?, |path| {
        crate::client::open_mode_internal(path, flags | O_RDWR | O_CREAT | O_EXCL, 0o600)
    })
}

/// Create an unnamed read/write temporary file. The caller owns the descriptor.
#[cfg(target_arch = "dcpu32")]
pub fn unnamed_file() -> Result<i32, u32> {
    crate::transport::call([crate::protocol::TMPFILE, 0, 0, 0]).map(|fd| fd as i32)
}

/// Replace the last six `X` bytes and create a new directory with requested
/// permissions `0700`, subject to umask.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn mkdtemp(template: &mut [u8]) -> Result<(), u32> {
    create_name(template, seed()?, |path| crate::mkdir(path, 0o700))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn seed() -> Result<u32, u32> {
    static SEQUENCE: AtomicU32 = AtomicU32::new(0);
    let pid = crate::getpid()?;
    #[cfg(all(target_arch = "aarch64", target_os = "none"))]
    let time = 0u32;
    #[cfg(target_arch = "dcpu32")]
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
        encode_suffix(&mut template[start..], candidate);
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
    fn suggested_names_skip_collisions_without_reusing_a_suffix() {
        let sequence = AtomicU32::new(0);
        let mut calls = 0;
        let found = suggest_name(42, &sequence, |path| {
            calls += 1;
            assert_eq!(path, if calls == 1 { b"/tmp/.tn00000G000000" } else { b"/tmp/.tn00000G000001" });
            Ok(calls == 1)
        }).unwrap();
        assert_eq!(&found, b"/tmp/.tn00000G000001\0");
        assert_ne!(suggest_name(42, &sequence, |_| Ok(false)), Ok(found));
        assert_eq!(suggest_name(42, &AtomicU32::new(u32::MAX), |_| unreachable!()), Err(crate::EOVERFLOW));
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
