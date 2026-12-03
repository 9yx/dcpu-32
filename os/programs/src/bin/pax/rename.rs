//! POSIX pax pathname substitutions over the guest's BRE engine.
use super::archive::{Kind, Member};
use alloc::{borrow::Cow, rc::Rc, vec::Vec};
use core::ops::Range;
use dcpu32_programs::io::write_all;
use dcpu32_user::{
    EINVAL, ENAMETOOLONG, PATH_MAX,
    regex::{CaptureError, CaptureRegex, MatchOptions, Syntax},
};

enum Item {
    Byte(u8),
    Capture(usize),
}

pub(super) struct Rule {
    regex: Rc<CaptureRegex>,
    items: Vec<Item>,
    highest: usize,
    global: bool,
    print: bool,
    symlink: bool,
}

impl Rule {
    pub fn parse(input: &[u8], previous: Option<&Self>) -> Result<Self, ()> {
        let (delimiter, input) = delimiter(input)?;
        let (pattern, mut rest) = pattern(input, delimiter)?;
        let regex = if pattern.is_empty() {
            Rc::clone(&previous.ok_or(())?.regex)
        } else {
            Rc::new(CaptureRegex::compile(&pattern, Syntax::Basic).map_err(|_| ())?)
        };
        let mut items = Vec::new();
        let mut highest = 0;
        loop {
            if let Some(tail) = rest.strip_prefix(delimiter) {
                rest = tail;
                break;
            }
            items.push(match take(&mut rest)? {
                b'&' => Item::Capture(0),
                b'\\' => {
                    if let Some(tail) = rest.strip_prefix(delimiter) {
                        items.extend(delimiter.iter().copied().map(Item::Byte));
                        rest = tail;
                        continue;
                    }
                    match take(&mut rest)? {
                        byte @ b'1'..=b'9' => {
                            let group = usize::from(byte - b'0');
                            highest = highest.max(group);
                            Item::Capture(group)
                        }
                        literal => Item::Byte(literal),
                    }
                }
                literal => Item::Byte(literal),
            });
        }
        if highest > regex.capture_count() {
            return Err(());
        }
        let mut rule = Self {
            regex,
            items,
            highest,
            global: false,
            print: false,
            symlink: false,
        };
        for flag in rest {
            match flag {
                b'g' => rule.global = true,
                b'p' => rule.print = true,
                b's' => rule.symlink = false,
                b'S' => rule.symlink = true,
                _ => return Err(()),
            }
        }
        Ok(rule)
    }

    fn replace(&self, input: &[u8]) -> Result<Option<Vec<u8>>, u32> {
        let mut matcher = self.regex.matcher()?;
        let mut captures: [Option<Range<usize>>; 10] = Default::default();
        let mut output = Vec::new();
        let mut search = 0;
        let mut copied = 0;
        let mut changed = false;
        let mut nonempty_end = None;
        while search <= input.len() {
            let options = MatchOptions {
                not_beginning_of_line: search != 0,
                ..MatchOptions::default()
            };
            let found = matcher
                .find_captures_longest(&input[search..], options, &mut captures[..=self.highest])
                .map_err(|error| match error {
                    CaptureError::Resource(error) => error,
                    CaptureError::Ambiguous => EINVAL,
                })?;
            if !found {
                break;
            }
            let whole = captures[0].as_ref().ok_or(EINVAL)?;
            let start = search + whole.start;
            let end = search + whole.end;
            let empty = start == end;
            if !empty || nonempty_end != Some(start) {
                append(&mut output, &input[copied..start])?;
                for item in &self.items {
                    match item {
                        Item::Byte(byte) => append(&mut output, core::slice::from_ref(byte))?,
                        Item::Capture(group) => {
                            if let Some(span) = &captures[*group] {
                                append(
                                    &mut output,
                                    &input[search + span.start..search + span.end],
                                )?;
                            }
                        }
                    }
                }
                copied = end;
                changed = true;
                if !self.global {
                    break;
                }
            }
            if !empty {
                nonempty_end = Some(end);
            }
            search = end + usize::from(empty);
        }
        if !changed {
            return Ok(None);
        }
        append(&mut output, &input[copied..])?;
        Ok(Some(output))
    }
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    if bytes.len() >= PATH_MAX - output.len() {
        return Err(ENAMETOOLONG);
    }
    output.extend_from_slice(bytes);
    Ok(())
}

pub(super) fn apply(rules: &[Rule], member: &mut Member) -> Result<bool, u32> {
    if rules.is_empty() {
        return Ok(true);
    }
    replace(rules, &mut member.name, false, true)?;
    if member.name.is_empty() {
        return Ok(false);
    }
    if matches!(member.kind, Kind::Hardlink | Kind::Symlink) {
        replace(
            rules,
            &mut member.target,
            member.kind == Kind::Symlink,
            false,
        )?;
        // A suppressed hard-link target has no destination pathname.
        if member.kind == Kind::Hardlink && member.target.is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(super) fn rewritten<'a>(
    rules: &[Rule],
    member: &'a Member,
) -> Result<Option<Cow<'a, Member>>, u32> {
    if rules.is_empty() {
        return Ok(Some(Cow::Borrowed(member)));
    }
    let mut renamed = member.clone();
    Ok(apply(rules, &mut renamed)?.then_some(Cow::Owned(renamed)))
}

fn replace(rules: &[Rule], name: &mut Vec<u8>, symlink: bool, print: bool) -> Result<(), u32> {
    for rule in rules.iter().filter(|rule| !symlink || rule.symlink) {
        if let Some(changed) = rule.replace(name)? {
            if print && rule.print {
                write_all(2, name)?;
                write_all(2, b" >> ")?;
                write_all(2, &changed)?;
                write_all(2, b"\n")?;
            }
            *name = changed;
            break;
        }
    }
    Ok(())
}

fn take(rest: &mut &[u8]) -> Result<u8, ()> {
    let (&byte, tail) = rest.split_first().ok_or(())?;
    *rest = tail;
    Ok(byte)
}

fn delimiter(input: &[u8]) -> Result<(&[u8], &[u8]), ()> {
    let width = match input.first().copied().ok_or(())? {
        0 => return Err(()),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 1,
    };
    let width = if input
        .get(..width)
        .is_some_and(|bytes| core::str::from_utf8(bytes).is_ok())
    {
        width
    } else {
        1
    };
    Ok(input.split_at(width))
}

fn pattern<'a>(mut rest: &'a [u8], delimiter: &[u8]) -> Result<(Vec<u8>, &'a [u8]), ()> {
    let mut output = Vec::new();
    let mut bracket = None;
    loop {
        if bracket.is_none() {
            if let Some(tail) = rest.strip_prefix(delimiter) {
                return Ok((output, tail));
            }
        }
        let byte = take(&mut rest)?;
        if byte == b'\\' {
            if let Some(tail) = rest.strip_prefix(delimiter) {
                // Preserve a quoted BRE operator if it doubles as the delimiter.
                if delimiter.len() == 1 && b".[*^$\\".contains(&delimiter[0]) {
                    output.push(b'\\');
                }
                output.extend_from_slice(delimiter);
                rest = tail;
            } else {
                output.push(b'\\');
                output.push(take(&mut rest)?);
            }
            continue;
        }
        if let Some(start) = bracket {
            if byte == b'[' {
                if let Some(&kind @ (b':' | b'.' | b'=')) = rest.first() {
                    let end = rest
                        .windows(2)
                        .position(|pair| pair == [kind, b']'])
                        .ok_or(())?
                        + 2;
                    output.push(byte);
                    output.extend_from_slice(&rest[..end]);
                    rest = &rest[end..];
                    continue;
                }
            }
            if byte == b']' && !matches!(&output[start..], b"[" | b"[^") {
                bracket = None;
            }
        } else if byte == b'[' {
            bracket = Some(output.len());
        }
        output.push(byte);
    }
}
