//! User-accounting record types, matching rules and the native file layout.

use crate::select::Timeval;

#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub(crate) mod database;

pub const EMPTY: i16 = 0;
pub const BOOT_TIME: i16 = 2;
pub const NEW_TIME: i16 = 3;
pub const OLD_TIME: i16 = 4;
pub const INIT_PROCESS: i16 = 5;
pub const LOGIN_PROCESS: i16 = 6;
pub const USER_PROCESS: i16 = 7;
pub const DEAD_PROCESS: i16 = 8;

const MAGIC: &[u8; 4] = b"UTX1";
pub(crate) const RECORD_BYTES: usize = 90;

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Utmpx {
    pub ut_user: [u8; 32],
    pub ut_id: [u8; 4],
    pub ut_line: [u8; 32],
    pub ut_pid: i32,
    pub ut_type: i16,
    pub ut_tv: Timeval,
}

impl Utmpx {
    pub const EMPTY: Self = Self {
        ut_user: [0; 32],
        ut_id: [0; 4],
        ut_line: [0; 32],
        ut_pid: 0,
        ut_type: EMPTY,
        ut_tv: Timeval { tv_sec: 0, tv_usec: 0 },
    };

    pub(crate) fn encode(self) -> [u8; RECORD_BYTES] {
        let mut bytes = [0; RECORD_BYTES];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4..36].copy_from_slice(&self.ut_user);
        bytes[36..40].copy_from_slice(&self.ut_id);
        bytes[40..72].copy_from_slice(&self.ut_line);
        bytes[72..76].copy_from_slice(&self.ut_pid.to_le_bytes());
        bytes[76..78].copy_from_slice(&self.ut_type.to_le_bytes());
        bytes[78..86].copy_from_slice(&self.ut_tv.tv_sec.to_le_bytes());
        bytes[86..90].copy_from_slice(&self.ut_tv.tv_usec.to_le_bytes());
        bytes
    }

    pub(crate) fn decode(bytes: &[u8; RECORD_BYTES]) -> Option<Self> {
        if &bytes[..4] != MAGIC {
            return None;
        }
        let ut_type = i16::from_le_bytes(bytes[76..78].try_into().unwrap());
        if !matches!(ut_type, EMPTY | BOOT_TIME | NEW_TIME | OLD_TIME) && !process_record(ut_type) {
            return None;
        }
        Some(Self {
            ut_user: bytes[4..36].try_into().unwrap(),
            ut_id: bytes[36..40].try_into().unwrap(),
            ut_line: bytes[40..72].try_into().unwrap(),
            ut_pid: i32::from_le_bytes(bytes[72..76].try_into().unwrap()),
            ut_type,
            ut_tv: Timeval {
                tv_sec: i64::from_le_bytes(bytes[78..86].try_into().unwrap()),
                tv_usec: i32::from_le_bytes(bytes[86..90].try_into().unwrap()),
            },
        })
    }

    pub(crate) fn matches_id(self, kind: i16, id: [u8; 4]) -> bool {
        if process_record(kind) {
            process_record(self.ut_type) && text(&self.ut_id) == text(&id)
        } else {
            matches!(kind, BOOT_TIME | OLD_TIME | NEW_TIME) && self.ut_type == kind
        }
    }

    pub(crate) fn matches_line(self, line: [u8; 32]) -> bool {
        login_record(self.ut_type) && text(&self.ut_line) == text(&line)
    }

    pub(crate) fn matches_session(&self, session: i32, path: &[u8]) -> bool {
        let line = text(&self.ut_line);
        self.ut_type == USER_PROCESS && self.ut_pid == session
            && line.strip_prefix(b"/dev/").unwrap_or(line) == path.strip_prefix(b"/dev/").unwrap_or(path)
    }

    pub(crate) fn login_name(&self) -> &[u8] {
        text(&self.ut_user)
    }
}

/// Visit a stable view of the current accounting database, or an explicitly
/// supplied file in the native format. An absent default database is empty.
#[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
pub fn visit(
    file: Option<&[u8]>, mut record: impl FnMut(Utmpx) -> Result<(), u32>,
) -> Result<(), u32> {
    use database::{Database, SLOT};
    let database = match file {
        Some(path) => Database::open_path(path)?,
        None => match Database::open(false) {
            Ok(database) => database,
            Err(crate::ENOENT) => return Ok(()),
            Err(error) => return Err(error),
        },
    };
    let mut offset = 0;
    while offset < database.size {
        record(database.read(offset)?)?;
        offset += SLOT;
    }
    Ok(())
}

pub(crate) const fn process_record(kind: i16) -> bool {
    matches!(kind, INIT_PROCESS | LOGIN_PROCESS | USER_PROCESS | DEAD_PROCESS)
}

pub(crate) const fn login_record(kind: i16) -> bool {
    matches!(kind, LOGIN_PROCESS | USER_PROCESS)
}

fn text(bytes: &[u8]) -> &[u8] {
    bytes.split(|&byte| byte == 0).next().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_record_preserves_members_without_c_padding() {
        let mut record = Utmpx::EMPTY;
        record.ut_type = USER_PROCESS;
        record.ut_pid = 200;
        record.ut_id = *b"1234";
        record.ut_tv = Timeval { tv_sec: 1 << 40, tv_usec: 123 };
        let mut bytes = record.encode();
        assert_eq!(Utmpx::decode(&bytes), Some(record));
        bytes[0] = 0;
        assert_eq!(Utmpx::decode(&bytes), None);
    }

    #[test]
    fn id_search_matches_process_family_and_line_search_excludes_dead_sessions() {
        let mut record = Utmpx { ut_type: DEAD_PROCESS, ut_id: *b"x\0ab", ..Utmpx::EMPTY };
        record.ut_line[..4].copy_from_slice(b"tty0");
        assert!(record.matches_id(USER_PROCESS, *b"x\0cd"));
        assert!(!record.matches_id(OLD_TIME, *b"x\0cd"));
        assert!(!record.matches_line(record.ut_line));
        record.ut_type = LOGIN_PROCESS;
        assert!(record.matches_line(record.ut_line));
        record.ut_type = BOOT_TIME;
        assert!(record.matches_id(BOOT_TIME, *b"none"));
        assert!(!record.matches_id(EMPTY, *b"none"));
    }

    #[test]
    fn login_identity_matches_an_active_session_and_its_device() {
        let mut record = Utmpx { ut_type: USER_PROCESS, ut_pid: 37, ..Utmpx::EMPTY };
        record.ut_line[..5].copy_from_slice(b"pts/1");
        record.ut_user[..5].copy_from_slice(b"alias");
        assert_eq!(record.login_name(), b"alias");
        assert!(record.matches_session(37, b"/dev/pts/1"));
        assert!(!record.matches_session(38, b"/dev/pts/1"));
        assert!(!record.matches_session(37, b"/dev/pts/10"));
        record.ut_line[..10].copy_from_slice(b"/dev/pts/1");
        assert!(record.matches_session(37, b"/dev/pts/1"));
        record.ut_type = DEAD_PROCESS;
        assert!(!record.matches_session(37, b"/dev/pts/1"));
    }
}
