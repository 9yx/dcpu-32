//! Portable LC_COLLATE weights and shared byte and wide comparison.

use core::{cmp::Ordering, ffi::CStr, mem::MaybeUninit};
use super::{LocaleCodeset, RECORD_MAX, write_parts};

mod reverse;

pub const COLLATE_CATEGORY: &[u8] = b"LC_COLLATE";
pub const MAX_LEVELS: usize = 8;
pub const BACKWARD: u8 = 1;
pub const POSITION: u8 = 2;
pub const MAX_RANK: u16 = (RECORD_MAX / 4) as u16;
pub const UNIQUE: u16 = 1 << 15;
const MAGIC: &[u8] = b"DCPU32-LOCALE\x01L";
const WITH_CONTRACTIONS: &[u8] = b"DCPU32-LOCALE\x02L";
const INVALID: u32 = 0x11_0000;
const KEY_BASE: u32 = 254;

#[derive(Clone, Copy)]
pub struct CollationRecord<'a> {
    codeset: LocaleCodeset,
    flags: &'a [u8],
    undefined: &'a [u8],
    entries: &'a [u8],
    contraction_offsets: &'a [u8],
    contractions: &'a [u8],
}

pub fn read_record(record: &[u8]) -> Option<CollationRecord<'_>> {
    if record.len() > RECORD_MAX { return None; }
    let extended = record.starts_with(WITH_CONTRACTIONS);
    let tail = record.strip_prefix(if extended { WITH_CONTRACTIONS } else { MAGIC })?;
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let codeset = LocaleCodeset::named(name.to_bytes())?;
    let (&count, tail) = tail[name.to_bytes_with_nul().len()..].split_first()?;
    let count = usize::from(count);
    if count > MAX_LEVELS { return None; }
    let (flags, tail) = tail.split_at_checked(count)?;
    let (undefined, tail) = tail.split_at_checked(count * 2)?;
    let stride = 4 + count * 2;
    let (entries, contraction_offsets, contractions) = if extended {
        let (counts, tail) = tail.split_at_checked(4)?;
        let (entries, tail) = tail.split_at_checked(usize::from(weight(counts)) * stride)?;
        let (offsets, contractions) = tail.split_at_checked(usize::from(weight(&counts[2..])) * 2)?;
        if count == 0 || offsets.is_empty() { return None; }
        (entries, offsets, contractions)
    } else {
        (tail, &[][..], &[][..])
    };
    if flags.iter().any(|flag| flag & !(BACKWARD | POSITION) != 0)
        || entries.len() % stride != 0 || count == 0 && !entries.is_empty()
        || undefined.chunks_exact(2).any(|bytes| {
            let value = weight(bytes);
            value == UNIQUE || (value & !UNIQUE) > MAX_RANK
        })
    {
        return None;
    }
    let mut previous = None;
    for row in entries.chunks_exact(stride) {
        let scalar = scalar(row);
        let ch = char::from_u32(scalar)?;
        if previous.is_some_and(|last| last >= scalar) || !codeset.represents(ch.encode_utf8(&mut [0; 4]))
            || row[4..].chunks_exact(2).any(|bytes| weight(bytes) > MAX_RANK)
        {
            return None;
        }
        previous = Some(scalar);
    }
    let mut previous = None;
    let mut end = 0;
    for offset in contraction_offsets.chunks_exact(2) {
        if usize::from(weight(offset)) != end { return None; }
        let (text, weights) = contraction(contractions.get(end..)?, count)?;
        if text.chars().count() < 2 || text.contains('\0')
            || previous.is_some_and(|last| last >= text) || !codeset.represents(text)
            || weights.chunks_exact(2).any(|bytes| weight(bytes) > MAX_RANK)
        {
            return None;
        }
        previous = Some(text);
        end += 2 + text.len() + weights.len();
    }
    if end != contractions.len() { return None; }
    Some(CollationRecord { codeset, flags, undefined, entries, contraction_offsets, contractions })
}

pub fn write_record<'a, 'text>(
    codeset: LocaleCodeset, flags: &[u8], undefined: &[u16],
    rows: impl ExactSizeIterator<Item = (char, [u16; MAX_LEVELS])>,
    contractions: impl ExactSizeIterator<Item = (&'text str, [u16; MAX_LEVELS])>, output: &'a mut [u8],
) -> Option<&'a [u8]> {
    if flags.len() > MAX_LEVELS || flags.len() != undefined.len() { return None; }
    let extended = contractions.len() != 0;
    let magic = if extended { WITH_CONTRACTIONS } else { MAGIC };
    let mut length = write_parts(output, &[magic, codeset.name(), b"\0", &[flags.len() as u8], flags])?.len();
    for &value in undefined {
        output.get_mut(length..length + 2)?.copy_from_slice(&value.to_le_bytes());
        length += 2;
    }
    if extended {
        let rows = u16::try_from(rows.len()).ok()?.to_le_bytes();
        let contractions = u16::try_from(contractions.len()).ok()?.to_le_bytes();
        length += write_parts(output.get_mut(length..)?, &[&rows, &contractions])?.len();
    }
    for (character, weights) in rows {
        output.get_mut(length..length + 4)?.copy_from_slice(&(character as u32).to_le_bytes());
        length += 4;
        for value in &weights[..flags.len()] {
            output.get_mut(length..length + 2)?.copy_from_slice(&value.to_le_bytes());
            length += 2;
        }
    }
    let directory = length;
    length += contractions.len().checked_mul(2)?;
    let start = length;
    for (index, (text, weights)) in contractions.enumerate() {
        let slot = directory + index * 2;
        let offset = u16::try_from(length - start).ok()?.to_le_bytes();
        output.get_mut(slot..slot + 2)?.copy_from_slice(&offset);
        let size = u16::try_from(text.len()).ok()?.to_le_bytes();
        length += write_parts(output.get_mut(length..)?, &[&size, text.as_bytes()])?.len();
        for value in &weights[..flags.len()] {
            output.get_mut(length..length + 2)?.copy_from_slice(&value.to_le_bytes());
            length += 2;
        }
    }
    let record = &output[..length];
    read_record(record)?;
    Some(record)
}

fn scalar(row: &[u8]) -> u32 {
    u32::from_le_bytes(row[..4].try_into().unwrap())
}

fn weight(bytes: &[u8]) -> u16 {
    u16::from_le_bytes(bytes[..2].try_into().unwrap())
}

fn contraction(bytes: &[u8], levels: usize) -> Option<(&str, &[u8])> {
    let (size, bytes) = bytes.split_at_checked(2)?;
    let (text, tail) = bytes.split_at_checked(usize::from(weight(size)))?;
    Some((core::str::from_utf8(text).ok()?, tail.get(..levels * 2)?))
}

impl<'a> CollationRecord<'a> {
    fn contraction_at(self, index: usize) -> (&'a str, &'a [u8]) {
        let offset = usize::from(weight(&self.contraction_offsets[index * 2..]));
        let bytes = &self.contractions[offset..];
        let length = usize::from(weight(bytes));
        let end = 2 + length;
        // The record reader validated every directory entry and its UTF-8.
        let text = unsafe { core::str::from_utf8_unchecked(&bytes[2..end]) };
        (text, &bytes[end..end + self.flags.len() * 2])
    }

    fn forward_rank<I: Iterator<Item = u32> + Clone>(self, units: &mut I, level: usize) -> Option<u32> {
        let first = units.next()?;
        if self.contractions.is_empty() { return Some(self.rank(first, level)); }
        let mut low = 0;
        let mut high = self.contraction_offsets.len() / 2;
        let first_scalar = |text: &str| text.chars().next().unwrap() as u32;
        while low < high {
            let mid = low + (high - low) / 2;
            if first_scalar(self.contraction_at(mid).0) < first {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let mut matched = None;
        // A longer match follows its shorter prefix in the sorted directory.
        for index in low..self.contraction_offsets.len() / 2 {
            let (text, weights) = self.contraction_at(index);
            let mut chars = text.chars();
            if chars.next().unwrap() as u32 != first { break; }
            let mut tail = units.clone();
            if chars.all(|ch| tail.next() == Some(ch as u32)) {
                matched = Some((tail, weights));
            }
        }
        if let Some((tail, weights)) = matched {
            *units = tail;
            Some(u32::from(weight(&weights[level * 2..])) << 21)
        } else {
            Some(self.rank(first, level))
        }
    }

    fn rank(self, character: u32, level: usize) -> u32 {
        let stride = 4 + self.flags.len() * 2;
        let (mut low, mut high) = (0, self.entries.len() / stride);
        while low < high {
            let mid = low + (high - low) / 2;
            let row = &self.entries[mid * stride..][..stride];
            match scalar(row).cmp(&character) {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return u32::from(weight(&row[4 + level * 2..])) << 21,
            }
        }
        let raw = weight(&self.undefined[level * 2..]);
        let rank = u32::from(raw & !UNIQUE) << 21;
        if raw & UNIQUE == 0 { return rank; }
        let ordinal = if self.codeset.name() == b"UTF-8" {
            character
        } else {
            char::from_u32(character).and_then(|ch| self.codeset.charmap().encode_byte(ch))
                .map_or(character + 256, u32::from)
        };
        rank | ordinal
    }

    fn ranks<I: DoubleEndedIterator<Item = u32> + Clone>(
        self, mut units: I, level: usize, backward: bool,
    ) -> impl Iterator<Item = u32> + Clone + use<'a, I> {
        core::iter::from_fn(move || {
            if backward {
                units.next_back().map(|unit| self.rank(unit, level))
            } else {
                self.forward_rank(&mut units, level)
            }
        })
    }

    fn compare<I: DoubleEndedIterator<Item = u32> + Clone>(self, left: I, right: I) -> Ordering {
        for (level, &flags) in self.flags.iter().enumerate() {
            let backward = flags & BACKWARD != 0;
            let left = self.ranks(left.clone(), level, backward && self.contractions.is_empty());
            let right = self.ranks(right.clone(), level, backward && self.contractions.is_empty());
            let comparison = if backward && !self.contractions.is_empty() {
                positioned(reverse::ranks(left), flags).cmp(positioned(reverse::ranks(right), flags))
            } else {
                positioned(left, flags).cmp(positioned(right, flags))
            };
            if comparison != Ordering::Equal { return comparison; }
        }
        Ordering::Equal
    }

    pub fn compare_bytes(self, left: &[u8], right: &[u8]) -> Ordering {
        if self.flags.is_empty() { return left.cmp(right); }
        self.compare(Bytes { codeset: self.codeset, input: left }, Bytes { codeset: self.codeset, input: right })
    }

    pub fn compare_wide(self, left: &[i32], right: &[i32]) -> Ordering {
        if self.flags.is_empty() { return left.cmp(right); }
        self.compare(left.iter().map(wide_scalar), right.iter().map(wide_scalar))
    }

    fn key<I: DoubleEndedIterator<Item = u32> + Clone, T: From<u8>>(
        self, input: I, output: &mut [MaybeUninit<T>],
    ) -> usize {
        let mut length = 0usize;
        let mut append = |byte: u8| {
            if let Some(slot) = output.get_mut(length) { slot.write(T::from(byte)); }
            length = length.saturating_add(1);
        };
        for (level, &flags) in self.flags.iter().enumerate() {
            if level != 0 { append(1); }
            let backward = flags & BACKWARD != 0;
            let ranks = self.ranks(input.clone(), level, backward && self.contractions.is_empty());
            if backward && !self.contractions.is_empty() {
                append_ranks(positioned(reverse::ranks(ranks), flags), &mut append);
            } else {
                append_ranks(positioned(ranks, flags), &mut append);
            }
        }
        let result = length;
        if let Some(slot) = output.get_mut(result) { slot.write(T::from(0)); }
        result
    }

    pub fn byte_key(self, input: &[u8], output: &mut [MaybeUninit<u8>]) -> usize {
        if self.flags.is_empty() { return raw_key(input, output); }
        self.key(Bytes { codeset: self.codeset, input }, output)
    }

    pub fn wide_key(self, input: &[i32], output: &mut [MaybeUninit<i32>]) -> usize {
        if self.flags.is_empty() { return raw_key(input, output); }
        self.key(input.iter().map(wide_scalar), output)
    }
}

fn append_ranks(ranks: impl Iterator<Item = u32>, append: &mut impl FnMut(u8)) {
    for mut rank in ranks {
        let mut bytes = [0; 5];
        for byte in bytes.iter_mut().rev() {
            *byte = (rank % KEY_BASE) as u8 + 2;
            rank /= KEY_BASE;
        }
        for byte in bytes { append(byte); }
    }
}

fn positioned(mut ranks: impl Iterator<Item = u32>, flags: u8) -> impl Iterator<Item = u32> {
    let mut pending = None;
    core::iter::from_fn(move || {
        if let Some(rank) = pending.take() { return Some(rank); }
        let mut gap = 1u32;
        loop {
            let rank = ranks.next()?;
            if rank == 0 {
                gap = gap.saturating_add(1);
            } else if flags & POSITION != 0 {
                pending = Some(rank);
                return Some(gap);
            } else {
                return Some(rank);
            }
        }
    })
}

fn raw_key<T: Copy + From<u8>>(input: &[T], output: &mut [MaybeUninit<T>]) -> usize {
    for (slot, &unit) in output.iter_mut().zip(input) { slot.write(unit); }
    if let Some(slot) = output.get_mut(input.len()) { slot.write(T::from(0)); }
    input.len()
}

fn wide_scalar(value: &i32) -> u32 {
    char::from_u32(*value as u32).unwrap_or(char::REPLACEMENT_CHARACTER) as u32
}

#[derive(Clone, Copy)]
struct Bytes<'a> {
    codeset: LocaleCodeset,
    input: &'a [u8],
}

impl Iterator for Bytes<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let (&first, rest) = self.input.split_first()?;
        if let Some((ch, size)) = self.codeset.decode_first(self.input) {
            self.input = &self.input[size..];
            Some(ch as u32)
        } else {
            self.input = rest;
            Some(INVALID + u32::from(first))
        }
    }
}

impl DoubleEndedIterator for Bytes<'_> {
    fn next_back(&mut self) -> Option<u32> {
        let (&last, rest) = self.input.split_last()?;
        let mut start = rest.len();
        if self.codeset.name() == b"UTF-8" {
            let earliest = self.input.len().saturating_sub(4);
            while start > earliest && self.input[start] & 0xc0 == 0x80 { start -= 1; }
        }
        if let Some((ch, size)) = self.codeset.decode_first(&self.input[start..]) {
            if start + size == self.input.len() {
                self.input = &self.input[..start];
                return Some(ch as u32);
            }
        }
        self.input = rest;
        Some(INVALID + u32::from(last))
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn comparison_matches_keys_for_backward_position_and_ignored_weights() {
        let mut bytes = [0; RECORD_MAX];
        let weights = |first, second| [first, second, 0, 0, 0, 0, 0, 0];
        let record = write_record(
            LocaleCodeset::named(b"UTF-8").unwrap(), &[0, BACKWARD | POSITION], &[5, 5 | UNIQUE],
            [('-', weights(0, 0)), ('a', weights(1, 2)), ('b', weights(2, 4)), ('ä', weights(1, 3))].into_iter(),
            core::iter::empty(), &mut bytes,
        ).and_then(read_record).unwrap();

        let key = |input: &[u8]| {
            let mut output = [MaybeUninit::uninit(); 64];
            let length = record.byte_key(input, &mut output);
            assert_eq!(unsafe { output[length].assume_init() }, 0);
            output[..length].iter().map(|byte| unsafe { byte.assume_init() }).collect::<std::vec::Vec<_>>()
        };
        let wide = |input: &str| input.chars().map(|ch| ch as i32).collect::<std::vec::Vec<_>>();
        let wide_key = |input: &[i32]| {
            let mut output = [MaybeUninit::uninit(); 64];
            let length = record.wide_key(input, &mut output);
            assert_eq!(unsafe { output[length].assume_init() }, 0);
            output[..length].iter().map(|unit| unsafe { unit.assume_init() }).collect::<std::vec::Vec<_>>()
        };

        assert_eq!(record.compare_bytes("äa".as_bytes(), "aä".as_bytes()), Ordering::Less);
        assert_eq!(record.compare_bytes(b"a-", "ä".as_bytes()), Ordering::Greater);
        assert_eq!(record.compare_bytes(b"-a", b"a"), Ordering::Equal);
        assert_eq!(record.compare_bytes(b"x", b"y"), Ordering::Less);

        for left in ["", "-", "a", "ä", "-a", "a-", "aä", "äa", "aa", "b", "y", "x", "🌿"] {
            for right in ["", "-", "äa", "aä", "b", "-a", "a-", "y", "🌿"] {
                let left_wide = wide(left);
                let right_wide = wide(right);
                let order = record.compare_bytes(left.as_bytes(), right.as_bytes());
                assert_eq!(key(left.as_bytes()).cmp(&key(right.as_bytes())), order);
                assert_eq!(record.compare_wide(&left_wide, &right_wide), order);
                assert_eq!(wide_key(&left_wide).cmp(&wide_key(&right_wide)), order);
                assert_eq!(record.byte_key(left.as_bytes(), &mut []), key(left.as_bytes()).len());
            }
        }
    }

    #[test]
    fn contractions_use_longest_prefix_before_reversing() {
        let mut bytes = [0; RECORD_MAX];
        let weights = |rank| [rank, 0, 0, 0, 0, 0, 0, 0];
        let record = write_record(
            LocaleCodeset::named(b"UTF-8").unwrap(), &[BACKWARD], &[6],
            [('a', weights(1)), ('ç', weights(5))].into_iter(),
            [("aa", weights(4)), ("aaa", weights(3)), ("ça", weights(2))].into_iter(), &mut bytes,
        ).and_then(read_record).unwrap();

        // "aaaa" is segmented as "aaa", "a" before the backward level starts.
        for (left, right) in [("aaaa", "aaa"), ("aaa", "aa"), ("ça", "aaa")] {
            assert_eq!(record.compare_bytes(left.as_bytes(), right.as_bytes()), Ordering::Less);
            let wide = |text: &str| text.chars().map(|ch| ch as i32).collect::<std::vec::Vec<_>>();
            assert_eq!(record.compare_wide(&wide(left), &wide(right)), Ordering::Less);
            let key = |text: &str| {
                let mut output = [MaybeUninit::uninit(); 24];
                let len = record.byte_key(text.as_bytes(), &mut output);
                output[..len].iter().map(|byte| unsafe { byte.assume_init() }).collect::<std::vec::Vec<_>>()
            };
            assert!(key(left) < key(right));
        }
        assert!(reverse::ranks(0..257).eq((0..257).rev()));
    }

    #[test]
    fn contraction_directory_rejects_unsorted_and_duplicate_sequences() {
        let codeset = LocaleCodeset::named(b"UTF-8").unwrap();
        let mut bytes = [0; RECORD_MAX];
        for text in [["ab", "aa"], ["ab", "ab"], ["ab", "z"]] {
            assert!(write_record(
                codeset, &[0], &[1], core::iter::empty(),
                text.into_iter().map(|sequence| (sequence, [1; MAX_LEVELS])), &mut bytes,
            ).is_none());
        }
    }

    #[test]
    fn invalid_weight_cannot_wrap_into_another_rank() {
        let mut bytes = [0; RECORD_MAX];
        assert!(write_record(
            LocaleCodeset::named(b"UTF-8").unwrap(), &[0], &[MAX_RANK + 1], core::iter::empty(), core::iter::empty(), &mut bytes,
        ).is_none());
    }
}
