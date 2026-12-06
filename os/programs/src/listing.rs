//! Ordering, selection and file marks for the `ls` utility.
use core::cmp::Ordering;
use dcpu32_user::stat::{
    Stat, Timespec, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFMT, S_IFREG, S_IFSOCK,
    S_ISGID, S_ISUID, S_ISVTX,
};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Layout {
    #[default]
    Lines,
    Columns,
    Across,
    Commas,
    Long,
}

impl Layout {
    pub fn uses_width(self) -> bool {
        matches!(self, Self::Columns | Self::Across | Self::Commas)
    }
}

#[derive(Clone, Copy)]
pub struct NameCharacter {
    pub bytes: usize,
    /// A column count for a printable character, including a zero-width mark.
    pub columns: Option<usize>,
}

impl NameCharacter {
    pub const UNDECODED: Self = Self { bytes: 1, columns: None };
}

pub type NameDecoder<'a> = dyn Fn(&[u8]) -> Option<NameCharacter> + 'a;

pub fn display_name(name: &[u8], quote: bool, decode: &NameDecoder<'_>, mut emit: impl FnMut(&[u8])) -> usize {
    let mut width = 0usize;
    let mut offset = 0;
    let mut copied = 0;
    while offset < name.len() {
        let character = decode(&name[offset..]).unwrap_or(NameCharacter::UNDECODED);
        let next = offset + character.bytes;
        if quote && character.columns.is_none() {
            emit(&name[copied..offset]);
            emit(b"?");
            copied = next;
        }
        width = width.saturating_add(character.columns.unwrap_or(1));
        offset = next;
    }
    emit(&name[copied..]);
    width
}

#[derive(Clone, Copy)]
pub struct Grid {
    count: usize,
    columns: usize,
    pub rows: usize,
    pub stride: usize,
    across: bool,
}

impl Grid {
    pub fn new(count: usize, longest: usize, width: usize, across: bool) -> Self {
        let stride = longest.saturating_add(2);
        let columns = count.max(1).min((width.saturating_add(2) / stride).max(1));
        Self { count, columns, rows: count.div_ceil(columns), stride, across }
    }

    pub fn row(self, row: usize) -> impl Iterator<Item = usize> {
        (0..self.columns).map(move |column| {
            if self.across { row * self.columns + column } else { column * self.rows + row }
        }).take_while(move |&index| index < self.count)
    }
}

pub fn block_units(sectors: u64, kibibytes: bool) -> u64 {
    if kibibytes { sectors.div_ceil(2) } else { sectors }
}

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
    pub fn compare(
        self, time: Timestamp, left: (&[u8], &Stat), right: (&[u8], &Stat),
        collate: &impl Fn(&[u8], &[u8]) -> Ordering,
    ) -> Ordering {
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
        primary.then_with(|| collate(left_name, right_name)).then_with(|| left_name.cmp(right_name))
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
    fn grid_orders_entries_in_both_directions_without_empty_cells() {
        let down = Grid::new(5, 3, 13, false);
        let across = Grid::new(5, 3, 13, true);
        assert_eq!(down.rows, 2);
        assert!(down.row(0).eq([0, 2, 4]));
        assert!(down.row(1).eq([1, 3]));
        assert!(across.row(0).eq([0, 1, 2]));
        assert!(across.row(1).eq([3, 4]));
        assert_eq!(Grid::new(4, 20, 1, true).rows, 4);
        assert_eq!(Grid::new(0, 0, 80, false).rows, 0);
        assert_eq!(Grid::new(2, usize::MAX, usize::MAX, true).rows, 2);
    }

    #[test]
    fn block_units_round_odd_sector_counts_up_in_kibibytes() {
        assert_eq!(block_units(0, true), 0);
        assert_eq!(block_units(1, true), 1);
        assert_eq!(block_units(3, true), 2);
        assert_eq!(block_units(3, false), 3);
    }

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
        let collate = |_: &[u8], _: &[u8]| Ordering::Equal;
        assert_eq!(Sort::Time.compare(Timestamp::Modified, (b"a", &first), (b"z", &later), &collate), Ordering::Greater);
        assert_eq!(Sort::Time.compare(Timestamp::Accessed, (b"a", &first), (b"z", &later), &collate), Ordering::Less);
    }

    #[test]
    fn file_marks_and_special_mode_bits() {
        assert_eq!(Mark::FileType.suffix(S_IFREG | 0o755), Some(b'*'));
        assert_eq!(Mark::FileType.suffix(S_IFLNK), Some(b'@'));
        assert_eq!(Mark::Directory.suffix(S_IFLNK), None);
        assert_eq!(&permissions(S_IFDIR | 0o7744), b"drwsr-Sr-T");
    }
}
