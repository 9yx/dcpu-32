//! Portable LC_COLLATE weights and shared byte and wide comparison.

use core::{cmp::Ordering, ffi::CStr, mem::MaybeUninit};
use super::{LocaleCodeset, RECORD_MAX, write_parts};

mod ranges;
mod reverse;
#[cfg(any(test, any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))))]
mod equivalents;
pub use ranges::{RangeWeights, encoded_ordinal, max_encoded_ordinal};

pub const COLLATE_CATEGORY: &[u8] = b"LC_COLLATE";
pub const MAX_LEVELS: usize = 8;
pub const BACKWARD: u8 = 1;
pub const POSITION: u8 = 2;
pub const MAX_RANK: u16 = (RECORD_MAX / 4) as u16;
pub const RANK_SHIFT: u32 = 21;
pub const EXPANSION: u16 = 1 << 14;
pub const UNIQUE: u16 = 1 << 15;
const MAGIC: &[u8] = b"DCPU32-LOCALE\x01L";
const WITH_CONTRACTIONS: &[u8] = b"DCPU32-LOCALE\x02L";
const WITH_EXPANSIONS: &[u8] = b"DCPU32-LOCALE\x03L";
const WITH_RANGES: &[u8] = b"DCPU32-LOCALE\x04L";
const WITH_INPUT_CODESET: &[u8] = b"DCPU32-LOCALE\x05L";
const BUILTIN_MAGIC: &[u8] = b"DCPU32-LOCALE\x01O";
const INVALID: u32 = 0x11_0000;
const KEY_BASE: u32 = 254;

#[derive(Clone, Copy)]
pub enum UnicodeOrder { Root, Russian }

#[derive(Clone, Copy)]
pub(crate) enum BuiltinOrder {
    Byte,
    Unicode(UnicodeOrder, LocaleCodeset),
}

impl BuiltinOrder {
    pub(crate) fn codeset(self) -> LocaleCodeset {
        match self {
            Self::Byte => LocaleCodeset::UTF8,
            Self::Unicode(_, codeset) => codeset,
        }
    }
}

pub(crate) fn read_builtin_record(record: &[u8]) -> Option<BuiltinOrder> {
    match record.strip_prefix(BUILTIN_MAGIC)? {
        b"B" => Some(BuiltinOrder::Byte),
        [kind @ (b'R' | b'U'), name @ ..] => {
            let order = if *kind == b'R' { UnicodeOrder::Russian } else { UnicodeOrder::Root };
            let codeset = if name.is_empty() { LocaleCodeset::UTF8 }
                else { LocaleCodeset::named(CStr::from_bytes_with_nul(name).ok()?.to_bytes())? };
            Some(BuiltinOrder::Unicode(order, codeset))
        }
        _ => None,
    }
}

pub(crate) fn write_builtin_record(order: BuiltinOrder, output: &mut [u8]) -> Option<&[u8]> {
    match order {
        BuiltinOrder::Byte => write_parts(output, &[BUILTIN_MAGIC, b"B"]),
        BuiltinOrder::Unicode(order, codeset) => {
            let kind = match order { UnicodeOrder::Russian => b"R", UnicodeOrder::Root => b"U" };
            if codeset.name() == b"UTF-8" {
                write_parts(output, &[BUILTIN_MAGIC, kind])
            } else {
                write_parts(output, &[BUILTIN_MAGIC, kind, codeset.name(), b"\0"])
            }
        }
    }
}

#[derive(Clone, Copy)]
pub struct CollationRecord<'a> {
    codeset: LocaleCodeset,
    weight_codeset: LocaleCodeset,
    flags: &'a [u8],
    undefined: &'a [u8],
    entries: &'a [u8],
    ranges: &'a [u8],
    contraction_offsets: &'a [u8],
    contractions: &'a [u8],
    expansions: &'a [u8],
}

fn split_input_codeset(record: &[u8]) -> Option<(Option<LocaleCodeset>, &[u8])> {
    if record.len() > RECORD_MAX {
        return None;
    }
    let Some(tail) = record.strip_prefix(WITH_INPUT_CODESET) else {
        return Some((None, record));
    };
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let input = LocaleCodeset::named(name.to_bytes())?;
    Some((Some(input), &tail[name.to_bytes_with_nul().len()..]))
}

pub fn read_record(record: &[u8]) -> Option<CollationRecord<'_>> {
    let (input, payload) = split_input_codeset(record)?;
    let mut profile = read_weight_record(payload)?;
    if let Some(input) = input {
        if profile.flags.is_empty() || !profile.representable_in(input) {
            return None;
        }
        profile.codeset = input;
    }
    Some(profile)
}

/// Copy the ordering rules while changing how byte strings are decoded.
pub fn reencode_record<'a>(record: &[u8], codeset: LocaleCodeset, output: &'a mut [u8]) -> Option<&'a [u8]> {
    if let Some(builtin) = read_builtin_record(record) {
        return match builtin {
            BuiltinOrder::Unicode(order, _) => write_builtin_record(BuiltinOrder::Unicode(order, codeset), output),
            BuiltinOrder::Byte => write_parts(output, &[record]),
        };
    }
    let (_, payload) = split_input_codeset(record)?;
    let profile = read_record(record)?;
    if profile.codeset.name() == codeset.name() {
        return write_parts(output, &[record]);
    }
    if profile.weight_codeset.name() == codeset.name() {
        return write_parts(output, &[payload]);
    }
    if profile.flags.is_empty() {
        // A byte-order locale compares the bytes of its selected codeset.
        return write_parts(output, &[MAGIC, codeset.name(), b"\0\0"]);
    }
    if !profile.representable_in(codeset) {
        return None;
    }
    write_parts(output, &[WITH_INPUT_CODESET, codeset.name(), b"\0", payload])
}

fn read_weight_record(record: &[u8]) -> Option<CollationRecord<'_>> {
    let has_ranges = record.starts_with(WITH_RANGES);
    let version = if has_ranges {
        WITH_RANGES
    } else if record.starts_with(WITH_EXPANSIONS) {
        WITH_EXPANSIONS
    } else if record.starts_with(WITH_CONTRACTIONS) {
        WITH_CONTRACTIONS
    } else {
        MAGIC
    };
    let tail = record.strip_prefix(version)?;
    let name = CStr::from_bytes_until_nul(tail).ok()?;
    let codeset = LocaleCodeset::named(name.to_bytes())?;
    let (&count, tail) = tail[name.to_bytes_with_nul().len()..].split_first()?;
    let count = usize::from(count);
    if count > MAX_LEVELS { return None; }
    let (flags, tail) = tail.split_at_checked(count)?;
    let (undefined, tail) = tail.split_at_checked(count * 2)?;
    let (ranges, tail) = if has_ranges {
        let (size, tail) = tail.split_at_checked(2)?;
        let size = usize::from(weight(size));
        if size == 0 { return None; }
        tail.split_at_checked(size * (8 + count * 2))?
    } else {
        (&[][..], tail)
    };
    let word_size = if has_ranges { 4 } else { 2 };
    let (expansions, tail) = if has_ranges || version == WITH_EXPANSIONS {
        let (size, tail) = tail.split_at_checked(2)?;
        let size = usize::from(weight(size));
        if !has_ranges && size == 0 { return None; }
        tail.split_at_checked(size * word_size)?
    } else {
        (&[][..], tail)
    };
    // Mark valid offsets so directory entries cannot refer inside a sequence.
    let mut starts = [0u32; RECORD_MAX / 64];
    let mut index = 0;
    while index < expansions.len() / word_size {
        let (size, data) = expansions[index * word_size..].split_at_checked(word_size)?;
        let size = if has_ranges { scalar(size) } else { u32::from(weight(size)) };
        // A wide sequence can also carry a single reference to a range member.
        let size = usize::try_from(size).ok()?;
        if size < if has_ranges { 1 } else { 2 } { return None; }
        let length = size.checked_mul(word_size)?;
        if data.get(..length)?.chunks_exact(word_size).any(|bytes| {
            if has_ranges {
                let value = scalar(bytes);
                !(1..=u32::from(MAX_RANK)).contains(&(value >> RANK_SHIFT))
                    || (value & ((1 << RANK_SHIFT) - 1)) > max_encoded_ordinal(codeset)
            } else {
                !(1..=MAX_RANK).contains(&weight(bytes))
            }
        }) {
            return None;
        }
        starts[index / 32] |= 1 << (index % 32);
        index += size + 1;
    }
    let valid_weight = |value: u16| {
        if value & EXPANSION == 0 { return value <= MAX_RANK; }
        let index = usize::from(value & !EXPANSION);
        starts.get(index / 32).is_some_and(|bits| bits & (1 << (index % 32)) != 0)
    };
    let stride = 4 + count * 2;
    let (entries, contraction_offsets, contractions) = if count != 0 && version != MAGIC {
        let (counts, tail) = tail.split_at_checked(4)?;
        let (entries, tail) = tail.split_at_checked(usize::from(weight(counts)) * stride)?;
        let (offsets, contractions) = tail.split_at_checked(usize::from(weight(&counts[2..])) * 2)?;
        if version == WITH_CONTRACTIONS && offsets.is_empty() { return None; }
        (entries, offsets, contractions)
    } else {
        (tail, &[][..], &[][..])
    };
    let valid_dynamic_weight = |value: u16| {
        if value & UNIQUE != 0 {
            (1..=MAX_RANK).contains(&(value & !UNIQUE))
        } else {
            valid_weight(value)
        }
    };
    if flags.iter().any(|flag| flag & !(BACKWARD | POSITION) != 0)
        || entries.len() % stride != 0 || count == 0 && (!entries.is_empty() || version != MAGIC)
        || undefined.chunks_exact(2).any(|bytes| !valid_dynamic_weight(weight(bytes)))
    {
        return None;
    }
    let mut previous_end = 0;
    for row in ranges.chunks_exact(8 + count * 2) {
        let start = scalar(row);
        let end = scalar(&row[4..]);
        if start < previous_end || start >= end || end > max_encoded_ordinal(codeset)
            || row[8..].chunks_exact(2).any(|bytes| !valid_dynamic_weight(weight(bytes)))
        {
            return None;
        }
        previous_end = end;
    }
    let mut previous = None;
    for row in entries.chunks_exact(stride) {
        let scalar = scalar(row);
        let ch = char::from_u32(scalar)?;
        if previous.is_some_and(|last| last >= scalar) || !codeset.represents(ch.encode_utf8(&mut [0; 4]))
            || (!ranges.is_empty() && ranges::find(ranges, count, encoded_ordinal(codeset, ch)?).is_some())
            || row[4..].chunks_exact(2).any(|bytes| !valid_weight(weight(bytes)))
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
            || weights.chunks_exact(2).any(|bytes| !valid_weight(weight(bytes)))
        {
            return None;
        }
        previous = Some(text);
        end += 2 + text.len() + weights.len();
    }
    if end != contractions.len() { return None; }
    Some(CollationRecord { codeset, weight_codeset: codeset, flags, undefined, entries, ranges, contraction_offsets, contractions, expansions })
}

pub fn write_record<'a, 'text>(
    codeset: LocaleCodeset, flags: &[u8], undefined: &[u16],
    rows: impl ExactSizeIterator<Item = (char, [u16; MAX_LEVELS])>,
    contractions: impl ExactSizeIterator<Item = (&'text str, [u16; MAX_LEVELS])>,
    expansions: &[u32], ranges: &[RangeWeights], output: &'a mut [u8],
) -> Option<&'a [u8]> {
    if flags.len() > MAX_LEVELS || flags.len() != undefined.len() { return None; }
    let magic = if !ranges.is_empty() {
        WITH_RANGES
    } else if !expansions.is_empty() {
        WITH_EXPANSIONS
    } else if contractions.len() != 0 {
        WITH_CONTRACTIONS
    } else {
        MAGIC
    };
    let mut length = write_parts(output, &[magic, codeset.name(), b"\0", &[flags.len() as u8], flags])?.len();
    for &value in undefined {
        output.get_mut(length..length + 2)?.copy_from_slice(&value.to_le_bytes());
        length += 2;
    }
    if !ranges.is_empty() {
        let count = u16::try_from(ranges.len()).ok()?.to_le_bytes();
        length += write_parts(output.get_mut(length..)?, &[&count])?.len();
        for range in ranges {
            let start = range.start.to_le_bytes();
            let end = range.end.to_le_bytes();
            length += write_parts(output.get_mut(length..)?, &[&start, &end])?.len();
            for rank in &range.weights[..flags.len()] {
                length += write_parts(output.get_mut(length..)?, &[&rank.to_le_bytes()])?.len();
            }
        }
    }
    if !ranges.is_empty() || !expansions.is_empty() {
        let count = u16::try_from(expansions.len()).ok()?.to_le_bytes();
        length += write_parts(output.get_mut(length..)?, &[&count])?.len();
        if ranges.is_empty() {
            let mut sequences = expansions;
            while let Some((&count, tail)) = sequences.split_first() {
                let size = u16::try_from(count).ok()?.to_le_bytes();
                length += write_parts(output.get_mut(length..)?, &[&size])?.len();
                let (ranks, rest) = tail.split_at_checked(usize::try_from(count).ok()?)?;
                for &rank in ranks {
                    if rank & ((1 << RANK_SHIFT) - 1) != 0 { return None; }
                    let word = (rank >> RANK_SHIFT) as u16;
                    length += write_parts(output.get_mut(length..)?, &[&word.to_le_bytes()])?.len();
                }
                sequences = rest;
            }
        } else {
            for rank in expansions {
                length += write_parts(output.get_mut(length..)?, &[&rank.to_le_bytes()])?.len();
            }
        }
    }
    if magic != MAGIC {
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

#[derive(Clone, Copy)]
pub(crate) enum Weights<'a> {
    One(u32),
    Many(&'a [u8]),
    Wide(&'a [u8]),
}

impl Iterator for Weights<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        match self {
            Self::One(rank) => {
                let rank = core::mem::take(rank);
                (rank != 0).then_some(rank)
            }
            Self::Many(bytes) => {
                let (rank, tail) = bytes.split_at_checked(2)?;
                *bytes = tail;
                Some(u32::from(weight(rank)) << RANK_SHIFT)
            }
            Self::Wide(bytes) => {
                let (rank, tail) = bytes.split_at_checked(4)?;
                *bytes = tail;
                Some(scalar(rank))
            }
        }
    }
}

impl<'a> CollationRecord<'a> {
    /// Scalar matching in UTF-8 with the default byte sort order.
    pub const UTF8_IDENTITY: Self = Self::identity(LocaleCodeset::UTF8);

    pub(crate) const fn identity(codeset: LocaleCodeset) -> Self {
        Self {
            codeset, weight_codeset: codeset, flags: &[], undefined: &[], entries: &[], ranges: &[],
            contraction_offsets: &[], contractions: &[], expansions: &[],
        }
    }

    #[cfg(any(test, any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))))]
    pub(crate) fn with_equivalents(codeset: LocaleCodeset, table: &'a [u8]) -> Option<Self> {
        Some(Self { entries: equivalents::rows(table)?, ..Self::identity(codeset) })
    }

    #[cfg(any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none")))]
    pub(crate) fn for_pattern_codeset(self, codeset: LocaleCodeset) -> Self {
        Self { codeset, ..self }
    }

    fn identity_primary(self, scalar: u32) -> u32 {
        #[cfg(any(test, any(target_arch = "dcpu32", all(target_arch = "aarch64", target_os = "none"))))]
        let scalar = equivalents::representative(self.entries, scalar);
        scalar + 1
    }

    fn representable_in(self, codeset: LocaleCodeset) -> bool {
        if codeset.name() == b"UTF-8" || codeset.name() == self.weight_codeset.name() {
            return true;
        }
        let stride = 4 + self.flags.len() * 2;
        self.entries.chunks_exact(stride).all(|row| {
            char::from_u32(scalar(row)).is_some_and(|ch| codeset.represents(ch.encode_utf8(&mut [0; 4])))
        }) && (0..self.contraction_offsets.len() / 2)
            .all(|index| codeset.represents(self.contraction_at(index).0))
            && ranges::representable(self.ranges, self.flags.len(), self.weight_codeset, codeset)
    }

    pub(crate) fn encoded_character(self, ch: char, output: &mut [u8; 4]) -> Option<&[u8]> {
        crate::encoding::multibyte::encode(self.codeset.charmap(), ch as i32, output)
    }

    fn weights(self, raw: u16) -> Weights<'a> {
        if raw & EXPANSION == 0 {
            return Weights::One(u32::from(raw) << RANK_SHIFT);
        }
        let index = usize::from(raw & !EXPANSION);
        if self.ranges.is_empty() {
            let bytes = &self.expansions[index * 2..];
            let size = usize::from(weight(bytes)) * 2;
            Weights::Many(&bytes[2..][..size])
        } else {
            let bytes = &self.expansions[index * 4..];
            let size = scalar(bytes) as usize * 4;
            Weights::Wide(&bytes[4..][..size])
        }
    }

    fn dynamic_weights(self, raw: u16, ordinal: u32) -> Weights<'a> {
        if raw & UNIQUE == 0 {
            self.weights(raw)
        } else {
            Weights::One((u32::from(raw & !UNIQUE) << RANK_SHIFT) | ordinal)
        }
    }


    fn contraction_at(self, index: usize) -> (&'a str, &'a [u8]) {
        let offset = usize::from(weight(&self.contraction_offsets[index * 2..]));
        let bytes = &self.contractions[offset..];
        let length = usize::from(weight(bytes));
        let end = 2 + length;
        // The record reader validated every directory entry and its UTF-8.
        let text = unsafe { core::str::from_utf8_unchecked(&bytes[2..end]) };
        (text, &bytes[end..end + self.flags.len() * 2])
    }

    fn contractions_for(self, first: u32) -> impl Iterator<Item = (&'a str, &'a [u8])> {
        let count = self.contraction_offsets.len() / 2;
        let mut low = 0;
        let mut high = count;
        let first_scalar = |text: &str| text.chars().next().unwrap() as u32;
        while low < high {
            let mid = low + (high - low) / 2;
            if first_scalar(self.contraction_at(mid).0) < first {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        (low..count).map(move |index| self.contraction_at(index))
            .take_while(move |(text, _)| first_scalar(text) == first)
    }

    pub(crate) fn character(self, input: &[u8]) -> Option<(char, usize)> {
        self.codeset.decode_first(input)
    }

    pub(crate) fn scalar_width(self) -> usize {
        if matches!(self.codeset.charmap(), crate::encoding::Charmap::Utf8) { 4 } else { 1 }
    }

    pub(crate) fn equivalent_width(self, primary: Weights<'a>) -> usize {
        // Stored UTF-8 is an upper bound even for a single-byte codeset.
        (0..self.contraction_offsets.len() / 2)
            .filter_map(|index| {
                let (text, weights) = self.contraction_at(index);
                self.weights(weight(weights)).eq(primary).then_some(text.len())
            })
            .fold(self.scalar_width(), usize::max)
    }

    /// Visit every collating element that starts at this position. A
    /// bracket can accept either a character or a longer named element.
    pub(crate) fn primary_prefixes(
        self, input: &[u8], mut visit: impl FnMut(usize, Weights<'a>),
    ) {
        let Some((first, length)) = self.character(input) else { return };
        let single = if self.flags.is_empty() {
            Weights::One(self.identity_primary(first as u32))
        } else {
            self.rank(first as u32, 0)
        };
        visit(length, single);
        for (text, weights) in self.contractions_for(first as u32) {
            let mut tail = Bytes { codeset: self.codeset, input: &input[length..] };
            if text.chars().skip(1).all(|ch| tail.next() == Some(ch as u32)) {
                visit(input.len() - tail.input.len(), self.weights(weight(weights)));
            }
        }
    }

    pub(crate) fn primary_element(self, input: &[u8]) -> Option<Weights<'a>> {
        let mut result = None;
        self.primary_prefixes(input, |length, weights| {
            if length == input.len() { result = Some(weights); }
        });
        result
    }

    fn forward_rank<I: Iterator<Item = u32> + Clone>(self, units: &mut I, level: usize) -> Option<Weights<'a>> {
        let first = units.next()?;
        if self.contractions.is_empty() { return Some(self.rank(first, level)); }
        let mut matched = None;
        // A longer match follows its shorter prefix in the sorted directory.
        for (text, weights) in self.contractions_for(first) {
            let mut tail = units.clone();
            if text.chars().skip(1).all(|ch| tail.next() == Some(ch as u32)) {
                matched = Some((tail, weights));
            }
        }
        if let Some((tail, weights)) = matched {
            *units = tail;
            Some(self.weights(weight(&weights[level * 2..])))
        } else {
            Some(self.rank(first, level))
        }
    }

    fn rank(self, character: u32, level: usize) -> Weights<'a> {
        let stride = 4 + self.flags.len() * 2;
        let (mut low, mut high) = (0, self.entries.len() / stride);
        while low < high {
            let mid = low + (high - low) / 2;
            let row = &self.entries[mid * stride..][..stride];
            match scalar(row).cmp(&character) {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return self.weights(weight(&row[4 + level * 2..])),
            }
        }
        let fallback = weight(&self.undefined[level * 2..]);
        if self.ranges.is_empty() && fallback & UNIQUE == 0 {
            return self.weights(fallback);
        }
        let ordinal = char::from_u32(character).and_then(|ch| encoded_ordinal(self.weight_codeset, ch));
        if let Some(ordinal) = ordinal {
            if let Some(row) = ranges::find(self.ranges, self.flags.len(), ordinal) {
                return self.dynamic_weights(weight(&row[level * 2..]), ordinal);
            }
        }
        let invalid = if self.weight_codeset.name() == b"UTF-8" { character } else { character + 256 };
        self.dynamic_weights(fallback, ordinal.unwrap_or(invalid))
    }

    fn ranks<I: DoubleEndedIterator<Item = u32> + Clone>(
        self, mut units: I, level: usize, backward: bool,
    ) -> impl Iterator<Item = Weights<'a>> + Clone + use<'a, I> {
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
                positioned(reverse::ranks(left), flags, !self.expansions.is_empty())
                    .cmp(positioned(reverse::ranks(right), flags, !self.expansions.is_empty()))
            } else {
                positioned(left, flags, !self.expansions.is_empty()).cmp(positioned(right, flags, !self.expansions.is_empty()))
            };
            if comparison != Ordering::Equal { return comparison; }
        }
        Ordering::Equal
    }

    pub fn codeset(self) -> LocaleCodeset {
        self.codeset
    }

    pub fn compare_bytes(self, left: &[u8], right: &[u8]) -> Ordering {
        if self.flags.is_empty() { return left.cmp(right); }
        self.compare(Bytes { codeset: self.codeset, input: left }, Bytes { codeset: self.codeset, input: right })
    }

    pub fn compare_wide(self, left: &[i32], right: &[i32]) -> Ordering {
        if self.flags.is_empty() { return left.cmp(right); }
        self.compare(left.iter().map(wide_scalar), right.iter().map(wide_scalar))
    }

    pub fn equivalent_characters(self, left: char, right: char) -> bool {
        let (left, right) = (left as u32, right as u32);
        if self.flags.is_empty() {
            return self.identity_primary(left) == self.identity_primary(right);
        }
        self.rank(left, 0).eq(self.rank(right, 0))
    }

    /// Count subset members preceding a character, breaking collation ties
    /// by scalar value. Returns None if implicit weights need a general scan.
    pub fn character_rank_in(
        self, value: char, count_below: impl Fn(u32) -> usize, includes: impl Fn(char) -> bool,
    ) -> Option<usize> {
        let value = value as u32;
        if self.flags.is_empty() {
            return Some(count_below(value));
        }
        if !self.ranges.is_empty() {
            return None;
        }

        // The default weights are either constant or increase with the scalar.
        // Count that prefix in one step, then correct for explicit table entries.
        let is_utf8 = self.weight_codeset.name() == b"UTF-8";
        let offset = if is_utf8 { 0 } else { 256 };
        let precedes = |scalar: u32, ordinal: u32| {
            (0..self.flags.len()).find_map(|level| {
                let raw = weight(&self.undefined[level * 2..]);
                let left = core::iter::once(self.dynamic_weights(raw, ordinal));
                let right = core::iter::once(self.rank(value, level));
                let flags = self.flags[level];
                let expanded = !self.expansions.is_empty();
                let order = positioned(left, flags, expanded).cmp(positioned(right, flags, expanded));
                (!order.is_eq()).then_some(order)
            }).unwrap_or_else(|| scalar.cmp(&value)).is_lt()
        };
        let mut low = 0;
        let mut high = char::MAX as u32 + 1;
        while low < high {
            let mid = low + (high - low) / 2;
            if precedes(mid, mid + offset) { low = mid + 1; } else { high = mid; }
        }
        let mut rank = count_below(low);
        if !is_utf8 {
            // The encodable members of a single-byte collation use byte
            // ordinals before the fallback ordinals of all other scalars.
            for byte in 0..=u8::MAX {
                let Some(ch) = self.weight_codeset.charmap().decode_byte(byte).filter(|&ch| includes(ch)) else { continue; };
                let encoded = u32::from(byte);
                if encoded_ordinal(self.weight_codeset, ch) == Some(encoded) {
                    let scalar = ch as u32;
                    rank = rank + usize::from(precedes(scalar, encoded)) - usize::from(scalar < low);
                }
            }
        }
        for row in self.entries.chunks_exact(4 + self.flags.len() * 2) {
            let explicit = scalar(row);
            let Some(ch) = char::from_u32(explicit).filter(|&ch| includes(ch)) else { continue; };
            let implicit = encoded_ordinal(self.weight_codeset, ch).unwrap_or(explicit + offset);
            let actual = self.compare_wide(&[ch as i32], &[value as i32]).then(explicit.cmp(&value)).is_lt();
            rank = rank + usize::from(actual) - usize::from(precedes(explicit, implicit));
        }
        Some(rank)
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
                append_ranks(positioned(reverse::ranks(ranks), flags, !self.expansions.is_empty()), &mut append);
            } else {
                append_ranks(positioned(ranks, flags, !self.expansions.is_empty()), &mut append);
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

fn positioned<'a, I: Iterator<Item = Weights<'a>>>(
    ranks: I, flags: u8, has_expansions: bool,
) -> impl Iterator<Item = u32> + use<'a, I> {
    let mut gap = 1u32;
    let position = flags & POSITION != 0;
    ranks.filter_map(move |mut weights| {
        let Some(first) = weights.next() else {
            gap = gap.saturating_add(1);
            return None;
        };
        let prefix = position.then_some(gap);
        gap = 1;
        // A position compares a whole group. Its delimiter sorts a shorter
        // group before any continuation with the same prefix.
        Some(prefix.into_iter().chain(core::iter::once(first)).chain(weights).chain((position && has_expansions).then_some(0)))
    }).flatten()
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
            core::iter::empty(), &[], &[], &mut bytes,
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
            [("aa", weights(4)), ("aaa", weights(3)), ("ça", weights(2))].into_iter(), &[], &[], &mut bytes,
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
                text.into_iter().map(|sequence| (sequence, [1; MAX_LEVELS])), &[], &[], &mut bytes,
            ).is_none());
        }
    }

    #[test]
    fn expansions_preserve_inner_order_and_position_boundaries() {
        let codeset = LocaleCodeset::named(b"UTF-8").unwrap();
        let weights = |rank| [rank, 0, 0, 0, 0, 0, 0, 0];
        let mut bytes = [0; RECORD_MAX];
        for (flags, equal, expected) in [(0, "ab", Ordering::Equal),
                                         (BACKWARD, "ba", Ordering::Equal),
                                         (BACKWARD | POSITION, "ba", Ordering::Greater)] {
            let record = write_record(
                codeset, &[flags], &[0],
                [('a', weights(1)), ('b', weights(2)), ('x', weights(EXPANSION))].into_iter(),
                [("cx", weights(EXPANSION))].into_iter(), &[2, 1 << RANK_SHIFT, 2 << RANK_SHIFT], &[], &mut bytes,
            ).and_then(read_record).unwrap();

            assert_eq!(record.compare_bytes(b"x", equal.as_bytes()), expected);
            assert_eq!(record.compare_bytes(b"cx", b"x"), Ordering::Equal);
            let key = |input: &str| {
                let mut output = [MaybeUninit::uninit(); 64];
                let length = record.byte_key(input.as_bytes(), &mut output);
                output[..length].iter().map(|byte| unsafe { byte.assume_init() }).collect::<std::vec::Vec<_>>()
            };
            let wide = |text: &str| text.chars().map(|ch| ch as i32).collect::<std::vec::Vec<_>>();
            let wide_key = |input: &[i32]| {
                let mut output = [MaybeUninit::uninit(); 64];
                let length = record.wide_key(input, &mut output);
                output[..length].iter().map(|unit| unsafe { unit.assume_init() }).collect::<std::vec::Vec<_>>()
            };
            for left in ["", "c", "a", "ab", "aa", "ba", "b", "x", "xc", "ax", "cx", "bcx"] {
                for right in ["a", "ab", "ba", "b", "x", "xc", "ax", "cx"] {
                    let order = record.compare_bytes(left.as_bytes(), right.as_bytes());
                    let (left_wide, right_wide) = (wide(left), wide(right));
                    assert_eq!(key(left).cmp(&key(right)), order);
                    assert_eq!(record.compare_wide(&left_wide, &right_wide), order);
                    assert_eq!(wide_key(&left_wide).cmp(&wide_key(&right_wide)), order);
                }
            }
        }
    }

    #[test]
    fn expansion_offsets_must_point_to_complete_sequences() {
        let codeset = LocaleCodeset::named(b"UTF-8").unwrap();
        let mut bytes = [0; RECORD_MAX];
        for (offset, ranks) in [(EXPANSION | 1, [2, 1 << RANK_SHIFT, 2 << RANK_SHIFT]),
                                (EXPANSION, [2, 0, 2 << RANK_SHIFT]),
                                (EXPANSION, [3, 1 << RANK_SHIFT, 2 << RANK_SHIFT])] {
            assert!(write_record(
                codeset, &[0], &[offset], core::iter::empty(), core::iter::empty(), &ranks, &[], &mut bytes,
            ).is_none());
        }
    }

    #[test]
    fn large_unicode_ranges_and_references_share_the_same_weights() {
        let codeset = LocaleCodeset::UTF8;
        let mut bytes = [0; RECORD_MAX];
        let weights = |rank| [rank, 0, 0, 0, 0, 0, 0, 0];
        let implicit = (2 << RANK_SHIFT) | 0x2000;
        let ranges = [RangeWeights { start: 0x81, end: 0x10ffff, weights: weights(2 | UNIQUE) }];
        let record_bytes = write_record(
            codeset, &[0], &[5],
            [('x', weights(EXPANSION)), ('y', weights(EXPANSION | 2)),
             ('\u{80}', weights(1)), ('\u{10ffff}', weights(4))].into_iter(),
            core::iter::empty(), &[1, implicit, 2, implicit, 4 << RANK_SHIFT], &ranges, &mut bytes,
        ).unwrap();
        assert!(record_bytes.len() < 128);
        let record = read_record(record_bytes).unwrap();
        for (left, right, order) in [
            ("\u{80}", "\u{81}", Ordering::Less),
            ("\u{81}", "\u{10fffe}", Ordering::Less),
            ("\u{10fffe}", "\u{10ffff}", Ordering::Less),
            ("x", "\u{2000}", Ordering::Equal),
            ("y", "\u{2000}\u{10ffff}", Ordering::Equal),
        ] {
            let wide = |text: &str| text.chars().map(|ch| ch as i32).collect::<std::vec::Vec<_>>();
            let key = |input: &str| {
                let mut out = [MaybeUninit::uninit(); 32];
                let length = record.byte_key(input.as_bytes(), &mut out);
                out[..length].iter().map(|byte| unsafe { byte.assume_init() }).collect::<std::vec::Vec<_>>()
            };
            assert_eq!(record.compare_bytes(left.as_bytes(), right.as_bytes()), order);
            assert_eq!(record.compare_wide(&wide(left), &wide(right)), order);
            assert_eq!(key(left).cmp(&key(right)), order);
        }
    }

    #[test]
    fn legacy_ranges_follow_encoded_order_and_reject_duplicate_members() {
        let codeset = LocaleCodeset::named(b"CP1251").unwrap();
        let weights = |rank| [rank, 0, 0, 0, 0, 0, 0, 0];
        let ranges = [RangeWeights { start: 0xb9, end: 0xc0, weights: weights(2 | UNIQUE) }];
        let mut bytes = [0; RECORD_MAX];
        let record = write_record(
            codeset, &[0], &[0], [('А', weights(3)), ('ё', weights(1))].into_iter(),
            core::iter::empty(), &[], &ranges, &mut bytes,
        ).and_then(read_record).unwrap();
        assert_eq!(record.compare_bytes(b"\xb9", b"\xba"), Ordering::Less);
        assert_eq!(record.compare_wide(&['№' as i32], &['є' as i32]), Ordering::Less);
        assert!(write_record(
            codeset, &[0], &[0], [('№', weights(1))].into_iter(),
            core::iter::empty(), &[], &ranges, &mut bytes,
        ).is_none());
    }

    #[test]
    fn reencoding_collation_preserves_ranges_expansions_and_undefined_order() {
        let cp1251 = LocaleCodeset::named(b"CP1251").unwrap();
        let ascii = LocaleCodeset::named(b"ASCII").unwrap();
        let weights = |rank| [rank, 0, 0, 0, 0, 0, 0, 0];
        let ranges = [RangeWeights { start: 0xb9, end: 0xc0, weights: weights(2 | UNIQUE) }];
        let mut original = [0; RECORD_MAX];
        let original = write_record(
            cp1251, &[0], &[3 | UNIQUE], [('q', weights(EXPANSION))].into_iter(),
            [("ЖЖ", weights(1))].into_iter(), &[1, (2 << RANK_SHIFT) | 0xb9], &ranges, &mut original,
        ).unwrap();
        let native = read_record(original).unwrap();
        let mut buffer = [0; RECORD_MAX];
        let converted = reencode_record(original, LocaleCodeset::UTF8, &mut buffer).unwrap();
        let profile = read_record(converted).unwrap();
        assert_eq!(profile.codeset().name(), b"UTF-8");
        assert_eq!(profile.compare_bytes("№".as_bytes(), "є".as_bytes()), Ordering::Less);
        assert_eq!(profile.compare_bytes(b"q", "№".as_bytes()), Ordering::Equal);
        assert_eq!(profile.compare_bytes("Ј".as_bytes(), "©".as_bytes()), Ordering::Less);
        for (old, new) in [
            (b"\xb9".as_slice(), "№"), (b"\xba", "є"), (b"q", "q"), (b"\xc6\xc6", "ЖЖ"), (b"\xa3", "Ј"),
        ] {
            let key = |record: CollationRecord<'_>, input: &[u8]| {
                let mut output = [MaybeUninit::uninit(); 16];
                let length = record.byte_key(input, &mut output);
                output[..length].iter().map(|byte| unsafe { byte.assume_init() }).collect::<std::vec::Vec<_>>()
            };
            assert_eq!(key(native, old), key(profile, new.as_bytes()));
        }
        let mut another = [0; RECORD_MAX];
        assert_eq!(reencode_record(converted, cp1251, &mut another), Some(original));
        assert!(reencode_record(converted, ascii, &mut another).is_none());
    }

    #[test]
    fn reencoding_rejects_lost_interval_members_even_with_no_explicit_rows() {
        let ascii = LocaleCodeset::named(b"ASCII").unwrap();
        let range = RangeWeights { start: 0x7f, end: 0x81, weights: [1 | UNIQUE, 0, 0, 0, 0, 0, 0, 0] };
        let mut original = [0; RECORD_MAX];
        let original = write_record(
            LocaleCodeset::UTF8, &[0], &[0], core::iter::empty(), core::iter::empty(), &[], &[range], &mut original,
        ).unwrap();
        let mut output = [0; RECORD_MAX];
        assert!(reencode_record(original, ascii, &mut output).is_none());
        let invalid = write_parts(&mut output, &[WITH_INPUT_CODESET, b"ASCII\0", original]).unwrap();
        assert!(read_record(invalid).is_none());
    }

    #[test]
    fn invalid_weight_cannot_wrap_into_another_rank() {
        let mut bytes = [0; RECORD_MAX];
        assert!(write_record(
            LocaleCodeset::named(b"UTF-8").unwrap(), &[0], &[MAX_RANK + 1], core::iter::empty(), core::iter::empty(), &[], &[], &mut bytes,
        ).is_none());
    }
}
