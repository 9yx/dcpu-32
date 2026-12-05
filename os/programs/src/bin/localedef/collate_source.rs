//! Compile LC_COLLATE source references to relative weights.

use alloc::{collections::BTreeMap, string::String, vec::Vec};
use dcpu32_user::{
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::{RECORD_MAX, collation::{BACKWARD, COLLATE_CATEGORY, EXPANSION, MAX_LEVELS, MAX_RANK, POSITION, RANK_SHIFT, RangeWeights, UNIQUE, encoded_ordinal, max_encoded_ordinal}},
};
use super::{
    charmap_file::Symbols,
    ctype_source::character,
    source::{continues, keyword, quoted, quoted_symbols, uncomment, unicode_name},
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
}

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
) -> Result<Definition, Error> {
    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let mut definition = Definition::default();
    let mut names = BTreeMap::new();
    let mut order = BTreeMap::new();
    let mut rows = Vec::new();
    let mut finished = false;

    loop {
        let mut line = lines.next().ok_or(b"incomplete LC_COLLATE category".as_slice())?;
        let mut continued = Vec::new();
        while continues(line, escape, comment) {
            continued.extend_from_slice(&line[..line.len() - 1]);
            line = lines.next().ok_or(b"unfinished line continuation".as_slice())?;
        }
        if !continued.is_empty() {
            continued.extend_from_slice(line);
            line = &continued;
        }
        let (key, tail) = keyword(line, comment);
        if key.is_empty() { continue; }
        if key == b"END" && uncomment(tail, comment) == COLLATE_CATEGORY && finished {
            break;
        }
        if finished { return Err(b"expected END LC_COLLATE"); }

        if definition.flags.is_empty() {
            match key {
                b"copy" if names.is_empty() => {
                    if !matches!(quoted(tail, escape, comment, symbols)?.as_slice(), b"C" | b"POSIX") {
                        return Err(b"unsupported locale in copy");
                    }
                    finished = true;
                }
                b"collating-symbol" | b"collating-element" => {
                    let (name, rest) = keyword(tail, comment);
                    if !symbol_name(name) || character(name, symbols, escape, decoder).is_ok() || names.contains_key(name) {
                        return Err(b"invalid or duplicate collating name");
                    }
                    let element = if key == b"collating-element" {
                        let (from, text) = keyword(rest, comment);
                        if from != b"from" { return Err(b"expected from after collating-element name"); }
                        let (bytes, remainder) = quoted_symbols(text, escape, |_| true, |name| {
                            let scalar = match symbols {
                                Some(symbols) => symbols.get(name).copied(),
                                None => unicode_name(name).or_else(|| {
                                    let [byte] = name else { return None };
                                    byte.is_ascii_alphanumeric().then_some(char::from(*byte))
                                }),
                            };
                            scalar.ok_or(b"undefined collating-element character".as_slice())
                        })?;
                        let text = String::from_utf8(bytes).map_err(|_| b"invalid collating-element text".as_slice())?;
                        if !uncomment(remainder, comment).is_empty() || text.chars().count() < 2
                            || text.contains('\0') || names.values().any(|entry| matches!(entry, Element::Contraction(value) if value == &text))
                        {
                            return Err(b"invalid or duplicate collating-element text");
                        }
                        Element::Contraction(text)
                    } else {
                        if !uncomment(rest, comment).is_empty() { return Err(b"unexpected collating-symbol operand"); }
                        Element::Symbol(name.to_vec())
                    };
                    names.insert(name.to_vec(), element);
                }
                b"order_start" => definition.flags = levels(uncomment(tail, comment))?,
                _ => return Err(b"expected collating declaration or order_start in LC_COLLATE"),
            }
            continue;
        }

        if key == b"order_end" && uncomment(tail, comment).is_empty() {
            finished = true;
            continue;
        }
        if rows.len() + 1 >= usize::from(MAX_RANK) {
            return Err(b"too many LC_COLLATE weights");
        }
        let rank = (rows.len() + 1) as u16;
        let element = if key == b"..." {
            Element::Ellipsis(rank)
        } else {
            identify(key, &names, symbols, escape, decoder)?
        };
        if order.insert(element.clone(), rank).is_some() {
            return Err(b"duplicate LC_COLLATE element");
        }
        let weights = if uncomment(tail, comment).is_empty() {
            Vec::new()
        } else {
            if matches!(element, Element::Symbol(_)) {
                return Err(b"collating symbols cannot specify weights");
            }
            parse_weights(tail, comment, escape, &element, |token| identify(token, &names, symbols, escape, decoder))?
        };
        if weights.len() > definition.flags.len() { return Err(b"too many weights for LC_COLLATE element"); }
        rows.push((element, weights));
    }

    definition.undefined.fill((rows.len() + 1) as u16);
    let mut intervals = BTreeMap::new();
    let mut bounds_by_rank = BTreeMap::new();
    for (index, (element, _)) in rows.iter().enumerate() {
        let Element::Ellipsis(rank) = *element else { continue };
        let bound = |row: &(Element, Vec<Weight>)| match row.0 {
            Element::Character(character) => encoded_ordinal(codeset, character)
                .ok_or(b"unrepresentable character at LC_COLLATE range endpoint".as_slice()),
            _ => Err(b"LC_COLLATE range endpoints must be characters".as_slice()),
        };
        let before = index.checked_sub(1).map(|previous| bound(&rows[previous])).transpose()?.unwrap_or(0);
        let end = rows.get(index + 1).map(bound).transpose()?.unwrap_or(max_encoded_ordinal(codeset));
        if before >= end { return Err(b"LC_COLLATE range endpoints are out of encoded order"); }
        let start = before + 1;
        if start == end { continue; }
        if intervals.insert(start, (end, rank)).is_some() {
            return Err(b"overlapping LC_COLLATE ranges");
        }
        bounds_by_rank.insert(rank, (start, end));
    }
    let mut previous_end = 0;
    for (&start, &(end, _)) in &intervals {
        if start < previous_end { return Err(b"overlapping LC_COLLATE ranges"); }
        previous_end = end;
    }
    let implicit_rank = |character| {
        let ordinal = encoded_ordinal(codeset, character)?;
        let (_, &(end, rank)) = intervals.range(..=ordinal).next_back()?;
        (ordinal < end).then_some((u32::from(rank) << RANK_SHIFT) | ordinal)
    };
    if order.keys().any(|entry| matches!(entry, Element::Character(ch) if implicit_rank(*ch).is_some())) {
        return Err(b"character is both explicit and inside an LC_COLLATE range");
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
        let own = order[&element];
        let default = if matches!(element, Element::Ellipsis(_)) { own | UNIQUE } else { own };
        let mut resolved = [default; MAX_LEVELS];
        for (slot, weight) in resolved.iter_mut().zip(weights) {
            *slot = match weight {
                Weight::Own => default,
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
            Element::Symbol(_) => (),
        }
    }
    definition.ranges.sort_unstable_by_key(|range| range.start);
    Ok(definition)
}

fn encode_weights(
    ranks: &[u32], sequences: &mut BTreeMap<Vec<u32>, u16>, table: &mut Vec<u32>,
) -> Result<u16, Error> {
    if let [rank] = ranks {
        if rank & ((1 << RANK_SHIFT) - 1) == 0 { return Ok((rank >> RANK_SHIFT) as u16); }
    }
    if let Some(&offset) = sequences.get(ranks) { return Ok(offset); }
    let offset = table.len();
    if offset + ranks.len() + 1 > RECORD_MAX / 2 {
        return Err(b"LC_COLLATE expansions exceed the record size");
    }
    table.push(ranks.len() as u32);
    table.extend_from_slice(ranks);
    let offset = offset as u16 | EXPANSION;
    sequences.insert(ranks.to_vec(), offset);
    Ok(offset)
}

fn parse_weights(
    mut tail: &[u8], comment: u8, escape: u8, element: &Element,
    identify: impl Fn(&[u8]) -> Result<Element, Error>,
) -> Result<Vec<Weight>, Error> {
    let mut weights = Vec::new();
    loop {
        tail = tail.trim_ascii_start();
        let value = if let Some(quoted) = tail.strip_prefix(b"\"") {
            let (expansion, rest) = parse_expansion(quoted, escape, &identify)?;
            tail = rest.trim_ascii_start();
            Weight::Expansion(expansion)
        } else {
            let end = tail.iter().position(|&byte| byte == b';' || byte == comment).unwrap_or(tail.len());
            let (token, rest) = tail.split_at(end);
            tail = rest;
            match token.trim_ascii() {
                b"" => Weight::Own,
                b"IGNORE" => Weight::Ignore,
                b"..." if matches!(element, Element::Undefined | Element::Ellipsis(_)) => Weight::Unique,
                token => Weight::Reference(identify(token)?),
            }
        };
        weights.push(value);
        if tail.is_empty() || tail[0] == comment { return Ok(weights); }
        tail = tail.strip_prefix(b";").ok_or(b"expected a collation weight separator".as_slice())?;
    }
}

fn parse_expansion<'a>(
    tail: &'a [u8], escape: u8, identify: &impl Fn(&[u8]) -> Result<Element, Error>,
) -> Result<(Vec<Element>, &'a [u8]), Error> {
    let mut tail = core::str::from_utf8(tail).map_err(|_| b"invalid UTF-8 in collation weights".as_slice())?;
    let escape = char::from(escape);
    let mut elements = Vec::new();
    while let Some(first) = tail.chars().next() {
        let rest = &tail[first.len_utf8()..];
        if first == '"' {
            if elements.is_empty() { return Err(b"empty collation weight sequence"); }
            return Ok((elements, rest.as_bytes()));
        }
        if first == '<' && first != escape {
            let end = rest.find('>').ok_or(b"unfinished collating name inside a weight".as_slice())? + 2;
            elements.push(identify(&tail.as_bytes()[..end])?);
            tail = &tail[end..];
        } else {
            if first == escape { tail = rest; }
            let scalar = tail.chars().next().ok_or(b"unfinished escape inside a collation weight".as_slice())?;
            elements.push(Element::Character(scalar));
            tail = &tail[scalar.len_utf8()..];
        }
    }
    Err(b"unterminated collation weight sequence")
}

fn symbol_name(name: &[u8]) -> bool {
    name.strip_prefix(b"<").and_then(|name| name.strip_suffix(b">")).is_some_and(|name| {
        !name.is_empty() && !name.iter().any(|byte| byte.is_ascii_whitespace() || matches!(byte, b'<' | b'>'))
    })
}

fn identify(
    name: &[u8], names: &BTreeMap<Vec<u8>, Element>, symbols: Option<&Symbols>, escape: u8, decoder: Converter,
) -> Result<Element, Error> {
    if name == b"UNDEFINED" {
        Ok(Element::Undefined)
    } else if let Some(element) = names.get(name) {
        Ok(element.clone())
    } else {
        character(name, symbols, escape, decoder).map(Element::Character)
            .map_err(|_| b"invalid or unsupported LC_COLLATE element".as_slice())
    }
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
        if flags.len() > MAX_LEVELS { return Err(b"too many LC_COLLATE sort levels"); }
    }
    Ok(flags)
}
