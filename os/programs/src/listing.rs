//! Ordering, selection and file marks for the `ls` utility.
use core::cmp::Ordering;
use dcpu32_user::stat::{
    Stat, Timespec, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK,
    S_ISGID, S_ISUID, S_ISVTX,
};

#[derive(Clone, Copy, Default)]
pub enum Hidden {
    #[default]
    Hide,
    AlmostAll,
    All,
}

impl Hidden {
    pub fn includes(self, name: &[u8]) -> bool {
        !name.starts_with(b".") || match self {
            Self::Hide => false,
            Self::AlmostAll => !matches!(name, b"." | b".."),
            Self::All => true,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum Timestamp {
    #[default]
    Modified,
    Accessed,
    Changed,
}

impl Timestamp {
    pub fn select(self, info: &Stat) -> Timespec {
        match self {
            Self::Modified => info.st_mtim,
            Self::Accessed => info.st_atim,
            Self::Changed => info.st_ctim,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub enum Sort {
    #[default]
    Name,
    Size,
    Time,
    DirectoryOrder,
}

impl Sort {
    pub fn compare(self, time: Timestamp, left: (&[u8], &Stat), right: (&[u8], &Stat)) -> Ordering {
        let (left_name, left_info) = left;
        let (right_name, right_info) = right;
        let primary = match self {
            Self::Name => Ordering::Equal,
            Self::Size => right_info.st_size.cmp(&left_info.st_size),
            Self::Time => {
                let key = |info| {
                    let stamp = time.select(info);
                    (stamp.tv_sec, stamp.tv_nsec)
                };
                key(right_info).cmp(&key(left_info))
            }
            Self::DirectoryOrder => return Ordering::Equal,
        };
        primary.then_with(|| left_name.cmp(right_name))
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Mark {
    #[default]
    None,
    Directory,
    FileType,
}

impl Mark {
    pub fn suffix(self, mode: u32) -> Option<u8> {
        match (self, mode & S_IFMT) {
            (Self::Directory | Self::FileType, S_IFDIR) => Some(b'/'),
            (Self::FileType, S_IFLNK) => Some(b'@'),
            (Self::FileType, S_IFIFO) => Some(b'|'),
            (Self::FileType, S_IFSOCK) => Some(b'='),
            (Self::FileType, S_IFREG) if mode & 0o111 != 0 => Some(b'*'),
            _ => None,
        }
    }
}

pub fn permissions(mode: u32) -> [u8; 10] {
    let mut text = *b"----------";
    text[0] = match mode & S_IFMT {
        S_IFDIR => b'd',
        S_IFLNK => b'l',
        S_IFIFO => b'p',
        S_IFSOCK => b's',
        S_IFCHR => b'c',
        S_IFBLK => b'b',
        _ => b'-',
    };
    for (position, letter) in b"rwxrwxrwx".iter().copied().enumerate() {
        if mode & (0o400 >> position) != 0 {
            text[position + 1] = letter;
        }
    }
    for (position, bit, letter) in [(3, S_ISUID, b's'), (6, S_ISGID, b's'), (9, S_ISVTX, b't')] {
        if mode & bit != 0 {
            text[position] = if text[position] == b'x' { letter } else { letter.to_ascii_uppercase() };
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_entries_distinguish_dot_from_dotfiles() {
        assert!(!Hidden::Hide.includes(b".profile"));
        assert!(Hidden::AlmostAll.includes(b".profile"));
        assert!(!Hidden::AlmostAll.includes(b".."));
        assert!(Hidden::All.includes(b".."));
    }

    #[test]
    fn time_order_uses_nanoseconds_and_byte_order_for_ties() {
        let mut first = Stat::default();
        let mut later = first;
        first.st_mtim = Timespec::new(10, 1);
        later.st_mtim = Timespec::new(10, 2);
        assert_eq!(Sort::Time.compare(Timestamp::Modified, (b"a", &first), (b"z", &later)), Ordering::Greater);
        assert_eq!(Sort::Time.compare(Timestamp::Accessed, (b"a", &first), (b"z", &later)), Ordering::Less);
    }

    #[test]
    fn file_marks_and_special_mode_bits() {
        assert_eq!(Mark::FileType.suffix(S_IFREG | 0o755), Some(b'*'));
        assert_eq!(Mark::FileType.suffix(S_IFLNK), Some(b'@'));
        assert_eq!(Mark::Directory.suffix(S_IFLNK), None);
        assert_eq!(&permissions(S_IFDIR | 0o7744), b"drwsr-Sr-T");
    }
}
