//! Look up account fields through the guest's /etc/passwd file.
use dcpu32_user::ERANGE;

const UID: u8 = 2;
const HOME: u8 = 5;

#[cfg(target_arch = "dcpu32")]
pub fn home(login: &[u8], output: &mut [u8]) -> Result<Option<usize>, u32> {
    lookup(login, HOME, output)
}

#[cfg(target_arch = "dcpu32")]
pub fn uid(login: &[u8]) -> Option<u32> {
    let mut field = [0; 32];
    let len = lookup(login, UID, &mut field).ok()??;
    core::str::from_utf8(&field[..len]).ok()?.parse().ok()
}

#[cfg(target_arch = "dcpu32")]
fn lookup(login: &[u8], wanted: u8, output: &mut [u8]) -> Result<Option<usize>, u32> {
    use dcpu32_user::{read, EINTR};

    crate::io::input(b"/etc/passwd", |fd| {
        Ok(scan(login, wanted, output, |buffer| loop {
            match read(fd, buffer) {
                Err(EINTR) => continue,
                result => break result.ok(),
            }
        }))
    }).unwrap_or(Ok(None))
}

// Read only the requested field for the matching login.
// Other fields can span arbitrary numbers of blocks.
fn scan(
    login: &[u8], wanted: u8, output: &mut [u8], mut read: impl FnMut(&mut [u8]) -> Option<usize>,
) -> Result<Option<usize>, u32> {
    const SHELL: u8 = 6;
    const SKIP: u8 = 7;

    let mut block = [0; 512];
    let mut field = 0;
    let mut name_len = 0;
    let mut length = 0;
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
                    length = 0;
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
                _ if field == wanted => {
                    if let Some(slot) = output.get_mut(length) {
                        *slot = byte;
                    }
                    length = length.saturating_add(1);
                }
                _ => (),
            }
        }
    }
    if length > output.len() {
        Err(ERANGE)
    } else {
        Ok(Some(length))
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
        for (field, expected) in [(HOME, b"/space and *".as_slice()), (UID, b"12")] {
            let mut remaining = contents.as_slice();
            let mut output = [0; 24];
            let len = scan(b"builder", field, &mut output, |block| {
                let count = remaining.len().min(33);
                block[..count].copy_from_slice(&remaining[..count]);
                remaining = &remaining[count..];
                Some(count)
            }).unwrap().unwrap();
            assert_eq!(&output[..len], expected);
        }
    }
}
