//! Compile LC_COLLATE source references to relative weights.

use alloc::{collections::{BTreeMap, BTreeSet}, vec::Vec};
use dcpu32_user::{
    encoding::conversion::{Converter, LocaleCodeset},
    locale_data::collation::{BACKWARD, COLLATE_CATEGORY, MAX_LEVELS, MAX_RANK, POSITION, UNIQUE},
};
use super::{
    charmap_file::Symbols,
    ctype_source::character,
    source::{continues, keyword, quoted, uncomment},
};

type Error = &'static [u8];
type Weights = [u16; MAX_LEVELS];

#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum Element {
    Character(char),
    Symbol(Vec<u8>),
    Undefined,
}

enum Weight {
    Own,
    Ignore,
    Unique,
    Reference(Element),
}

#[derive(Default)]
pub(super) struct Definition {
    pub flags: Vec<u8>,
    pub undefined: Weights,
    pub rows: BTreeMap<char, Weights>,
}

pub(super) fn parse<'a>(
    lines: &mut impl Iterator<Item = &'a [u8]>, escape: u8, comment: u8,
    symbols: Option<&Symbols>, codeset: LocaleCodeset,
) -> Result<Definition, Error> {
    let decoder = Converter::new(b"UTF-8", codeset.name()).unwrap();
    let mut definition = Definition::default();
    let mut anchors = BTreeSet::new();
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
                b"copy" if anchors.is_empty() => {
                    if !matches!(quoted(tail, escape, comment, symbols)?.as_slice(), b"C" | b"POSIX") {
                        return Err(b"unsupported locale in copy");
                    }
                    finished = true;
                }
                b"collating-symbol" => {
                    let name = uncomment(tail, comment);
                    if !symbol_name(name) || character(name, symbols, escape, decoder).is_ok()
                        || !anchors.insert(name.to_vec())
                    {
                        return Err(b"invalid or duplicate collating symbol");
                    }
                }
                b"order_start" => definition.flags = levels(uncomment(tail, comment))?,
                _ => return Err(b"expected collating-symbol or order_start in LC_COLLATE"),
            }
            continue;
        }

        let tail = uncomment(tail, comment);
        if key == b"order_end" && tail.is_empty() {
            finished = true;
            continue;
        }
        let element = identify(key, &anchors, symbols, escape, decoder)?;
        if rows.len() + 1 >= usize::from(MAX_RANK) {
            return Err(b"too many LC_COLLATE weights");
        }
        let rank = (rows.len() + 1) as u16;
        if order.insert(element.clone(), rank).is_some() {
            return Err(b"duplicate LC_COLLATE element");
        }
        let mut weights = Vec::new();
        if !tail.is_empty() {
            if matches!(element, Element::Symbol(_)) {
                return Err(b"collating symbols cannot specify weights");
            }
            for field in tail.split(|&byte| byte == b';') {
                weights.push(match field.trim_ascii() {
                    b"" => Weight::Own,
                    b"IGNORE" => Weight::Ignore,
                    b"..." if element == Element::Undefined => Weight::Unique,
                    field => Weight::Reference(identify(field, &anchors, symbols, escape, decoder)?),
                });
            }
        }
        if weights.len() > definition.flags.len() { return Err(b"too many weights for LC_COLLATE element"); }
        rows.push((element, weights));
    }

    definition.undefined.fill((rows.len() + 1) as u16);
    for (element, weights) in rows {
        let own = order[&element];
        let mut resolved = [own; MAX_LEVELS];
        for (slot, weight) in resolved.iter_mut().zip(weights) {
            *slot = match weight {
                Weight::Own => own,
                Weight::Ignore => 0,
                Weight::Unique => own | UNIQUE,
                Weight::Reference(element) => *order.get(&element).ok_or(b"weight missing from collation order".as_slice())?,
            };
        }
        match element {
            Element::Undefined => definition.undefined = resolved,
            Element::Character(character) => { definition.rows.insert(character, resolved); }
            Element::Symbol(_) => (),
        }
    }
    Ok(definition)
}

fn symbol_name(name: &[u8]) -> bool {
    name.strip_prefix(b"<").and_then(|name| name.strip_suffix(b">")).is_some_and(|name| {
        !name.is_empty() && !name.iter().any(|byte| byte.is_ascii_whitespace() || matches!(byte, b'<' | b'>'))
    })
}

fn identify(
    name: &[u8], anchors: &BTreeSet<Vec<u8>>, symbols: Option<&Symbols>, escape: u8, decoder: Converter,
) -> Result<Element, Error> {
    if name == b"UNDEFINED" {
        Ok(Element::Undefined)
    } else if anchors.contains(name) {
        Ok(Element::Symbol(name.to_vec()))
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
