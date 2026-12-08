//! Parse a sed script into commands with resolved branch and group targets.
use alloc::vec::Vec;
use dcpu32_user::{
    EINVAL, ENOMEM, EOVERFLOW,
    encoding::{case::CaseMapping, conversion::LocaleCodeset},
    ffi::locale_regex_class,
    locale_data::collation::CollationRecord,
    regex::{CaptureRegex, CompileError, Syntax},
};

pub(super) fn push<T>(values: &mut Vec<T>, value: T) -> Result<(), u32> {
    values.try_reserve(1).map_err(|_| ENOMEM)?;
    values.push(value);
    Ok(())
}

pub(super) fn extend(values: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    values.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    values.extend_from_slice(bytes);
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum Address {
    Line(u64),
    Last,
    Regex(Option<usize>),
}

pub(super) struct Instruction<'a> {
    pub(super) first: Option<Address>,
    pub(super) last: Option<Address>,
    pub(super) invert: bool,
    pub(super) command: Command<'a>,
}

pub(super) enum Replacement {
    Byte(u8),
    Capture(usize),
}

pub(super) struct Substitution {
    pub(super) regex: Option<usize>,
    pub(super) replacement: Vec<Replacement>,
    pub(super) occurrence: u64,
    pub(super) global: bool,
    pub(super) insensitive: bool,
    pub(super) print: bool,
    pub(super) file: Option<usize>,
}

pub(super) enum Translation {
    Bytes(Vec<u8>),
    Utf8(Vec<(char, char)>),
}

pub(super) enum Command<'a> {
    Group(usize),
    Label,
    Branch { label: &'a [u8], target: usize, test: bool },
    Text(u8, Vec<u8>),
    Read(&'a [u8]),
    Write(usize),
    Substitute(Substitution),
    Translate(Translation),
    Simple(u8),
}

pub(super) struct Program<'a> {
    pub(super) instructions: Vec<Instruction<'a>>,
    pub(super) regexes: Vec<CaptureRegex>,
    pub(super) outputs: Vec<&'a [u8]>,
}

pub(super) fn compile<'a>(
    source: &'a [u8], extended: bool, case: CaseMapping, collation: Option<CollationRecord<'static>>,
    codeset: LocaleCodeset,
) -> Result<Program<'a>, u32> {
    Parser {
        rest: source, syntax: if extended { Syntax::Extended { minimal: false } } else { Syntax::Basic },
        case, collation, codeset,
        program: Program { instructions: Vec::new(), regexes: Vec::new(), outputs: Vec::new() },
        groups: Vec::new(), labels: Vec::new(),
    }.parse()
}

struct Parser<'a> {
    rest: &'a [u8],
    syntax: Syntax,
    case: CaseMapping,
    collation: Option<CollationRecord<'static>>,
    codeset: LocaleCodeset,
    program: Program<'a>,
    groups: Vec<usize>,
    labels: Vec<(&'a [u8], usize)>,
}

impl<'a> Parser<'a> {
    fn parse(mut self) -> Result<Program<'a>, u32> {
        loop {
            self.rest = self.rest.trim_ascii_start();
            match self.rest.first() {
                None => break,
                Some(b';') => self.rest = &self.rest[1..],
                Some(b'#') => { self.line(); }
                Some(b'}') => {
                    self.rest = &self.rest[1..];
                    let index = self.groups.pop().ok_or(EINVAL)?;
                    self.program.instructions[index].command = Command::Group(self.program.instructions.len());
                    self.finish_command()?;
                }
                Some(_) => self.instruction()?,
            }
        }
        if !self.groups.is_empty() {
            return Err(EINVAL);
        }
        let end = self.program.instructions.len();
        for instruction in &mut self.program.instructions {
            if let Command::Branch { label, target, .. } = &mut instruction.command {
                *target = if label.is_empty() { end } else {
                    self.labels.iter().find(|(name, _)| *name == *label).ok_or(EINVAL)?.1
                };
            }
        }
        Ok(self.program)
    }

    fn instruction(&mut self) -> Result<(), u32> {
        let first = self.address()?;
        self.blanks();
        let last = if self.rest.first() == Some(&b',') {
            self.rest = &self.rest[1..];
            self.blanks();
            first.ok_or(EINVAL)?;
            Some(self.address()?.ok_or(EINVAL)?)
        } else {
            None
        };
        self.blanks();
        let invert = self.rest.first() == Some(&b'!');
        if invert {
            self.rest = &self.rest[1..];
            self.blanks();
        }
        let (&verb, rest) = self.rest.split_first().ok_or(EINVAL)?;
        self.rest = rest;
        if (last.is_some() && matches!(verb, b'a' | b'i' | b'q' | b'r' | b'='))
            || (verb == b':' && (first.is_some() || invert))
        {
            return Err(EINVAL);
        }
        let index = self.program.instructions.len();
        let command = match verb {
            b'{' => {
                push(&mut self.groups, index)?;
                Command::Group(0)
            }
            b':' => {
                let label = self.label();
                if label.is_empty() || self.labels.iter().any(|&(name, _)| name == label) {
                    return Err(EINVAL);
                }
                push(&mut self.labels, (label, index))?;
                Command::Label
            }
            b'b' | b't' => Command::Branch { label: self.label(), target: 0, test: verb == b't' },
            b'a' | b'i' | b'c' => Command::Text(verb, self.text()?),
            b'r' => Command::Read(self.path()?),
            b'w' => Command::Write(self.output()?),
            b's' => Command::Substitute(self.substitution()?),
            b'y' => Command::Translate(self.translation()?),
            b'd' | b'D' | b'p' | b'P' | b'=' | b'l' | b'q' | b'n' | b'N'
                | b'g' | b'G' | b'h' | b'H' | b'x' => Command::Simple(verb),
            _ => return Err(EINVAL),
        };
        if !matches!(command, Command::Group(_) | Command::Text(_, _)) {
            self.finish_command()?;
        }
        push(&mut self.program.instructions, Instruction { first, last, invert, command })
    }

    fn address(&mut self) -> Result<Option<Address>, u32> {
        match self.rest.first() {
            Some(b'0'..=b'9') => Ok(Some(Address::Line(self.number()?))),
            Some(b'$') => {
                self.rest = &self.rest[1..];
                Ok(Some(Address::Last))
            }
            Some(b'/') => {
                self.rest = &self.rest[1..];
                self.regex(b"/").map(|value| Some(Address::Regex(value)))
            }
            Some(b'\\') => {
                self.rest = &self.rest[1..];
                let delimiter = self.delimiter()?;
                self.regex(delimiter).map(|value| Some(Address::Regex(value)))
            }
            _ => Ok(None),
        }
    }

    fn substitution(&mut self) -> Result<Substitution, u32> {
        let delimiter = self.delimiter()?;
        let regex = self.regex(delimiter)?;
        let mut replacement = Vec::new();
        loop {
            if let Some(rest) = self.rest.strip_prefix(delimiter) {
                self.rest = rest;
                break;
            }
            let (&byte, rest) = self.rest.split_first().ok_or(EINVAL)?;
            self.rest = rest;
            let item = match byte {
                b'&' => Replacement::Capture(0),
                b'\\' => {
                    if let Some(rest) = self.rest.strip_prefix(delimiter) {
                        self.rest = rest;
                        for &byte in delimiter {
                            push(&mut replacement, Replacement::Byte(byte))?;
                        }
                        continue;
                    }
                    let (&byte, rest) = self.rest.split_first().ok_or(EINVAL)?;
                    self.rest = rest;
                    if byte.is_ascii_digit() {
                        Replacement::Capture(usize::from(byte - b'0'))
                    } else {
                        Replacement::Byte(byte)
                    }
                }
                b'\n' => return Err(EINVAL),
                byte => Replacement::Byte(byte),
            };
            push(&mut replacement, item)?;
        }
        if let Some(index) = regex {
            let count = self.program.regexes[index].capture_count();
            if replacement.iter().any(|item| matches!(item, Replacement::Capture(group) if *group > count)) {
                return Err(EINVAL);
            }
        }
        let mut result = Substitution {
            regex, replacement, occurrence: 1, global: false, insensitive: false, print: false, file: None,
        };
        let mut has_number = false;
        loop {
            self.blanks();
            match self.rest.first() {
                Some(b'0'..=b'9') if !has_number => {
                    result.occurrence = self.number()?;
                    has_number = true;
                    continue;
                }
                Some(b'g') => result.global = true,
                Some(b'i') => result.insensitive = true,
                Some(b'p') => result.print = true,
                Some(b'w') => {
                    self.rest = &self.rest[1..];
                    result.file = Some(self.output()?);
                    break;
                }
                _ => break,
            }
            self.rest = &self.rest[1..];
        }
        Ok(result)
    }

    fn translation(&mut self) -> Result<Translation, u32> {
        let delimiter = self.delimiter()?;
        let source = self.translation_string(delimiter)?;
        let dest = self.translation_string(delimiter)?;
        if self.codeset.name() == LocaleCodeset::UTF8.name() && !(source.is_ascii() && dest.is_ascii()) {
            let source = core::str::from_utf8(&source).map_err(|_| EINVAL)?;
            let dest = core::str::from_utf8(&dest).map_err(|_| EINVAL)?;
            if source.chars().count() != dest.chars().count() {
                return Err(EINVAL);
            }
            let mut pairs = Vec::new();
            for pair in source.chars().zip(dest.chars()) {
                push(&mut pairs, pair)?;
            }
            pairs.sort_unstable_by_key(|&(from, _)| from);
            if pairs.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Err(EINVAL);
            }
            return Ok(Translation::Utf8(pairs));
        }
        if source.len() != dest.len() {
            return Err(EINVAL);
        }
        let mut alphabet = Vec::new();
        alphabet.try_reserve_exact(256).map_err(|_| ENOMEM)?;
        alphabet.extend(0..=u8::MAX);
        for (from, to) in source.into_iter().zip(dest) {
            alphabet[usize::from(from)] = to;
        }
        Ok(Translation::Bytes(alphabet))
    }

    fn translation_string(&mut self, delimiter: &[u8]) -> Result<Vec<u8>, u32> {
        let mut bytes = Vec::new();
        loop {
            if let Some(rest) = self.rest.strip_prefix(delimiter) {
                self.rest = rest;
                return Ok(bytes);
            }
            let (&byte, rest) = self.rest.split_first().ok_or(EINVAL)?;
            self.rest = rest;
            let value = match byte {
                b'\\' => {
                    if let Some(rest) = self.rest.strip_prefix(delimiter) {
                        self.rest = rest;
                        extend(&mut bytes, delimiter)?;
                        continue;
                    }
                    let (&escaped, rest) = self.rest.split_first().ok_or(EINVAL)?;
                    self.rest = rest;
                    if escaped == b'n' { b'\n' } else { escaped }
                }
                b'\n' => return Err(EINVAL),
                byte => byte,
            };
            push(&mut bytes, value)?;
        }
    }

    fn regex(&mut self, delimiter: &[u8]) -> Result<Option<usize>, u32> {
        let mut bytes = Vec::new();
        let mut bracket = false;
        let mut leading = false;
        while !self.rest.is_empty() {
            if let Some(rest) = self.rest.strip_prefix(delimiter).filter(|_| !bracket) {
                self.rest = rest;
                if bytes.is_empty() {
                    return Ok(None);
                }
                // A later substitution can reuse an earlier address with the i flag.
                let regex = CaptureRegex::compile_with_ctype(
                    &bytes, self.syntax, locale_regex_class, self.collation, self.case, true,
                ).map_err(|error| match error {
                    CompileError::Syntax(_) => EINVAL,
                    CompileError::Space => ENOMEM,
                })?;
                let index = self.program.regexes.len();
                push(&mut self.program.regexes, regex)?;
                return Ok(Some(index));
            }
            let (&byte, rest) = self.rest.split_first().ok_or(EINVAL)?;
            self.rest = rest;
            if byte == b'\n' {
                return Err(EINVAL);
            }
            if byte == b'\\' {
                if let Some(rest) = self.rest.strip_prefix(delimiter) {
                    self.rest = rest;
                    if let [byte] = delimiter {
                        // Quoting a literal parenthesis or brace would introduce BRE syntax.
                        let operators: &[u8] = match self.syntax {
                            Syntax::Basic => b".[*^$",
                            Syntax::Extended { .. } => b".[*^$()+?{|",
                        };
                        if operators.contains(byte) {
                            push(&mut bytes, b'\\')?;
                        }
                    }
                    extend(&mut bytes, delimiter)?;
                } else {
                    let (&escaped, rest) = self.rest.split_first().ok_or(EINVAL)?;
                    self.rest = rest;
                    if escaped == b'n' {
                        push(&mut bytes, b'\n')?;
                    } else {
                        extend(&mut bytes, &[b'\\', escaped])?;
                    }
                }
                leading = false;
                continue;
            }
            if bracket && byte == b'[' {
                if let Some(&kind @ (b':' | b'.' | b'=')) = self.rest.first() {
                    let end = self.rest.windows(2).position(|pair| pair == [kind, b']']).ok_or(EINVAL)? + 2;
                    push(&mut bytes, byte)?;
                    extend(&mut bytes, &self.rest[..end])?;
                    self.rest = &self.rest[end..];
                    leading = false;
                    continue;
                }
            }
            if !bracket && byte == b'[' {
                bracket = true;
                leading = true;
            } else if bracket && !(leading && byte == b'^' && bytes.last() == Some(&b'[')) {
                if byte == b']' && !leading {
                    bracket = false;
                }
                leading = false;
            }
            push(&mut bytes, byte)?;
        }
        Err(EINVAL)
    }

    fn output(&mut self) -> Result<usize, u32> {
        let path = self.path()?;
        if let Some(index) = self.program.outputs.iter().position(|&previous| previous == path) {
            return Ok(index);
        }
        let index = self.program.outputs.len();
        push(&mut self.program.outputs, path)?;
        Ok(index)
    }

    fn path(&mut self) -> Result<&'a [u8], u32> {
        self.blanks();
        let path = self.line();
        if path.is_empty() { Err(EINVAL) } else { Ok(path) }
    }

    fn text(&mut self) -> Result<Vec<u8>, u32> {
        self.blanks();
        if let Some(rest) = self.rest.strip_prefix(b"\\\n") {
            self.rest = rest;
        }
        let mut text = Vec::new();
        while let Some((&byte, rest)) = self.rest.split_first() {
            self.rest = rest;
            if byte == b'\n' {
                break;
            }
            let byte = if byte == b'\\' {
                let (&escaped, rest) = self.rest.split_first().ok_or(EINVAL)?;
                self.rest = rest;
                escaped
            } else {
                byte
            };
            push(&mut text, byte)?;
        }
        Ok(text)
    }

    fn delimiter(&mut self) -> Result<&'a [u8], u32> {
        let &byte = self.rest.first().ok_or(EINVAL)?;
        if matches!(byte, b'\\' | b'\n') {
            return Err(EINVAL);
        }
        let (delimiter, rest) = self.rest.split_at(self.codeset.first_character_width(self.rest));
        self.rest = rest;
        Ok(delimiter)
    }

    fn number(&mut self) -> Result<u64, u32> {
        let mut value = 0u64;
        while let Some((&digit @ b'0'..=b'9', rest)) = self.rest.split_first() {
            value = value.checked_mul(10).and_then(|n| n.checked_add(u64::from(digit - b'0')))
                .ok_or(EOVERFLOW)?;
            self.rest = rest;
        }
        if value == 0 { Err(EINVAL) } else { Ok(value) }
    }

    fn blanks(&mut self) {
        while let Some((b' ' | b'\t', rest)) = self.rest.split_first() {
            self.rest = rest;
        }
    }

    fn line(&mut self) -> &'a [u8] {
        let end = self.rest.iter().position(|&byte| byte == b'\n').unwrap_or(self.rest.len());
        let value = &self.rest[..end];
        self.rest = &self.rest[end..];
        value
    }

    fn label(&mut self) -> &'a [u8] {
        self.blanks();
        let end = self.rest.iter().position(|&byte| matches!(byte, b'\n' | b';' | b'}'))
            .unwrap_or(self.rest.len());
        let value = self.rest[..end].trim_ascii_end();
        self.rest = &self.rest[end..];
        value
    }

    fn finish_command(&mut self) -> Result<(), u32> {
        self.blanks();
        match self.rest.first() {
            Some(b'\n' | b';') => { self.rest = &self.rest[1..]; Ok(()) }
            None | Some(b'}') => Ok(()),
            _ => Err(EINVAL),
        }
    }
}
