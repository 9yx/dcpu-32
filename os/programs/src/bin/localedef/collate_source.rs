//! Compile LC_COLLATE source references to relative weights.

use alloc::{collections::BTreeMap, string::String, vec::Vec};
use dcpu32_user::{
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{RECORD_MAX, collation::{BACKWARD, COLLATE_CATEGORY, EXPANSION, MAX_LEVELS, MAX_RANK, POSITION, RANK_SHIFT, RangeWeights, UNIQUE, encoded_ordinal, max_encoded_ordinal}},
};
use super::{
    charmap_file::{Symbols, symbolic_name, symbolic_prefix},
    ctype_source::{character, decode},
    failure::Failure,
    source::{SourceCharacters, keyword, logical_line, name_operand, named_character, quoted_symbols, symbolic_separator, uncomment},
};

type Error = &'static [u8];
type Weights = [u16; MAX_LEVELS];

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum Element {
    Character(char),
    Contraction(String),
    Symbol(Vec<u8>),
    Undefined,
    Ellipsis(u16),
    Missing,
}

const MISSING_SYMBOL: Error = b"undefined LC_COLLATE symbolic name";

enum Weight {
    Own,
    Ignore,
    Unique,
    Reference(Element),
    Expansion(Vec<Element>),
}

#[derive(Default)]
pub(super) struct Definition {
    pub flags: Vec<u8>,
    pub undefined: Weights,
    pub rows: BTreeMap<char, Weights>,
    pub contractions: BTreeMap<String, Weights>,
    pub expansions: Vec<u32>,
    pub ranges: Vec<RangeWeights>,
}

pub(super) fn parse<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8,
    symbols: Option<&Symbols>, codeset: LocaleCodeset,
    warn: &mut dyn FnMut(Error),
) -> Result<Definition, Failure> {
    let characters = SourceCharacters::new(symbols, codeset);
    let mut definition = Definition::default();
    let mut names = BTreeMap::new();
    let mut order = BTreeMap::new();
    let mut rows = Vec::new();
    let mut finished = false;
    let mut declared_levels = 0;
    // Inside order statements a semicolon separates levels, even if it also marks comment lines.
    let inline_comment = (comment != b';').then_some(comment);

    loop {
        let logical = logical_line(lines, escape, comment, b"incomplete LC_COLLATE category")?;
        let line = logical.trim_ascii();
        let (key, tail) = symbolic_keyword(line, escape, comment);
        if key.is_empty() { continue; }
        if key == b"END" && uncomment(tail, comment) == COLLATE_CATEGORY && finished {
            break;
        }
        if finished { return Err(Failure::Invalid(b"expected END LC_COLLATE")); }

        if definition.flags.is_empty() {
            match key {
                b"copy" if names.is_empty() => {
                    if !matches!(name_operand(tail, escape, comment, characters)?.as_ref(), b"C" | b"POSIX") {
                        return Err(Failure::Invalid(b"unsupported locale in copy"));
                    }
                    finished = true;
                }
                b"collating-symbol" | b"collating-element" => {
                    let (name, rest) = symbolic_keyword(tail, escape, comment);
                    let name = symbolic_name(name, escape).map_err(|_| b"invalid or duplicate collating name".as_slice())?;
                    if named_character(&name, symbols).is_some() || names.contains_key(name.as_ref()) {
                        return Err(Failure::Invalid(b"invalid or duplicate collating name"));
                    }
                    let element = if key == b"collating-element" {
                        let (from, text) = keyword(rest, comment);
                        if from != b"from" { return Err(Failure::Invalid(b"expected from after collating-element name")); }
                        let mut missing = 0;
                        let (bytes, remainder) = quoted_symbols(text, escape, characters, |_| true, |name| {
                            let scalar = named_character(name, symbols);
                            if scalar.is_none() {
                                warn(MISSING_SYMBOL);
                                missing += 1;
                            }
                            Ok(scalar)
                        })?;
                        let text = String::from_utf8(bytes).map_err(|_| b"invalid collating-element text".as_slice())?;
                        if !uncomment(remainder, comment).is_empty() || text.chars().count() + missing < 2
                            || text.contains('\0') || (missing == 0
                                && names.values().any(|entry| matches!(entry, Element::Contraction(value) if value == &text)))
                        {
                            return Err(Failure::Invalid(b"invalid or duplicate collating-element text"));
                        }
                        if missing == 0 { Element::Contraction(text) } else { Element::Missing }
                    } else {
                        if !uncomment(rest, comment).is_empty() { return Err(Failure::Invalid(b"unexpected collating-symbol operand")); }
                        Element::Symbol(name.to_vec())
                    };
                    names.insert(name.into_owned(), element);
                }
                b"order_start" => {
                    let rules = inline_comment.map_or(tail.trim_ascii(), |marker| uncomment(tail, marker));
                    definition.flags = levels(rules)?;
                    declared_levels = definition.flags.len();
                    if declared_levels > MAX_LEVELS {
                        warn(b"too many LC_COLLATE sort levels");
                        definition.flags.truncate(MAX_LEVELS);
                    }
                }
                _ => return Err(Failure::Invalid(b"expected collating declaration or order_start in LC_COLLATE")),
            }
            continue;
        }

        if key == b"order_end" && uncomment(tail, comment).is_empty() {
            if rows.is_empty() {
                return Err(Failure::Invalid(b"LC_COLLATE order list is empty"));
            }
            finished = true;
            continue;
        }
        if rows.len() + 1 >= usize::from(MAX_RANK) {
            return Err(Failure::Limit(b"too many LC_COLLATE weights"));
        }
        let rank = (rows.len() + 1) as u16;
        let mut resolve = |token: &[u8]| identify(token, &names, symbols, escape, characters, warn);
        let element = if key == b"..." {
            Element::Ellipsis(rank)
        } else {
            resolve(key)?
        };
        if element != Element::Missing && order.insert(element.clone(), rank).is_some() {
            return Err(Failure::Invalid(b"duplicate LC_COLLATE element"));
        }
        let short_tail = inline_comment.map_or(tail.trim_ascii(), |marker| uncomment(tail, marker));
        let mut weights = if short_tail.is_empty() {
            Vec::new()
        } else {
            if matches!(element, Element::Symbol(_)) {
                return Err(Failure::Invalid(b"collating symbols cannot specify weights"));
            }
            parse_weights(tail, inline_comment, escape, characters, &element, resolve)?
        };
        if weights.len() > declared_levels { return Err(Failure::Invalid(b"too many weights for LC_COLLATE element")); }
        weights.truncate(MAX_LEVELS);
        rows.push((element, weights));
    }

    // At multiple levels the remaining characters share a primary weight.
    let undefined_unique_level = usize::from(declared_levels > 1);
    definition.undefined.fill((rows.len() + 1) as u16);
    definition.undefined[undefined_unique_level] |= UNIQUE;
    let mut intervals = BTreeMap::new();
    let mut bounds_by_rank = BTreeMap::new();
    for (index, (element, _)) in rows.iter().enumerate() {
        let Element::Ellipsis(rank) = *element else { continue };
        let bound = |row: &(Element, Vec<Weight>)| match row.0 {
            Element::Character(character) => encoded_ordinal(codeset, character).map(Some)
                .ok_or(b"unrepresentable character at LC_COLLATE range endpoint".as_slice()),
            Element::Missing => Ok(None),
            _ => Err(b"LC_COLLATE range endpoints must be characters".as_slice()),
        };
        let before = index.checked_sub(1).map_or(Ok(Some(0)), |previous| bound(&rows[previous]))?;
        let end = rows.get(index + 1).map_or_else(|| Ok(Some(max_encoded_ordinal(codeset))), bound)?;
        let (Some(before), Some(end)) = (before, end) else { continue };
        if before >= end { return Err(Failure::Invalid(b"LC_COLLATE range endpoints are out of encoded order")); }
        let start = before + 1;
        if start == end { continue; }
        if intervals.insert(start, (end, rank)).is_some() {
            return Err(Failure::Invalid(b"overlapping LC_COLLATE ranges"));
        }
        bounds_by_rank.insert(rank, (start, end));
    }
    let mut previous_end = 0;
    for (&start, &(end, _)) in &intervals {
        if start < previous_end { return Err(Failure::Invalid(b"overlapping LC_COLLATE ranges")); }
        previous_end = end;
    }
    let implicit_rank = |character| {
        let ordinal = encoded_ordinal(codeset, character)?;
        let (_, &(end, rank)) = intervals.range(..=ordinal).next_back()?;
        (ordinal < end).then_some((u32::from(rank) << RANK_SHIFT) | ordinal)
    };
    if order.keys().any(|entry| matches!(entry, Element::Character(ch) if implicit_rank(*ch).is_some())) {
        return Err(Failure::Invalid(b"character is both explicit and inside an LC_COLLATE range"));
    }
    if declared_levels != 0 && !order.contains_key(&Element::Undefined) {
        let omitted = |ch| !order.contains_key(&Element::Character(ch)) && implicit_rank(ch).is_none();
        let has_omissions = match symbols {
            Some(symbols) => symbols.values().copied().any(omitted),
            None if codeset.name() == b"UTF-8" => {
                let explicit = order.keys().filter(|entry| matches!(entry, Element::Character(_))).count() as u32;
                let ranges: u32 = intervals.iter().map(|(&start, &(end, _))| {
                    let surrogates = end.min(0xe000).saturating_sub(start.max(0xd800));
                    end - start - surrogates
                }).sum();
                explicit + ranges < char::MAX as u32 + 1 - 0x800
            }
            None => {
                let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
                (0..=u8::MAX).filter_map(|byte| decode(&[byte], decoder).ok()).any(omitted)
            }
        };
        if has_omissions {
            warn(b"LC_COLLATE omits characters without UNDEFINED");
        }
    }

    let mut sequences = BTreeMap::new();
    let reference = |element: &Element| {
        order.get(element).map(|&rank| u32::from(rank) << RANK_SHIFT)
            .or_else(|| match *element {
                Element::Character(ch) => implicit_rank(ch),
                _ => None,
            })
            .ok_or(b"weight missing from collation order".as_slice())
    };
    for (element, weights) in rows {
        if element == Element::Missing { continue; }
        let own = order[&element];
        let mut resolved = [own; MAX_LEVELS];
        match element {
            Element::Ellipsis(_) => resolved.fill(own | UNIQUE),
            Element::Undefined => resolved[undefined_unique_level] |= UNIQUE,
            _ => (),
        }
        for (slot, weight) in resolved.iter_mut().zip(weights) {
            *slot = match weight {
                Weight::Own => *slot,
                Weight::Ignore => 0,
                Weight::Unique => own | UNIQUE,
                Weight::Reference(element) => {
                    let rank = reference(&element)?;
                    encode_weights(&[rank], &mut sequences, &mut definition.expansions)?
                }
                Weight::Expansion(elements) => {
                    let ranks = elements.iter().map(&reference).collect::<Result<Vec<_>, _>>()?;
                    encode_weights(&ranks, &mut sequences, &mut definition.expansions)?
                }
            };
        }
        match element {
            Element::Undefined => definition.undefined = resolved,
            Element::Character(character) => { definition.rows.insert(character, resolved); }
            Element::Contraction(text) => { definition.contractions.insert(text, resolved); }
            Element::Ellipsis(rank) => {
                if let Some(&(start, end)) = bounds_by_rank.get(&rank) {
                    definition.ranges.push(RangeWeights { start, end, weights: resolved });
                }
            }
            Element::Symbol(_) | Element::Missing => (),
        }
    }
    definition.ranges.sort_unstable_by_key(|range| range.start);
    Ok(definition)
}

fn encode_weights(
    ranks: &[u32], sequences: &mut BTreeMap<Vec<u32>, u16>, table: &mut Vec<u32>,
) -> Result<u16, Failure> {
    if let [rank] = ranks {
        if rank & ((1 << RANK_SHIFT) - 1) == 0 { return Ok((rank >> RANK_SHIFT) as u16); }
    }
    if let Some(&offset) = sequences.get(ranks) { return Ok(offset); }
    let offset = table.len();
    if offset + ranks.len() + 1 > RECORD_MAX / 2 {
        return Err(Failure::Limit(b"LC_COLLATE expansions exceed the record size"));
    }
    table.push(ranks.len() as u32);
    table.extend_from_slice(ranks);
    let offset = offset as u16 | EXPANSION;
    sequences.insert(ranks.to_vec(), offset);
    Ok(offset)
}

fn parse_weights(
    mut tail: &[u8], comment: Option<u8>, escape: u8, characters: SourceCharacters<'_>, element: &Element,
    mut identify: impl FnMut(&[u8]) -> Result<Element, Error>,
) -> Result<Vec<Weight>, Error> {
    let mut weights = Vec::new();
    loop {
        tail = tail.trim_ascii_start();
        let value = if let Some(quoted) = tail.strip_prefix(b"\"") {
            let (expansion, rest) = parse_expansion(quoted, escape, characters, &mut identify)?;
            tail = rest.trim_ascii_start();
            if expansion.is_empty() { Weight::Own } else { Weight::Expansion(expansion) }
        } else {
            let end = symbolic_separator(tail, escape, |byte| byte == b';' || Some(byte) == comment);
            let (token, rest) = tail.split_at(end);
            tail = rest;
            match token.trim_ascii() {
                b"" => Weight::Own,
                b"IGNORE" => Weight::Ignore,
                b"..." if matches!(element, Element::Undefined | Element::Ellipsis(_)) => Weight::Unique,
                token => match identify(token)? {
                    Element::Missing => Weight::Own,
                    element => Weight::Reference(element),
                },
            }
        };
        weights.push(value);
        if tail.is_empty() || comment == Some(tail[0]) { return Ok(weights); }
        tail = tail.strip_prefix(b";").ok_or(b"expected a collation weight separator".as_slice())?;
    }
}

fn parse_expansion<'a>(
    tail: &'a [u8], escape: u8, characters: SourceCharacters<'_>,
    identify: &mut impl FnMut(&[u8]) -> Result<Element, Error>,
) -> Result<(Vec<Element>, &'a [u8]), Error> {
    let mut tail = core::str::from_utf8(tail).map_err(|_| b"invalid UTF-8 in collation weights".as_slice())?;
    let escape_char = char::from(escape);
    let mut elements = Vec::new();
    while let Some(first) = tail.chars().next() {
        let rest = &tail[first.len_utf8()..];
        if first == '"' {
            if elements.is_empty() { return Err(b"empty collation weight sequence"); }
            elements.retain(|element| *element != Element::Missing);
            return Ok((elements, rest.as_bytes()));
        }
        if let Some((scalar, next)) = characters.numeric(tail.as_bytes(), escape)? {
            elements.push(Element::Character(scalar));
            tail = core::str::from_utf8(next).map_err(|_| b"invalid UTF-8 in collation weights".as_slice())?;
        } else if first == '<' && first != escape_char {
            let (_, next) = symbolic_prefix(tail.as_bytes(), escape)?;
            let end = tail.len() - next.len();
            elements.push(identify(&tail.as_bytes()[..end])?);
            tail = &tail[end..];
        } else {
            if first == escape_char { tail = rest; }
            let scalar = tail.chars().next().ok_or(b"unfinished escape inside a collation weight".as_slice())?;
            elements.push(Element::Character(scalar));
            tail = &tail[scalar.len_utf8()..];
        }
    }
    Err(b"unterminated collation weight sequence")
}

fn identify(
    name: &[u8], names: &BTreeMap<Vec<u8>, Element>, symbols: Option<&Symbols>, escape: u8, characters: SourceCharacters<'_>,
    warn: &mut dyn FnMut(Error),
) -> Result<Element, Error> {
    if name == b"UNDEFINED" {
        Ok(Element::Undefined)
    } else if let Ok(name) = symbolic_name(name, escape) {
        if let Some(element) = names.get(name.as_ref()) {
            return Ok(element.clone());
        }
        Ok(named_character(&name, symbols).map(Element::Character).unwrap_or_else(|| {
            warn(MISSING_SYMBOL);
            Element::Missing
        }))
    } else {
        character(name, symbols, escape, characters).map(Element::Character)
            .map_err(|_| b"invalid or unsupported LC_COLLATE element".as_slice())
    }
}

fn symbolic_keyword(line: &[u8], escape: u8, comment: u8) -> (&[u8], &[u8]) {
    let split = symbolic_separator(line, escape, |byte| byte.is_ascii_whitespace() || byte == comment);
    let (key, tail) = line.split_at(split);
    (key, tail.trim_ascii_start())
}

fn levels(source: &[u8]) -> Result<Vec<u8>, Error> {
    if source.is_empty() { return Ok(alloc::vec![0]); }
    let mut flags = Vec::new();
    for level in source.split(|&byte| byte == b';') {
        let mut direction = None;
        let mut position = false;
        for modifier in level.split(|&byte| byte == b',') {
            match modifier.trim_ascii() {
                b"forward" if direction.is_none() => direction = Some(0),
                b"backward" if direction.is_none() => direction = Some(BACKWARD),
                b"position" if !position => position = true,
                _ => return Err(b"invalid LC_COLLATE sort directive"),
            }
        }
        flags.push(direction.unwrap_or(0) | if position { POSITION } else { 0 });
    }
    Ok(flags)
}
