//! Compile LC_CTYPE character classes and case mappings.

use alloc::{collections::{BTreeMap, BTreeSet}, vec::Vec};
use core::{mem::MaybeUninit, str};
use dcpu32_user::{
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{
        CTYPE_CATEGORY, classes::{Case, Class, MAX_CLASS_ENTRIES, complete_mask, valid_class_name},
        collation::encoded_ordinal,
    },
};

use super::{
    charmap_file::{Symbols, symbolic_name},
    failure::Failure,
    source::{SourceCharacters, keyword, logical_line, name_operand, named_character, symbolic_separator, uncomment},
};

type Error = &'static [u8];
type Mappings = BTreeMap<char, char>;
const UNDEFINED_SYMBOL: Error = b"undefined LC_CTYPE symbolic name";

pub(super) struct Definition {
    pub entries: BTreeMap<char, u16>,
    pub mappings: [Mappings; 2],
    pub named: BTreeMap<Vec<u8>, BTreeSet<char>>,
}

pub(super) fn parse<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8,
    symbols: Option<&Symbols>, codeset: LocaleCodeset,
    warn: &mut dyn FnMut(Error),
) -> Result<Definition, Failure> {
    let mut entries: BTreeMap<char, u16> = (0u8..=127).map(|byte| (char::from(byte), 0)).collect();
    let mut defined = 0;
    let mut named = BTreeMap::<Vec<u8>, Option<BTreeSet<char>>>::new();
    let mut named_members = 0;
    let mut mappings = [None, None];
    let mut copied = false;
    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let characters = SourceCharacters::new(symbols, codeset);
    let mut resolve = |name: &[u8]| match character(name, symbols, escape, characters) {
        Err(message) if message == UNDEFINED_SYMBOL => {
            warn(message);
            Ok(None)
        }
        result => result.map(Some),
    };
    loop {
        let logical = logical_line(lines, escape, comment, b"incomplete LC_CTYPE category")?;
        let line = logical.trim_ascii();
        if line.is_empty() || line[0] == comment { continue; }
        let (key, tail) = keyword(line, comment);
        if key == b"END" {
            if uncomment(tail, comment) != CTYPE_CATEGORY { return Err(Failure::Invalid(b"mismatched END locale category")); }
            break;
        }
        if copied { return Err(Failure::Invalid(b"copy must be the only locale category keyword")); }
        if key == b"copy" && defined == 0 && named.is_empty() && mappings.iter().all(Option::is_none) {
            if !matches!(name_operand(tail, escape, comment, characters)?.as_ref(), b"C" | b"POSIX") {
                return Err(Failure::Invalid(b"unsupported locale in copy"));
            }
            copied = true;
            continue;
        }
        let operands = || tail[..symbolic_separator(tail, escape, |byte| byte == comment)].trim_ascii();
        if key == b"charclass" {
            for value in operand_list(operands(), escape, b';') {
                let name = name_operand(value, escape, comment, characters)?;
                if !valid_class_name(&name) { return Err(Failure::Invalid(b"invalid LC_CTYPE class name")); }
                if named.insert(name.into_owned(), None).is_some() { return Err(Failure::Invalid(b"duplicate LC_CTYPE class name")); }
                if named.len() > MAX_CLASS_ENTRIES { return Err(Failure::Limit(b"LC_CTYPE classes exceed the record size")); }
            }
            continue;
        }
        let name = name_operand(key, escape, comment, characters)?;
        if let Some(slot) = named.get_mut(name.as_ref()) {
            if slot.is_some() { return Err(Failure::Invalid(b"duplicate LC_CTYPE keyword")); }
            let mut members = BTreeSet::new();
            parse_members(operands(), escape, &mut resolve, (codeset, decoder), |ch| {
                named_members += usize::from(members.insert(ch));
                if named_members > MAX_CLASS_ENTRIES {
                    return Err(Failure::Limit(b"LC_CTYPE classes exceed the record size"));
                }
                Ok(())
            })?;
            *slot = Some(members);
            continue;
        }
        let case = match key {
            b"tolower" => Some(Case::Lower),
            b"toupper" => Some(Case::Upper),
            _ => None,
        };
        if let Some(case) = case {
            let slot = &mut mappings[case as usize];
            if slot.is_some() { return Err(Failure::Invalid(b"duplicate LC_CTYPE case keyword")); }
            *slot = Some(parse_mapping(operands(), escape, &mut resolve)?);
            continue;
        }
        let class = Class::named(key).ok_or(b"unsupported LC_CTYPE keyword".as_slice())?;
        if defined & class.bit() != 0 { return Err(Failure::Invalid(b"duplicate LC_CTYPE keyword")); }
        defined |= class.bit();
        let mut previous_digit = None;
        let mut hex_orders = [b"0123456789ABCDEFabcdef".iter(), b"0123456789abcdefABCDEF".iter()];
        parse_members(operands(), escape, &mut resolve, (codeset, decoder), |ch| {
            let decimal = ch.is_ascii_digit();
            if matches!(class, Class::Digit) || matches!(class, Class::Xdigit) && decimal {
                if !decimal || previous_digit.is_some_and(|previous| u32::from(ch) != previous + 1) {
                    return Err(Failure::Invalid(b"invalid LC_CTYPE digit sequence"));
                }
                previous_digit = Some(u32::from(ch));
            }
            let invalid = match class {
                Class::Xdigit if ch.is_ascii_hexdigit() => {
                    // Either case group can come first. Always advance both candidates.
                    let mut matches = false;
                    for order in &mut hex_orders {
                        matches |= order.any(|&byte| char::from(byte) == ch);
                    }
                    if !matches {
                        return Err(Failure::Invalid(b"invalid LC_CTYPE xdigit sequence"));
                    }
                    false
                }
                Class::Xdigit => true,
                Class::Blank => matches!(ch, '\n'..='\r'),
                _ => false,
            };
            if invalid {
                return Err(Failure::Invalid(b"incompatible character classes"));
            }
            *entries.entry(ch).or_default() |= class.bit();
            if entries.len() > MAX_CLASS_ENTRIES { return Err(Failure::Limit(b"LC_CTYPE classes exceed the record size")); }
            Ok(())
        })?;
    }
    for (&ch, mask) in &mut entries {
        *mask = complete_mask(ch, *mask, defined).ok_or(b"incompatible character classes".as_slice())?;
    }
    entries.retain(|_, mask| *mask != 0);
    let [lower, upper] = mappings;
    let upper = upper.unwrap_or_else(|| ('a'..='z').map(|ch| (ch, ch.to_ascii_uppercase())).collect());
    let lower = lower.unwrap_or_else(|| {
        let mut reversed = BTreeMap::new();
        for (&source, &target) in &upper {
            reversed.insert(target, source);
        }
        reversed
    });
    let mappings = [lower, upper];
    for (case, pairs) in Case::ALL.into_iter().zip(&mappings) {
        let contains = |ch, class: Class| entries.get(&ch).is_some_and(|mask| mask & class.bit() != 0);
        if pairs.iter().any(|(&from, &to)| !contains(from, case.from_class()) || !contains(to, case.to_class())) {
            return Err(Failure::Invalid(b"LC_CTYPE case pair conflicts with character classes"));
        }
    }
    let named = named.into_iter().map(|(name, members)| (name, members.unwrap_or_default())).collect();
    Ok(Definition { entries, mappings, named })
}

fn parse_members(
    text: &[u8], escape: u8, mut resolve: impl FnMut(&[u8]) -> Result<Option<char>, Error>,
    (codeset, decoder): (LocaleCodeset, Converter),
    mut insert: impl FnMut(char) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let mut names = operand_list(text, escape, b';').peekable();
    let mut previous = resolve(names.next().unwrap_or_default())?;
    if let Some(ch) = previous {
        insert(ch)?;
    }
    while let Some(name) = names.next() {
        if name.is_empty() && names.peek().is_none() {
            break;
        }
        if name == b"..." {
            let end = resolve(names.next().unwrap_or_default())?;
            if let (Some(first), Some(last)) = (previous, end) {
                range(first, last, codeset, decoder, &mut insert)?;
            } else if let Some(last) = end {
                insert(last)?;
            }
            previous = end;
        } else {
            previous = resolve(name)?;
            if let Some(ch) = previous {
                insert(ch)?;
            }
        }
    }
    Ok(())
}

fn operand_list(text: &[u8], escape: u8, separator: u8) -> impl Iterator<Item = &[u8]> {
    let mut remaining = Some(text);
    core::iter::from_fn(move || {
        let text = remaining.take()?;
        let end = symbolic_separator(text, escape, |byte| byte == separator);
        remaining = text.get(end + 1..);
        Some(text[..end].trim_ascii())
    })
}

fn parse_mapping(input: &[u8], escape: u8, mut resolve: impl FnMut(&[u8]) -> Result<Option<char>, Error>) -> Result<Mappings, Failure> {
    let invalid = b"invalid LC_CTYPE case pair".as_slice();
    let mut mappings = BTreeMap::new();
    for item in operand_list(input, escape, b';') {
        let inside = item.strip_prefix(b"(").and_then(|item| item.strip_suffix(b")")).ok_or(invalid)?;
        let mut pair = operand_list(inside, escape, b',');
        let from = resolve(pair.next().ok_or(invalid)?)?;
        let to = resolve(pair.next().ok_or(invalid)?)?;
        if pair.next().is_some() { return Err(Failure::Invalid(invalid)); }
        let (Some(from), Some(to)) = (from, to) else { continue };
        if mappings.insert(from, to).is_some() { return Err(Failure::Invalid(b"duplicate LC_CTYPE case mapping")); }
        if mappings.len() > MAX_CLASS_ENTRIES { return Err(Failure::Limit(b"LC_CTYPE case mappings exceed the record size")); }
    }
    Ok(mappings)
}

pub(super) fn character(name: &[u8], symbols: Option<&Symbols>, escape: u8, characters: SourceCharacters<'_>) -> Result<char, Error> {
    if name.starts_with(b"<") && name.ends_with(b">") {
        let name = symbolic_name(name, escape)?;
        return named_character(&name, symbols).ok_or(UNDEFINED_SYMBOL);
    }
    if name.first() == Some(&escape) {
        if let [_, literal] = name {
            if matches!(literal, b',' | b';' | b'<' | b'>') || *literal == escape {
                return Ok(char::from(*literal));
            }
        }
        return characters.numeric(name, escape)?
            .filter(|(_, rest)| rest.is_empty()).map(|(ch, _)| ch)
            .ok_or(b"expected LC_CTYPE character");
    }
    single(name).ok_or(b"expected LC_CTYPE character".as_slice())
}

fn single(text: &[u8]) -> Option<char> {
    let mut chars = str::from_utf8(text).ok()?.chars();
    chars.next().filter(|_| chars.next().is_none())
}

pub(super) fn decode(bytes: &[u8], decoder: Converter) -> Result<char, Error> {
    let mut output = [MaybeUninit::uninit(); 4];
    let progress = decoder.convert(bytes, &mut output);
    single(progress.output).filter(|_| progress.error.is_none() && progress.nonidentical == 0
        && progress.consumed == bytes.len()).ok_or(b"invalid encoded LC_CTYPE character".as_slice())
}

fn range(
    first: char, last: char, codeset: LocaleCodeset, decoder: Converter, insert: &mut impl FnMut(char) -> Result<(), Failure>,
) -> Result<(), Failure> {
    let invalid = b"invalid LC_CTYPE character range".as_slice();
    let utf8 = codeset.name() == b"UTF-8";
    let begin = encoded_ordinal(codeset, first).ok_or(invalid)?;
    let end = encoded_ordinal(codeset, last).ok_or(invalid)?;
    if begin > end || (utf8 && first.len_utf8() != last.len_utf8()) {
        return Err(Failure::Invalid(invalid));
    }
    let characters = (begin + 1..=end).filter_map(|ordinal| {
        if utf8 {
            char::from_u32(ordinal)
        } else {
            decode(&[ordinal as u8], decoder).ok()
        }
    });
    for (index, character) in characters.enumerate() {
        if index + 1 >= MAX_CLASS_ENTRIES {
            return Err(Failure::Limit(b"LC_CTYPE character range exceeds the record size"));
        }
        insert(character)?;
    }
    Ok(())
}
