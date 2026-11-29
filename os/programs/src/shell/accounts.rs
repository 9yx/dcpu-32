//! Guest adapter for the shell's login-to-home lookup.
use super::Error;

#[cfg(target_arch = "dcpu32")]
pub(super) fn home(login: &[u8], output: &mut [u8]) -> Result<Option<usize>, Error> {
    use dcpu32_user::{read, EINTR};

    crate::io::input(b"/etc/passwd", |fd| {
        Ok(scan(login, output, |buffer| loop {
            match read(fd, buffer) {
                Err(EINTR) => continue,
                result => break result.ok(),
            }
        }))
    }).unwrap_or(Ok(None))
}

// Read only the matching login's home field into the caller's buffer.
// Other fields can span arbitrary numbers of blocks.
fn scan(
    login: &[u8], output: &mut [u8], mut read: impl FnMut(&mut [u8]) -> Option<usize>,
) -> Result<Option<usize>, Error> {
    const HOME: u8 = 5;
    const SHELL: u8 = 6;
    const SKIP: u8 = 7;

    let mut block = [0; 512];
    let mut field = 0;
    let mut name_len = 0;
    let mut path_len = 0;
    'records: loop {
        let Some(count) = read(&mut block) else { return Ok(None); };
        if count == 0 {
            if field != SHELL {
                return Ok(None);
            }
            break;
        }
        for &byte in &block[..count] {
            match byte {
                b'\n' if field == SHELL => break 'records,
                b'\n' => {
                    field = 0;
                    name_len = 0;
                    path_len = 0;
                }
                0 => field = SKIP,
                b':' if field == 0 && name_len != login.len() => field = SKIP,
                b':' => field = (field + 1).min(SKIP),
                _ if field == 0 => {
                    if login.get(name_len) == Some(&byte) {
                        name_len += 1;
                    } else {
                        field = SKIP;
                    }
                }
                _ if field == HOME => {
                    if let Some(slot) = output.get_mut(path_len) {
                        *slot = byte;
                    }
                    path_len = path_len.saturating_add(1);
                }
                _ => (),
            }
        }
    }
    if path_len > output.len() {
        Err(Error::Limit)
    } else {
        Ok(Some(path_len))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_home_survives_chunk_boundaries_and_skips_invalid_records() {
        const HEAD: &[u8] = b"builder:invalid\nbuilder-other:x:12:34::/wrong:/bin/sh\nbuilder:x:12:34:";
        const TAIL: &[u8] = b":/space and *:/bin/sh";
        let mut contents = [b'g'; HEAD.len() + 3000 + TAIL.len()];
        contents[..HEAD.len()].copy_from_slice(HEAD);
        contents[HEAD.len() + 3000..].copy_from_slice(TAIL);
        let mut remaining = contents.as_slice();
        let mut output = [0; 24];
        let len = scan(b"builder", &mut output, |block| {
            let count = remaining.len().min(33);
            block[..count].copy_from_slice(&remaining[..count]);
            remaining = &remaining[count..];
            Some(count)
        }).unwrap().unwrap();
        assert_eq!(&output[..len], b"/space and *");
    }
}
