//! POSIX pax pathname substitutions over the guest's BRE engine.
use super::{
    NAME,
    archive::{Kind, Member},
    stream::{self, Fd},
};
use alloc::{borrow::Cow, collections::BTreeMap, rc::Rc, vec::Vec};
use core::ops::Range;
use dcpu32_programs::io::{diagnostic, write_all};
use dcpu32_user::{
    EINVAL, EIO, ENAMETOOLONG, O_CLOEXEC, O_NOCTTY, O_RDWR, PATH_MAX, open,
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

fn apply(rules: &[Rule], member: &mut Member) -> Result<bool, u32> {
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

pub(super) struct Naming<'a> {
    rules: &'a [Rule],
    prompt: Option<Prompt>,
    interactive: bool,
}

impl<'a> Naming<'a> {
    pub fn new(rules: &'a [Rule], interactive: bool) -> Result<Self, u32> {
        let prompt = if interactive {
            Some(Prompt::open()?)
        } else {
            None
        };
        Ok(Self {
            rules,
            prompt,
            interactive,
        })
    }

    pub fn repair(&mut self, name: &[u8], target: bool) -> Result<Option<Vec<u8>>, u32> {
        if self.prompt.is_none() {
            self.prompt = Some(Prompt::open()?);
        }
        let prompt = self.prompt.as_ref().ok_or(EIO)?;
        let answer = prompt.ask(name, target)?;
        Ok((!answer.is_empty()).then_some(answer))
    }

    pub fn listed_hardlink(&self, member: &mut Member, target: &[u8]) -> Result<(), u32> {
        member.kind = Kind::Hardlink;
        member.target.extend_from_slice(target);
        replace(self.rules, &mut member.target, false, false)?;
        if member.target.is_empty() {
            member.target.extend_from_slice(target);
        }
        Ok(())
    }

    pub fn apply(&mut self, member: &mut Member) -> Result<bool, u32> {
        if !self.interactive {
            return apply(self.rules, member);
        }
        let prompt = self.prompt.as_mut().ok_or(EIO)?;
        let original = member.name.clone();
        let target = (member.kind == Kind::Hardlink).then(|| member.target.clone());
        if !apply(self.rules, member)? {
            return Ok(false);
        }
        let answer = prompt.ask(&member.name, false)?;
        if answer.is_empty() {
            return Ok(false);
        }
        if let Some(changed) = target.as_deref().and_then(|path| prompt.changed.get(path)) {
            member.target.clone_from(changed);
        }
        if answer != b"." && answer != member.name {
            prompt.changed.insert(original, answer.clone());
            member.name = answer;
        } else {
            prompt.changed.remove(&original);
        }
        Ok(true)
    }

    pub fn rewritten<'m>(&mut self, member: &'m Member) -> Result<Option<Cow<'m, Member>>, u32> {
        if self.rules.is_empty() && !self.interactive {
            return Ok(Some(Cow::Borrowed(member)));
        }
        let mut renamed = member.clone();
        Ok(self.apply(&mut renamed)?.then_some(Cow::Owned(renamed)))
    }
}

struct Prompt {
    tty: Fd,
    changed: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl Prompt {
    fn open() -> Result<Self, u32> {
        let tty = open(b"/dev/tty", O_RDWR | O_NOCTTY | O_CLOEXEC)
            .inspect_err(|_| diagnostic(NAME, b"/dev/tty", b"cannot open terminal for renaming"))?;
        Ok(Self {
            tty: Fd(tty),
            changed: BTreeMap::new(),
        })
    }

    fn ask(&self, name: &[u8], target: bool) -> Result<Vec<u8>, u32> {
        write_all(
            self.tty.0,
            if target {
                b"replace link target "
            } else {
                b"rename "
            },
        )?;
        if core::str::from_utf8(name).is_ok_and(|text| !text.chars().any(char::is_control)) {
            write_all(self.tty.0, name)?;
        } else {
            let printable: Vec<_> = name
                .iter()
                .copied()
                .flat_map(core::ascii::escape_default)
                .collect();
            write_all(self.tty.0, &printable)?;
        }
        write_all(self.tty.0, b"? ")?;
        let mut line = Vec::new();
        let mut byte = [0];
        // Do not read ahead into the next prompt or the parent shell.
        loop {
            if stream::read_some(self.tty.0, &mut byte)? == 0 {
                diagnostic(NAME, b"/dev/tty", b"end of input while renaming");
                return Err(EIO);
            }
            match byte[0] {
                b'\n' => return Ok(line),
                0 => return Err(EINVAL),
                _ => append(&mut line, &byte)?,
            }
        }
    }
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
