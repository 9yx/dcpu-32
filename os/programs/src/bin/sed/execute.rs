//! Execute sed commands against input, standard output and named output ports.
use alloc::vec::Vec;
use core::{mem, ops::Range};
use dcpu32_programs::io::number;
use dcpu32_user::{
    EINVAL, ENOMEM, EOVERFLOW,
    encoding::{case::CaseMapping, conversion::LocaleCodeset},
    ffi::{iswprint, locale_regex_case, wcwidth},
    regex::{CaptureError, CaptureMatcher, MatchOptions},
};
use super::script::{Address, Command, Instruction, Program, Replacement, Substitution, Translation, extend, push};

pub(super) trait Io {
    fn next(&mut self, line: &mut Vec<u8>) -> Result<bool, u32>;
    fn last(&mut self) -> Result<bool, u32>;
    fn write(&mut self, bytes: &[u8]) -> Result<(), u32>;
    fn write_file(&mut self, index: usize, bytes: &[u8]) -> Result<(), u32>;
    fn read_file(&mut self, path: &[u8]) -> Result<(), u32>;
}

pub(super) fn run(
    program: &Program<'_>, silent: bool, codeset: LocaleCodeset, io: &mut impl Io,
) -> Result<(), u32> {
    let mut matchers = Vec::new();
    for regex in &program.regexes {
        push(&mut matchers, regex.matcher()?)?;
    }
    let mut ranges = Vec::new();
    ranges.try_reserve_exact(program.instructions.len()).map_err(|_| ENOMEM)?;
    ranges.resize(program.instructions.len(), false);

    let mut state = State {
        matchers, ranges, previous: None, pattern: Vec::new(), hold: Vec::new(),
        scratch: Vec::new(), pending: Vec::new(), line: 0, replaced: false, silent, codeset,
    };
    state.process(program, io)
}

struct State<'a> {
    matchers: Vec<CaptureMatcher<'a>>,
    ranges: Vec<bool>,
    previous: Option<(usize, bool)>,
    pattern: Vec<u8>,
    hold: Vec<u8>,
    scratch: Vec<u8>,
    pending: Vec<usize>,
    line: u64,
    replaced: bool,
    silent: bool,
    codeset: LocaleCodeset,
}

impl State<'_> {
    fn process(&mut self, program: &Program<'_>, io: &mut impl Io) -> Result<(), u32> {
        while self.next(io, false)? {
            let mut cursor = 0;
            let mut deleted = false;
            let mut quit = false;
            while let Some(instruction) = program.instructions.get(cursor) {
                let (selected, continues) = self.select(cursor, instruction, io)?;
                let current = cursor;
                cursor += 1;
                if !selected {
                    if let Command::Group(end) = instruction.command {
                        cursor = end;
                    }
                    continue;
                }
                match &instruction.command {
                    Command::Group(_) | Command::Label => (),
                    Command::Branch { target, test, .. } => {
                        if !test || mem::take(&mut self.replaced) {
                            cursor = *target;
                        }
                    }
                    Command::Text(b'a', _) | Command::Read(_) => push(&mut self.pending, current)?,
                    Command::Text(b'i', text) => line(io, text)?,
                    Command::Text(b'c', text) => {
                        if !continues {
                            line(io, text)?;
                        }
                        deleted = true;
                        break;
                    }
                    Command::Text(_, _) => unreachable!(),
                    Command::Write(index) => io.write_file(*index, &self.pattern)?,
                    Command::Substitute(substitution) => {
                        if self.substitute(substitution, &program.regexes)? {
                            self.replaced = true;
                            if substitution.print {
                                line(io, &self.pattern)?;
                            }
                            if let Some(index) = substitution.file {
                                io.write_file(index, &self.pattern)?;
                            }
                        }
                    }
                    Command::Translate(Translation::Bytes(alphabet)) => {
                        for byte in &mut self.pattern {
                            *byte = alphabet[usize::from(*byte)];
                        }
                    }
                    Command::Translate(Translation::Utf8(pairs)) => self.translate_utf8(pairs)?,
                    Command::Simple(b'd') => {
                        deleted = true;
                        break;
                    }
                    Command::Simple(b'D') => {
                        if let Some(index) = self.pattern.iter().position(|&byte| byte == b'\n') {
                            self.pattern.drain(..=index);
                            cursor = 0;
                        } else {
                            deleted = true;
                            break;
                        }
                    }
                    Command::Simple(b'p') => line(io, &self.pattern)?,
                    Command::Simple(b'P') => {
                        let end = self.pattern.iter().position(|&byte| byte == b'\n').unwrap_or(self.pattern.len());
                        line(io, &self.pattern[..end])?;
                    }
                    Command::Simple(b'=') => line(io, number(self.line, &mut [0; 20]))?,
                    Command::Simple(b'l') => list(io, &self.pattern)?,
                    Command::Simple(b'q') => {
                        quit = true;
                        break;
                    }
                    Command::Simple(verb @ (b'n' | b'N')) => {
                        if *verb == b'n' && !self.silent {
                            line(io, &self.pattern)?;
                        }
                        self.flush(program, io)?;
                        if !self.next(io, *verb == b'N')? {
                            return Ok(());
                        }
                    }
                    Command::Simple(b'g') => {
                        self.pattern.clear();
                        extend(&mut self.pattern, &self.hold)?;
                    }
                    Command::Simple(b'G') => {
                        push(&mut self.pattern, b'\n')?;
                        extend(&mut self.pattern, &self.hold)?;
                    }
                    Command::Simple(b'h') => {
                        self.hold.clear();
                        extend(&mut self.hold, &self.pattern)?;
                    }
                    Command::Simple(b'H') => {
                        push(&mut self.hold, b'\n')?;
                        extend(&mut self.hold, &self.pattern)?;
                    }
                    Command::Simple(b'x') => mem::swap(&mut self.hold, &mut self.pattern),
                    Command::Simple(_) => unreachable!(),
                }
            }
            if !self.silent && !deleted {
                line(io, &self.pattern)?;
            }
            self.flush(program, io)?;
            if quit {
                break;
            }
        }
        Ok(())
    }

    fn next(&mut self, io: &mut impl Io, append: bool) -> Result<bool, u32> {
        self.scratch.clear();
        if !io.next(&mut self.scratch)? {
            return Ok(false);
        }
        self.line = self.line.checked_add(1).ok_or(EOVERFLOW)?;
        self.replaced = false;
        if append {
            push(&mut self.pattern, b'\n')?;
            extend(&mut self.pattern, &self.scratch)?;
        } else {
            mem::swap(&mut self.pattern, &mut self.scratch);
        }
        Ok(true)
    }

    fn flush(&mut self, program: &Program<'_>, io: &mut impl Io) -> Result<(), u32> {
        for index in self.pending.drain(..) {
            match &program.instructions[index].command {
                Command::Text(b'a', text) => line(io, text)?,
                Command::Read(path) => io.read_file(path)?,
                _ => unreachable!(),
            }
        }
        Ok(())
    }

    fn select(
        &mut self, index: usize, instruction: &Instruction<'_>, io: &mut impl Io,
    ) -> Result<(bool, bool), u32> {
        let Some(first) = instruction.first else { return Ok((!instruction.invert, false)) };
        let begins = if self.ranges[index] { false } else { self.matches(first, io)? };
        let selected = begins || self.ranges[index];
        let mut continues = false;
        if let Some(last) = instruction.last {
            if selected {
                let ends = match last {
                    Address::Line(end) => self.line >= end,
                    Address::Regex(_) if begins => false,
                    _ => self.matches(last, io)?,
                };
                continues = !ends;
                self.ranges[index] = continues;
            }
        }
        Ok((selected != instruction.invert, continues && !instruction.invert))
    }

    fn matches(&mut self, address: Address, io: &mut impl Io) -> Result<bool, u32> {
        match address {
            Address::Line(line) => Ok(line == self.line),
            Address::Last => io.last(),
            Address::Regex(regex) => {
                let (index, ignore_case) = self.regex(regex, false)?;
                let options = MatchOptions { ignore_case, ..MatchOptions::default() };
                self.matchers[index].find_captures_longest(&self.pattern, options, &mut [])
                    .map_err(capture_error)
            }
        }
    }

    fn regex(&mut self, regex: Option<usize>, ignore_case: bool) -> Result<(usize, bool), u32> {
        if let Some(index) = regex {
            self.previous = Some((index, ignore_case));
        }
        let (index, remembered) = self.previous.ok_or(EINVAL)?;
        Ok((index, remembered || ignore_case))
    }

    fn translate_utf8(&mut self, pairs: &[(char, char)]) -> Result<(), u32> {
        self.scratch.clear();
        let mut input = self.pattern.as_slice();
        let mut encoded = [0; 4];
        while !input.is_empty() {
            let (width, replacement) = match CaseMapping::UTF8.decode(input) {
                Some((character, width)) => {
                    let replacement = pairs.binary_search_by_key(&character, |&(from, _)| from)
                        .ok().map(|index| pairs[index].1);
                    (width, replacement)
                }
                None => (1, None),
            };
            let (bytes, rest) = input.split_at(width);
            let output = match replacement {
                Some(character) => character.encode_utf8(&mut encoded).as_bytes(),
                None => bytes,
            };
            extend(&mut self.scratch, output)?;
            input = rest;
        }
        mem::swap(&mut self.pattern, &mut self.scratch);
        Ok(())
    }

    fn substitute(&mut self, spec: &Substitution, regexes: &[dcpu32_user::regex::CaptureRegex]) -> Result<bool, u32> {
        let (index, insensitive) = self.regex(spec.regex, spec.insensitive)?;
        let highest = spec.replacement.iter().filter_map(|item| match item {
            Replacement::Capture(group) => Some(*group),
            Replacement::Byte(_) => None,
        }).max().unwrap_or(0);
        if highest > regexes[index].capture_count() {
            return Err(EINVAL);
        }
        let matcher = &mut self.matchers[index];
        let mut captures: [Option<Range<usize>>; 10] = Default::default();
        self.scratch.clear();
        let mut search = 0;
        let mut copied = 0;
        let mut count = 0u64;
        let mut replaced = false;
        let mut nonempty_end = None;
        while search <= self.pattern.len() {
            let options = MatchOptions {
                ignore_case: insensitive, not_beginning_of_line: search != 0, ..MatchOptions::default()
            };
            if !matcher.find_captures_longest(&self.pattern[search..], options, &mut captures[..=highest])
                .map_err(capture_error)?
            {
                break;
            }
            let whole = captures[0].as_ref().ok_or(EINVAL)?;
            let start = search + whole.start;
            let end = search + whole.end;
            let empty = start == end;
            if !empty || nonempty_end != Some(start) {
                count = count.checked_add(1).ok_or(EOVERFLOW)?;
                if count >= spec.occurrence {
                    extend(&mut self.scratch, &self.pattern[copied..start])?;
                    for item in &spec.replacement {
                        match item {
                            Replacement::Byte(byte) => push(&mut self.scratch, *byte)?,
                            Replacement::Capture(group) => {
                                if let Some(span) = &captures[*group] {
                                    extend(&mut self.scratch, &self.pattern[search + span.start..search + span.end])?;
                                }
                            }
                        }
                    }
                    replaced = true;
                    copied = end;
                    if !spec.global {
                        break;
                    }
                }
            }
            if !empty {
                nonempty_end = Some(end);
            }
            search = if empty {
                end + self.codeset.first_character_width(&self.pattern[end..]).max(1)
            } else {
                end
            };
        }
        if replaced {
            extend(&mut self.scratch, &self.pattern[copied..])?;
            mem::swap(&mut self.pattern, &mut self.scratch);
        }
        Ok(replaced)
    }
}

fn capture_error(error: CaptureError) -> u32 {
    match error {
        CaptureError::Resource(error) => error,
        CaptureError::Ambiguous => EINVAL,
    }
}

fn line(io: &mut impl Io, bytes: &[u8]) -> Result<(), u32> {
    io.write(bytes)?;
    io.write(b"\n")
}

fn list(io: &mut impl Io, mut bytes: &[u8]) -> Result<(), u32> {
    let ctype = locale_regex_case();
    let mut column = 0;
    while let Some(&first) = bytes.first() {
        let decoded = ctype.decode(bytes);
        let (character_bytes, rest) = bytes.split_at(decoded.map_or(1, |(_, width)| width));
        let escape: Option<&[u8]> = match first {
            b'\\' => Some(b"\\\\"),
            7 => Some(b"\\a"),
            8 => Some(b"\\b"),
            12 => Some(b"\\f"),
            b'\r' => Some(b"\\r"),
            b'\t' => Some(b"\\t"),
            11 => Some(b"\\v"),
            _ => None,
        };
        let mut octal = [0; 16];
        let (repr, columns) = if let Some(escape) = escape {
            (escape, escape.len())
        } else if let Some((character, _)) = decoded.filter(|&(ch, _)| iswprint(ch as u32) != 0) {
            (character_bytes, usize::try_from(wcwidth(character as i32)).unwrap_or(1))
        } else {
            for (&byte, digits) in character_bytes.iter().zip(octal.chunks_exact_mut(4)) {
                digits.copy_from_slice(&[b'\\', b'0' + (byte >> 6), b'0' + ((byte >> 3) & 7), b'0' + (byte & 7)]);
            }
            let len = character_bytes.len() * 4;
            (&octal[..len], len)
        };
        if column + columns > 69 {
            io.write(b"\\\n")?;
            column = 0;
        }
        io.write(repr)?;
        column += columns;
        bytes = rest;
    }
    io.write(b"$\n")
}
