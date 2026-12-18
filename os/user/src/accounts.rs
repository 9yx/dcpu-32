//! Account data from the guest's passwd and group files.
use core::{ffi::CStr, mem::MaybeUninit, slice};

use crate::{EIO, ERANGE};

mod group;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod database;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) use database::Cursor;
pub use group::Group;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
mod trusted;
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use trusted::{numeric_gid, TrustedAccounts};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub use group::{getgrgid, getgrnam};
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) use group::{group_at, lookup_group};

#[cfg(target_arch = "dcpu32")]
pub(crate) const PASSWD: &[u8] = b"/etc/passwd";
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub(crate) const PASSWD: &[u8] = b"/data/etc/passwd";
#[cfg(target_arch = "dcpu32")]
pub(crate) const GROUP: &[u8] = b"/etc/group";
#[cfg(all(target_arch = "aarch64", target_os = "none"))]
pub(crate) const GROUP: &[u8] = b"/data/etc/group";
const NAME: u8 = 0;
const PASSWORD: u8 = 1;
const UID: u8 = 2;
const PRIMARY_GID: u8 = 3;
const GECOS: u8 = 4;
const HOME: u8 = 5;
const PASSWD_LAST: u8 = 6;
const GROUP_LAST: u8 = 3;
const GID: u8 = 2;

#[derive(Clone, Copy)]
pub(crate) enum Key<'a> {
    Login(&'a [u8]),
    Id(u32),
    First,
}

struct Match {
    consumed: i64,
    length: usize,
    id: Option<u32>,
    primary_gid: Option<u32>,
}

/// One local account. Strings borrow the buffer supplied by the caller.
#[derive(Debug, PartialEq, Eq)]
pub struct Passwd<'a> {
    pub name: &'a CStr,
    pub password: &'a CStr,
    pub uid: u32,
    pub gid: u32,
    pub gecos: &'a CStr,
    pub home: &'a CStr,
    pub shell: &'a CStr,
}

/// Look up a login in the guest namespace. Returns ERANGE if its record does not fit.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getpwnam<'a>(name: &[u8], buffer: &'a mut [u8]) -> Result<Option<Passwd<'a>>, u32> {
    passwd(Key::Login(name), uninit_bytes(buffer))
}

/// Look up a UID in the guest namespace. Returns ERANGE if its record does not fit.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn getpwuid(uid: u32, buffer: &mut [u8]) -> Result<Option<Passwd<'_>>, u32> {
    passwd(Key::Id(uid), uninit_bytes(buffer))
}

fn uninit_bytes(buffer: &mut [u8]) -> &mut [MaybeUninit<u8>] {
    // Both element types have the same size and alignment.
    unsafe { slice::from_raw_parts_mut(buffer.as_mut_ptr().cast(), buffer.len()) }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn passwd<'a>(key: Key<'_>, output: &'a mut [MaybeUninit<u8>]) -> Result<Option<Passwd<'a>>, u32> {
    search_database(PASSWD, |fd| {
        scan_passwd(key, output, |buffer| read_block(fd, buffer)).map(|entry| entry.map(|(entry, _)| entry))
    })
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) fn passwd_at(
    fd: i32, offset: i64, output: &mut [MaybeUninit<u8>],
) -> Result<Option<(Passwd<'_>, i64)>, u32> {
    scan_passwd(Key::First, output, database::read_at(fd, offset))
}

fn scan_passwd<'a>(
    key: Key<'_>, output: &'a mut [MaybeUninit<u8>],
    read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<Option<(Passwd<'a>, i64)>, u32> {
    let Some(entry) = scan(key, PASSWD_LAST, Capture::Passwd, output, read)? else {
        return Ok(None);
    };
    // A successful scan initialized the entire packed record, including each NUL.
    let bytes = unsafe { slice::from_raw_parts(output.as_ptr().cast::<u8>(), entry.length) };
    let mut fields = bytes.split_inclusive(|&byte| byte == 0);
    let mut next = || fields.next().and_then(|bytes| CStr::from_bytes_with_nul(bytes).ok()).ok_or(EIO);
    Ok(Some((Passwd {
        name: next()?,
        password: next()?,
        uid: entry.id.ok_or(EIO)?,
        gid: entry.primary_gid.ok_or(EIO)?,
        gecos: next()?,
        home: next()?,
        shell: next()?,
    }, entry.consumed)))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn home(login: &[u8], output: &mut [u8]) -> Result<Option<usize>, u32> {
    lookup(PASSWD, Key::Login(login), PASSWD_LAST, Some(HOME), output)
        .map(|found| found.map(|entry| entry.length))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn uid(login: &[u8]) -> Option<u32> {
    lookup(PASSWD, Key::Login(login), PASSWD_LAST, None, &mut []).ok()??.id
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn user_ids(login: &[u8]) -> Option<(u32, u32)> {
    let entry = lookup(PASSWD, Key::Login(login), PASSWD_LAST, None, &mut []).ok()??;
    Some((entry.id?, entry.primary_gid?))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn user_name(id: u32, output: &mut [u8]) -> Option<usize> {
    Some(lookup(PASSWD, Key::Id(id), PASSWD_LAST, Some(NAME), output).ok()??.length)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn group_name(id: u32, output: &mut [u8]) -> Option<usize> {
    Some(lookup(GROUP, Key::Id(id), GROUP_LAST, Some(NAME), output).ok()??.length)
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn gid(name: &[u8]) -> Option<u32> {
    lookup(GROUP, Key::Login(name), GROUP_LAST, None, &mut []).ok()??.id
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn has_user(id: u32) -> bool {
    lookup(PASSWD, Key::Id(id), PASSWD_LAST, None, &mut []).ok().flatten().is_some()
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn has_group(id: u32) -> bool {
    lookup(GROUP, Key::Id(id), GROUP_LAST, None, &mut []).ok().flatten().is_some()
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn lookup(file: &[u8], key: Key<'_>, last: u8, wanted: Option<u8>, output: &mut [u8]) -> Result<Option<Match>, u32> {
    with_database(file, |fd| {
        Ok(scan(key, last, Capture::Selected(wanted), uninit_bytes(output), |buffer| read_block(fd, buffer)))
    }).unwrap_or(Ok(None))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn for_each_group(login: &[u8], mut add: impl FnMut(u32) -> Result<(), u32>) -> Result<(), u32> {
    match with_database(GROUP, |fd| memberships(login, &mut add, |buffer| read_block(fd, buffer))) {
        Err(crate::ENOENT) => Ok(()),
        result => result,
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn search_database<T>(file: &[u8], visit: impl FnOnce(i32) -> Result<Option<T>, u32>) -> Result<Option<T>, u32> {
    // A missing database behaves like an empty one. Propagate other I/O errors.
    match with_database(file, visit) {
        Err(crate::ENOENT) => Ok(None),
        result => result,
    }
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn with_database<T>(file: &[u8], visit: impl FnOnce(i32) -> Result<T, u32>) -> Result<T, u32> {
    let fd = crate::client::open_internal(file, crate::O_RDONLY | crate::O_CLOEXEC)?;
    let result = visit(fd);
    let closed = crate::close(fd);
    result.and_then(|value| closed.map(|()| value))
}

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
fn read_block(fd: i32, buffer: &mut [u8]) -> Result<usize, u32> {
    loop {
        match crate::client::read_uncancellable(fd, buffer) {
            Err(crate::EINTR) => continue,
            result => return result,
        }
    }
}

// The caller retains only fields it needs. Large unrelated fields and member
// lists do not require retaining an entire row.
#[derive(Clone, Copy)]
enum Event {
    Byte(u8),
    EndField,
    EndRecord,
}

fn records(
    mut read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
    mut visit: impl FnMut(u8, Event) -> bool,
) -> Result<Option<i64>, u32> {
    let mut block = [0; 512];
    let mut consumed = 0i64;
    let mut field = 0u8;
    loop {
        let count = read(&mut block)?;
        if count == 0 {
            return Ok(visit(field, Event::EndRecord).then_some(consumed));
        }
        for (index, &byte) in block[..count].iter().enumerate() {
            match byte {
                b':' => {
                    visit(field, Event::EndField);
                    field = field.saturating_add(1);
                }
                b'\n' => {
                    if visit(field, Event::EndRecord) {
                        return consumed.checked_add((index + 1) as i64).map(Some).ok_or(crate::EOVERFLOW);
                    }
                    field = 0;
                }
                _ => { visit(field, Event::Byte(byte)); }
            }
        }
        consumed = consumed.checked_add(count as i64).ok_or(crate::EOVERFLOW)?;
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

#[derive(Clone, Copy)]
enum Capture {
    Selected(Option<u8>),
    Passwd,
    Group { in_member: bool },
}

impl Capture {
    fn byte(&mut self, field: u8, event: Event) -> Option<u8> {
        match (self, event) {
            (Self::Selected(Some(wanted)), Event::Byte(byte)) if field == *wanted => Some(byte),
            (Self::Group { in_member }, event) if field == GROUP_LAST => match event {
                Event::Byte(b',') | Event::EndField | Event::EndRecord => {
                    core::mem::take(in_member).then_some(0)
                }
                Event::Byte(byte) => {
                    *in_member = true;
                    Some(byte)
                }
            },
            (Self::Passwd, event) if matches!(field, NAME | PASSWORD | GECOS | HOME | PASSWD_LAST) => {
                match event {
                    Event::Byte(byte) => Some(byte),
                    Event::EndField | Event::EndRecord => Some(0),
                }
            }
            (Self::Group { .. }, event) if matches!(field, NAME | PASSWORD) => {
                match event {
                    Event::Byte(byte) => Some(byte),
                    Event::EndField | Event::EndRecord => Some(0),
                }
            }
            _ => None,
        }
    }
}

fn scan(
    key: Key<'_>, last: u8, mut capture: Capture, output: &mut [MaybeUninit<u8>],
    read: impl FnMut(&mut [u8]) -> Result<usize, u32>,
) -> Result<Option<Match>, u32> {
    let mut name_len = 0usize;
    let mut id = Decimal::EMPTY;
    let mut primary_gid = Decimal::EMPTY;
    let mut length = 0usize;
    let mut valid = true;
    let found = records(read, |field, event| {
        if let Some(byte) = capture.byte(field, event) {
            if let Some(slot) = output.get_mut(length) {
                slot.write(byte);
            }
            length = length.saturating_add(1);
        }
        match event {
            Event::EndRecord => {
                let matches = match key {
                    Key::Login(login) => login.len() == name_len,
                    Key::Id(wanted) => id.get() == Some(wanted),
                    Key::First => true,
                };
                let complete = match capture {
                    Capture::Selected(_) => true,
                    Capture::Passwd => name_len != 0 && id.get().is_some() && primary_gid.get().is_some(),
                    Capture::Group { .. } => name_len != 0 && id.get().is_some(),
                };
                if valid && field == last && matches && complete {
                    return true;
                }
                name_len = 0;
                id = Decimal::EMPTY;
                primary_gid = Decimal::EMPTY;
                length = 0;
                valid = true;
            }
            Event::Byte(byte) => {
                valid &= byte != 0;
                if field == NAME {
                    if let Key::Login(login) = key {
                        valid &= login.get(name_len) == Some(&byte);
                    }
                    name_len = name_len.saturating_add(1);
                }
                if field == UID {
                    id.push(byte);
                }
                if field == PRIMARY_GID && last == PASSWD_LAST {
                    primary_gid.push(byte);
                }
            }
            Event::EndField => (),
        }
        false
    })?;
    let Some(consumed) = found else { return Ok(None); };
    if length > output.len() {
        Err(ERANGE)
    } else {
        Ok(Some(Match { consumed, length, id: id.get(), primary_gid: primary_gid.get() }))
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
    records(read, |field, event| {
        match event {
            Event::EndRecord => {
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
            Event::Byte(byte) if field == GID => gid.push(byte),
            Event::Byte(b',') if field == GROUP_LAST => {
                member |= matching && length == login.len();
                matching = true;
                length = 0;
            }
            Event::Byte(byte) if field == GROUP_LAST => {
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
            let entry = scan(
                key, PASSWD_LAST, Capture::Selected(Some(field)), uninit_bytes(&mut output), chunks(&contents),
            ).unwrap().unwrap();
            assert_eq!(&output[..entry.length], expected);
            assert_eq!((entry.id, entry.primary_gid), (Some(12), Some(34)));
        }
    }

    #[test]
    fn full_passwd_records_size_only_the_match_and_end_each_field() {
        let contents = b"other:x:33:34:oversized unrelated record:/complete:/bin/irrelevant\n\
                         user:x:12:x:bad group::\nuser:x:4294967296:34:bad user::\n\
                         user:x:12:34:with\0nul::\nuser:x:12:34::/home:/sh";
        let mut buffer = [MaybeUninit::uninit(); 18];
        assert_eq!(scan_passwd(Key::Login(b"user"), &mut buffer[..17], chunks(contents)), Err(ERANGE));
        let (entry, _) = scan_passwd(Key::Id(12), &mut buffer, chunks(contents)).unwrap().unwrap();
        assert_eq!((entry.uid, entry.gid), (12, 34));
        assert_eq!((entry.name, entry.password, entry.gecos, entry.home, entry.shell),
                   (c"user", c"x", c"", c"/home", c"/sh"));
        assert_eq!(scan_passwd(Key::Id(33), &mut [], chunks(contents)), Err(ERANGE));
        assert_eq!(scan_passwd(Key::Id(99), &mut [], chunks(contents)), Ok(None));
        assert_eq!(scan_passwd(Key::Id(12), &mut buffer, |_| Err(EIO)), Err(EIO));
    }

    #[test]
    fn enumeration_position_stops_at_the_matched_newline() {
        let contents = b"bad:x:::\nalpha:x:11:12::/a:/sh\nbeta:x:21:22::/b:/sh";
        let mut output = [MaybeUninit::uninit(); 64];
        let (first, consumed) = scan_passwd(Key::First, &mut output, chunks(contents)).unwrap().unwrap();
        assert_eq!((first.name, first.uid), (c"alpha", 11));
        let remaining = &contents[consumed as usize..];
        assert_eq!(remaining, b"beta:x:21:22::/b:/sh");
        let (next, consumed) = scan_passwd(Key::First, &mut output, chunks(remaining)).unwrap().unwrap();
        assert_eq!((next.name, next.uid, consumed), (c"beta", 21, remaining.len() as i64));
        assert_eq!(scan_passwd(Key::First, &mut output, chunks(b"")), Ok(None));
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
