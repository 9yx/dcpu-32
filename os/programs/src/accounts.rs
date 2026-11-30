//! Account data from the guest's passwd and group files.
use dcpu32_user::ERANGE;

const NAME: u8 = 0;
const UID: u8 = 2;
const PRIMARY_GID: u8 = 3;
const HOME: u8 = 5;
const PASSWD_LAST: u8 = 6;
const GROUP_LAST: u8 = 3;
const GID: u8 = 2;

#[derive(Clone, Copy)]
enum Key<'a> {
    Login(&'a [u8]),
    Id(u32),
}

struct Match {
    length: usize,
    id: Option<u32>,
    primary_gid: Option<u32>,
}

#[cfg(target_arch = "dcpu32")]
pub fn home(login: &[u8], output: &mut [u8]) -> Result<Option<usize>, u32> {
    lookup(b"/etc/passwd", Key::Login(login), PASSWD_LAST, Some(HOME), output)
        .map(|found| found.map(|entry| entry.length))
}

#[cfg(target_arch = "dcpu32")]
pub fn uid(login: &[u8]) -> Option<u32> {
    lookup(b"/etc/passwd", Key::Login(login), PASSWD_LAST, None, &mut []).ok()??.id
}

#[cfg(target_arch = "dcpu32")]
pub fn user_ids(login: &[u8]) -> Option<(u32, u32)> {
    let entry = lookup(b"/etc/passwd", Key::Login(login), PASSWD_LAST, None, &mut []).ok()??;
    Some((entry.id?, entry.primary_gid?))
}

#[cfg(target_arch = "dcpu32")]
pub fn user_name(id: u32, output: &mut [u8]) -> Option<usize> {
    Some(lookup(b"/etc/passwd", Key::Id(id), PASSWD_LAST, Some(NAME), output).ok()??.length)
}

#[cfg(target_arch = "dcpu32")]
pub fn group_name(id: u32, output: &mut [u8]) -> Option<usize> {
    Some(lookup(b"/etc/group", Key::Id(id), GROUP_LAST, Some(NAME), output).ok()??.length)
}

#[cfg(target_arch = "dcpu32")]
pub fn gid(name: &[u8]) -> Option<u32> {
    lookup(b"/etc/group", Key::Login(name), GROUP_LAST, None, &mut []).ok()??.id
}

#[cfg(target_arch = "dcpu32")]
pub fn has_user(id: u32) -> bool {
    lookup(b"/etc/passwd", Key::Id(id), PASSWD_LAST, None, &mut []).ok().flatten().is_some()
}

#[cfg(target_arch = "dcpu32")]
pub fn has_group(id: u32) -> bool {
    lookup(b"/etc/group", Key::Id(id), GROUP_LAST, None, &mut []).ok().flatten().is_some()
}

#[cfg(target_arch = "dcpu32")]
fn lookup(file: &[u8], key: Key<'_>, last: u8, wanted: Option<u8>, output: &mut [u8]) -> Result<Option<Match>, u32> {
    crate::io::input(file, |fd| {
        Ok(scan(key, last, wanted, output, |buffer| read_block(fd, buffer)))
    }).unwrap_or(Ok(None))
}

#[cfg(target_arch = "dcpu32")]
pub fn for_each_group(login: &[u8], mut add: impl FnMut(u32) -> Result<(), u32>) -> Result<(), u32> {
    match crate::io::input(b"/etc/group", |fd| memberships(login, &mut add, |buffer| read_block(fd, buffer))) {
        Err(dcpu32_user::ENOENT) => Ok(()),
        result => result,
    }
}

#[cfg(target_arch = "dcpu32")]
fn read_block(fd: i32, buffer: &mut [u8]) -> Result<usize, u32> {
    loop {
        match dcpu32_user::read(fd, buffer) {
            Err(dcpu32_user::EINTR) => continue,
            result => return result,
        }
    }
}

// The caller retains only fields it needs. Large unrelated fields and member
// lists do not require retaining an entire row.
fn records(
    mut read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
    mut visit: impl FnMut(u8, Option<u8>) -> bool,
) -> Result<bool, u32> {
    let mut block = [0; 512];
    let mut field = 0u8;
    loop {
        let count = read(&mut block)?;
        if count == 0 {
            return Ok(visit(field, None));
        }
        for &byte in &block[..count] {
            match byte {
                b':' => field = field.saturating_add(1),
                b'\n' => {
                    if visit(field, None) {
                        return Ok(true);
                    }
                    field = 0;
                }
                _ => { visit(field, Some(byte)); }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Decimal {
    value: Option<u32>,
    has_digits: bool,
}

impl Decimal {
    const EMPTY: Self = Self { value: Some(0), has_digits: false };

    fn push(&mut self, byte: u8) {
        self.has_digits = true;
        self.value = self.value.and_then(|value| {
            if !byte.is_ascii_digit() {
                return None;
            }
            value.checked_mul(10)?.checked_add(u32::from(byte - b'0'))
        });
    }

    fn get(self) -> Option<u32> {
        self.value.filter(|_| self.has_digits)
    }
}

fn scan(
    key: Key<'_>, last: u8, wanted: Option<u8>, output: &mut [u8],
    read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<Option<Match>, u32> {
    let mut name_len = 0;
    let mut id = Decimal::EMPTY;
    let mut primary_gid = Decimal::EMPTY;
    let mut length = 0;
    let mut valid = true;
    let found = records(read, |field, byte| {
        let Some(byte) = byte else {
            let matches = match key {
                Key::Login(login) => login.len() == name_len,
                Key::Id(wanted) => id.get() == Some(wanted),
            };
            if valid && field == last && matches {
                return true;
            }
            name_len = 0;
            id = Decimal::EMPTY;
            primary_gid = Decimal::EMPTY;
            length = 0;
            valid = true;
            return false;
        };
        if byte == 0 {
            valid = false;
        }
        if field == NAME {
            if let Key::Login(login) = key {
                valid &= login.get(name_len) == Some(&byte);
            }
            name_len += 1;
        }
        if field == UID {
            id.push(byte);
        }
        if field == PRIMARY_GID && last == PASSWD_LAST {
            primary_gid.push(byte);
        }
        if Some(field) == wanted {
            if let Some(slot) = output.get_mut(length) {
                *slot = byte;
            }
            length += 1;
        }
        false
    })?;
    if !found {
        Ok(None)
    } else if length > output.len() {
        Err(ERANGE)
    } else {
        Ok(Some(Match { length, id: id.get(), primary_gid: primary_gid.get() }))
    }
}

fn memberships(
    login: &[u8], mut add: impl FnMut(u32) -> Result<(), u32>,
    read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<(), u32> {
    let mut gid = Decimal::EMPTY;
    let mut member = false;
    let mut matching = true;
    let mut length = 0;
    let mut result = Ok(());
    records(read, |field, byte| {
        match byte {
            None => {
                if field == GROUP_LAST && (member || matching && length == login.len()) {
                    if let Some(id) = gid.get() {
                        result = add(id);
                        if result.is_err() {
                            return true;
                        }
                    }
                }
                gid = Decimal::EMPTY;
                member = false;
                matching = true;
                length = 0;
            }
            Some(byte) if field == GID => gid.push(byte),
            Some(b',') if field == GROUP_LAST => {
                member |= matching && length == login.len();
                matching = true;
                length = 0;
            }
            Some(byte) if field == GROUP_LAST => {
                matching &= login.get(length) == Some(&byte);
                length += 1;
            }
            _ => (),
        }
        false
    })?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunks(mut remaining: &[u8]) -> impl FnMut(&mut [u8]) -> Result<usize, u32> + '_ {
        move |block| {
            let count = remaining.len().min(33);
            block[..count].copy_from_slice(&remaining[..count]);
            remaining = &remaining[count..];
            Ok(count)
        }
    }

    #[test]
    fn account_fields_survive_chunk_boundaries_and_skip_invalid_records() {
        const HEAD: &[u8] = b"builder:invalid\nbuilder-other:x:13:34::/wrong:/bin/sh\nbuilder:x:12:34:";
        const TAIL: &[u8] = b":/space and *:/bin/sh";
        let mut contents = [b'g'; HEAD.len() + 3000 + TAIL.len()];
        contents[..HEAD.len()].copy_from_slice(HEAD);
        contents[HEAD.len() + 3000..].copy_from_slice(TAIL);
        for (key, field, expected) in [
            (Key::Login(b"builder"), HOME, b"/space and *".as_slice()),
            (Key::Login(b"builder"), UID, b"12"),
            (Key::Id(12), NAME, b"builder"),
        ] {
            let mut output = [0; 24];
            let entry = scan(key, PASSWD_LAST, Some(field), &mut output, chunks(&contents)).unwrap().unwrap();
            assert_eq!(&output[..entry.length], expected);
            assert_eq!((entry.id, entry.primary_gid), (Some(12), Some(34)));
        }
    }

    #[test]
    fn memberships_match_whole_names_and_stop_on_consumer_error() {
        let groups = b"other:x:14:xxbuilder,builder-else\nstaff:x:17:alice,builder,bob\nblue:x:19:builder";
        let mut count = 0;
        let result = memberships(b"builder", |id| {
            assert_eq!(id, [17, 19][count]);
            count += 1;
            if count == 2 { Err(ERANGE) } else { Ok(()) }
        }, chunks(groups));
        assert_eq!(count, 2);
        assert_eq!(result, Err(ERANGE));
    }
}
