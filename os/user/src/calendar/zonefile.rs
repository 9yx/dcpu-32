//! Checked, allocation-free access to a TZif transition table (RFC 9636).

use super::TZNAME_MAX;

type LocalTime<'a> = (i64, &'a str, bool);

struct Header {
    version: u8,
    ut: usize,
    standard: usize,
    leaps: usize,
    times: usize,
    types: usize,
    names: usize,
}

impl Header {
    fn parse(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let header = bytes.get(..44)?;
        let version = header[4];
        if &header[..4] != b"TZif" || !matches!(version, 0 | b'2'..=b'4') {
            return None;
        }
        let count = |offset| {
            let field: [u8; 4] = header[offset..offset + 4].try_into().unwrap();
            usize::try_from(u32::from_be_bytes(field)).ok()
        };
        let header = Self {
            version,
            ut: count(20)?,
            standard: count(24)?,
            leaps: count(28)?,
            times: count(32)?,
            types: count(36)?,
            names: count(40)?,
        };
        if !(1..=256).contains(&header.types) || header.names == 0
            || (header.standard != 0 && header.standard != header.types)
            || (header.ut != 0 && header.ut != header.types)
        {
            return None;
        }
        Some((header, &bytes[44..]))
    }

    fn block_len(&self, width: usize) -> Option<usize> {
        self.times.checked_mul(width + 1)?
            .checked_add(self.types * 6)?
            .checked_add(self.names)?
            .checked_add(self.leaps.checked_mul(width + 4)?)?
            .checked_add(self.standard + self.ut)
    }
}

pub(super) struct Tzif<'a> {
    times: &'a [u8],
    indices: &'a [u8],
    records: &'a [u8],
    names: &'a [u8],
    width: usize,
    pub(super) footer: &'a [u8],
}

impl<'a> Tzif<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (header, bytes) = Header::parse(bytes)?;
        let (header, bytes, width) = if header.version == 0 {
            (header, bytes, 4)
        } else {
            let (second, bytes) = Header::parse(bytes.get(header.block_len(4)?..)?)?;
            if second.version != header.version {
                return None;
            }
            (second, bytes, 8)
        };
        // This calendar counts POSIX seconds, so use the IANA data compiled
        // without leap records. A leap-aware file uses a different time scale.
        if header.leaps != 0 {
            return None;
        }
        let (block, tail) = bytes.split_at_checked(header.block_len(width)?)?;
        let (times, block) = block.split_at(header.times * width);
        let (indices, block) = block.split_at(header.times);
        let (records, block) = block.split_at(header.types * 6);
        let (names, flags) = block.split_at(header.names);
        let footer = if width == 4 {
            if !tail.is_empty() {
                return None;
            }
            &[][..]
        } else {
            tail.strip_prefix(b"\n")?.strip_suffix(b"\n")?
        };
        let table = Self { times, indices, records, names, width, footer };
        if names.last() != Some(&0)
            || flags.iter().any(|&value| value > 1)
            || indices.iter().any(|&index| usize::from(index) >= header.types)
            || times.chunks_exact(width).map(timestamp).zip(times.chunks_exact(width).skip(1).map(timestamp))
                .any(|(before, after)| before >= after)
            || records.chunks_exact(6).any(|record| table.local_type(record).is_none())
        {
            return None;
        }
        Some(table)
    }

    fn local_type(&self, record: &[u8]) -> Option<LocalTime<'a>> {
        let east = i32::from_be_bytes(record[..4].try_into().unwrap());
        if east == i32::MIN || record[4] > 1 {
            return None;
        }
        let bytes = self.names.get(usize::from(record[5])..)?;
        let name = bytes.split(|&byte| byte == 0).next()?;
        if name.len() > TZNAME_MAX {
            return None;
        }
        Some((-i64::from(east), core::str::from_utf8(name).ok()?, record[4] == 1))
    }

    fn record(&self, index: u8) -> LocalTime<'a> {
        let start = usize::from(index) * 6;
        self.local_type(&self.records[start..start + 6]).expect("validated local time type")
    }

    fn transition(&self, index: usize) -> i64 {
        let start = index * self.width;
        timestamp(&self.times[start..start + self.width])
    }

    pub(super) fn after_last_transition(&self, utc: i64) -> bool {
        self.indices.len().checked_sub(1).is_none_or(|last| utc > self.transition(last))
    }

    pub(super) fn at(&self, utc: i64) -> LocalTime<'a> {
        let mut start = 0;
        let mut end = self.indices.len();
        while start < end {
            let middle = start + (end - start) / 2;
            if self.transition(middle) <= utc {
                start = middle + 1;
            } else {
                end = middle;
            }
        }
        self.record(start.checked_sub(1).map_or(0, |index| self.indices[index]))
    }

    #[cfg(target_arch = "dcpu32")]
    pub(super) fn designation(&self, name: &str) -> Option<&'a core::ffi::CStr> {
        let start = name.as_ptr().addr().checked_sub(self.names.as_ptr().addr())?;
        let end = start.checked_add(name.len())?.checked_add(1)?;
        core::ffi::CStr::from_bytes_with_nul(self.names.get(start..end)?).ok()
    }

    pub(super) fn types(&self) -> impl Iterator<Item = LocalTime<'a>> + '_ {
        self.records.chunks_exact(6).filter_map(|record| self.local_type(record))
    }

    pub(super) fn latest(&self) -> impl Iterator<Item = LocalTime<'a>> + '_ {
        self.indices.iter().rev().copied().chain(core::iter::once(0)).map(|index| self.record(index))
    }

    pub(super) fn gap(&self, local: i64) -> Option<(LocalTime<'a>, LocalTime<'a>)> {
        let mut before = self.record(0);
        for (index, &kind) in self.indices.iter().enumerate() {
            let after = self.record(kind);
            let transition = i128::from(self.transition(index));
            let local = i128::from(local);
            if transition - i128::from(before.0) <= local && local < transition - i128::from(after.0) {
                return Some((before, after));
            }
            before = after;
        }
        None
    }
}

fn timestamp(bytes: &[u8]) -> i64 {
    if bytes.len() == 4 {
        i64::from(i32::from_be_bytes(bytes.try_into().unwrap()))
    } else {
        i64::from_be_bytes(bytes.try_into().unwrap())
    }
}

#[cfg(test)]
mod tests {
    use crate::calendar::{days_from_civil, TimeZone, SECONDS_PER_DAY};

    fn header(version: u8, times: u32) -> [u8; 44] {
        let mut bytes = [0; 44];
        bytes[..4].copy_from_slice(b"TZif");
        bytes[4] = version;
        bytes[32..36].copy_from_slice(&times.to_be_bytes());
        bytes[39] = 2;
        bytes[43] = 8;
        bytes
    }

    fn fixture() -> [u8; 138] {
        let mut bytes = [0; 138];
        bytes[..44].copy_from_slice(&header(b'3', 0));
        bytes[56..64].copy_from_slice(b"OLD\0DST\0");
        bytes[64..108].copy_from_slice(&header(b'3', 1));
        bytes[108..116].copy_from_slice(&4_500_000_000_i64.to_be_bytes());
        bytes[116] = 1;
        bytes[123..127].copy_from_slice(&3600_i32.to_be_bytes());
        bytes[127] = 1;
        bytes[128] = 4;
        bytes[129..137].copy_from_slice(b"OLD\0DST\0");
        bytes[137] = b'\n';
        bytes
    }

    #[test]
    fn history_uses_type_zero_then_the_64_bit_transitions_and_footer() {
        let mut bytes = fixture();
        let rules = b"NEW0DST-1,M3.2.0,M11.1.0\n";
        let mut with_footer = [0; 138 + b"NEW0DST-1,M3.2.0,M11.1.0\n".len()];
        with_footer[..138].copy_from_slice(&bytes);
        with_footer[138..].copy_from_slice(rules);
        let zone = TimeZone::from_tzif(&with_footer).unwrap();
        assert_eq!(zone.at(4_499_999_999), (0, "OLD", false));
        assert_eq!(zone.at(4_500_000_000), (-3600, "DST", true));
        assert_eq!(zone.at(days_from_civil(2200, 1, 1) * SECONDS_PER_DAY), (0, "NEW", false));

        assert_eq!(zone.to_utc(4_500_000_001), None);
        assert_eq!(zone.resolve_wall_time(4_500_000_001, None), Some(4_500_000_001));
        assert_eq!(zone.to_utc(4_500_003_600), Some(4_500_000_000));

        bytes[136] = b'X';
        assert!(TimeZone::from_tzif(&bytes).is_none());
    }

    #[test]
    fn repeated_wall_time_can_select_either_side_of_a_transition() {
        let mut bytes = fixture();
        bytes[117..121].copy_from_slice(&3600_i32.to_be_bytes());
        bytes[121] = 1;
        bytes[123..128].fill(0);
        let mut with_footer = [0; 139];
        with_footer[..138].copy_from_slice(&bytes);
        with_footer[138] = b'\n';
        let zone = TimeZone::from_tzif(&with_footer).unwrap();
        let local = 4_500_000_001;
        assert_eq!(zone.to_utc(local), Some(local - 3600));
        assert_eq!(zone.resolve_wall_time(local, Some(true)), Some(local - 3600));
        assert_eq!(zone.resolve_wall_time(local, Some(false)), Some(local));
    }

    #[test]
    fn malformed_counts_indices_and_truncations_are_rejected() {
        let mut bytes = fixture();
        let mut valid = [0; 139];
        valid[..138].copy_from_slice(&bytes);
        valid[138] = b'\n';
        assert!(TimeZone::from_tzif(&valid).is_some());
        for len in 0..valid.len() {
            assert!(TimeZone::from_tzif(&valid[..len]).is_none());
        }

        bytes[116] = 2;
        valid[..138].copy_from_slice(&bytes);
        assert!(TimeZone::from_tzif(&valid).is_none());
        bytes[96..100].copy_from_slice(&u32::MAX.to_be_bytes());
        valid[..138].copy_from_slice(&bytes);
        assert!(TimeZone::from_tzif(&valid).is_none());
    }
}
