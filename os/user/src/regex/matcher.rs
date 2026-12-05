//! Existence matching with a Thompson NFA and a capture-aware BRE executor.

mod compiler;
mod captures;
mod priority;
mod references;
pub use captures::{CaptureError, CaptureMatcher, CaptureRegex};
#[cfg(not(target_arch = "dcpu32"))]
mod host_buffer;
#[cfg(not(target_arch = "dcpu32"))]
use host_buffer::Buffer;
#[cfg(target_arch = "dcpu32")]
use crate::allocator::Buffer;

use super::{Bracket, Syntax, SyntaxError};
use core::{mem, ops::Range};
use crate::{
    encoding::case::CaseMapping,
    locale_data::collation::CollationRecord,
    pattern::{collating::Term, FNM_NOESCAPE, Pattern},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompileError {
    Syntax(SyntaxError),
    Space,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MatchOptions {
    pub ignore_case: bool,
    pub newline_sensitive: bool,
    pub not_beginning_of_line: bool,
    pub not_end_of_line: bool,
}

#[derive(Clone, Copy, Debug)]
enum Instruction {
    Literal(u8),
    Any,
    Utf8Any(usize),
    Scalar { character: char, width: usize },
    Bracket(usize),
    Byte,
    Collating { index: usize, width: usize },
    Start,
    End,
    Jump(usize),
    Split(usize),
    CaptureStart { index: u16, clear_to: u16, rank: u16, optional: bool },
    CaptureEnd { index: u16, empty_exit: usize },
    RankStart { rank: u16, shortest: bool },
    RankEnd,
    Reference(u8),
    Accept,
}

#[derive(Clone, Copy)]
struct LocalizedBracket {
    offset: usize,
    start: usize,
    end: usize,
    negated: bool,
}

pub struct Regex {
    code: Buffer<Instruction>,
    brackets: Buffer<Bracket>,
    localized: Buffer<LocalizedBracket>,
    terms: Buffer<Term<'static>>,
    pattern: Buffer<u8>,
    collation: Option<CollationRecord<'static>>,
    case: CaseMapping,
    references: bool,
    groups: usize,
    shortest_limit: usize,
}

impl Regex {
    /// Compile a BRE or ERE for byte-oriented searching.
    pub fn compile(pattern: &[u8], syntax: Syntax) -> Result<Self, CompileError> {
        compiler::compile(pattern, syntax, false)
    }

    /// Number of parenthesized subexpressions in source order.
    pub fn capture_count(&self) -> usize {
        self.groups
    }

    /// Keep a matcher to reuse its scratch storage across input records.
    pub fn matcher(&self) -> Result<Matcher<'_>, u32> {
        let mut seen = Buffer::new();
        if !self.references {
            for _ in self.code.iter() {
                seen.extend(&[usize::MAX])?;
            }
        }
        Ok(Matcher {
            regex: self, seen, work: Buffer::new(), seeds: Buffer::new(),
            spans: [Buffer::new(), Buffer::new()],
            references: references::Workspace::new(),
        })
    }

    fn consumes(&self, instruction: Instruction, input: &[u8], offset: usize, options: MatchOptions) -> bool {
        let Some(&byte) = input.get(offset) else { return false; };
        match instruction {
            Instruction::Literal(literal) => {
                if options.ignore_case { literal.eq_ignore_ascii_case(&byte) } else { literal == byte }
            }
            Instruction::Any => byte != 0 && (!options.newline_sensitive || byte != b'\n'),
            Instruction::Bracket(index) => {
                self.brackets[index].matches(byte, options.ignore_case, options.newline_sensitive)
            }
            Instruction::Byte => byte != 0,
            Instruction::Utf8Any(width) => {
                let end = offset + 1;
                crate::encoding::conversion::decode_utf8(&input[end - width..end])
                    .is_ok_and(|(ch, length)| length == width && ch != '\0'
                        && (!options.newline_sensitive || ch != '\n'))
            }
            Instruction::Scalar { character, width } => {
                let end = offset + 1;
                self.case.decode(&input[end - width..end]).is_some_and(|(candidate, length)| {
                    length == width && (candidate == character
                        || options.ignore_case && self.case.equivalent(candidate, character))
                })
            }
            Instruction::Collating { index, width } => {
                let end = offset + 1;
                self.matches_collating(index, &input[end - width..end], options)
            }
            _ => false,
        }
    }

    fn matches_collating(&self, index: usize, input: &[u8], options: MatchOptions) -> bool {
        let record = self.collation.unwrap();
        let bracket = self.localized[index];
        let Some((scalar, width)) = record.character(input) else { return false; };
        let single = (width == input.len()).then_some(scalar);
        if bracket.negated && (single.is_none() || (options.newline_sensitive && scalar == '\n')) {
            return false;
        }
        if input.last() == Some(&0) { return false; }
        let pattern = Pattern::posix(&self.pattern[bracket.offset..], FNM_NOESCAPE);
        let terms = &self.terms[bracket.start..bracket.end];
        let primary = if terms.iter().any(|term| matches!(term, Term::Equivalent { .. })) {
            record.primary_element(input)
        } else {
            None
        };
        let found = terms.iter().any(|term| {
            if options.ignore_case {
                term.matches_with_case(&pattern, record, input, single, primary, self.case)
            } else {
                term.matches(&pattern, record, input, single, primary)
            }
        });
        found != bracket.negated
    }

    fn advance(
        &self, seen: &mut [usize], work: &mut Buffer<usize>, position: Position, input: &[u8],
        options: MatchOptions, accept: bool, stop_at_match: bool,
        mut seed: impl FnMut(usize) -> Result<(), u32>,
    ) -> Result<bool, u32> {
        let mut matched = false;
        while let Some(&pc) = work.last() {
            work.truncate(work.len() - 1);
            let mut follow = |pc| enqueue(seen, work, position.offset, pc);
            match self.code[pc] {
                Instruction::Accept if accept => {
                    if stop_at_match {
                        return Ok(true);
                    }
                    matched = true;
                }
                Instruction::Jump(target) => follow(target)?,
                Instruction::Split(target) => {
                    follow(target)?;
                    follow(pc + 1)?;
                }
                Instruction::Start if position.line_start => follow(pc + 1)?,
                Instruction::End if position.line_end => follow(pc + 1)?,
                Instruction::CaptureStart { .. } | Instruction::CaptureEnd { .. }
                | Instruction::RankStart { .. } | Instruction::RankEnd => follow(pc + 1)?,
                instruction if self.consumes(instruction, input, position.offset, options) => seed(pc + 1)?,
                _ => {}
            }
        }
        Ok(matched)
    }
}

impl MatchOptions {
    fn line_start(self, input: &[u8], position: usize) -> bool {
        (position == 0 && !self.not_beginning_of_line)
            || (self.newline_sensitive && position > 0 && input[position - 1] == b'\n')
    }

    fn line_end(self, byte: Option<u8>) -> bool {
        (byte.is_none() && !self.not_end_of_line) || (self.newline_sensitive && byte == Some(b'\n'))
    }
}

#[derive(Clone, Copy)]
struct Position {
    offset: usize,
    byte: Option<u8>,
    line_start: bool,
    line_end: bool,
}

impl Position {
    fn new(input: &[u8], offset: usize, options: MatchOptions) -> Self {
        let byte = input.get(offset).copied();
        Self {
            offset, byte, line_start: options.line_start(input, offset), line_end: options.line_end(byte),
        }
    }
}

#[derive(Clone, Copy)]
struct Origin {
    pc: usize,
    start: usize,
}

pub struct Matcher<'a> {
    regex: &'a Regex,
    seen: Buffer<usize>,
    work: Buffer<usize>,
    seeds: Buffer<usize>,
    spans: [Buffer<Origin>; 2],
    references: references::Workspace,
}

impl Matcher<'_> {
    /// Test for a match anywhere in a byte slice. The slice excludes a C
    /// terminator. A NUL byte inside it cannot be consumed by an atom.
    pub fn is_match(&mut self, input: &[u8], options: MatchOptions) -> Result<bool, u32> {
        self.search(input, options, false)
    }

    /// Require one match to cover every byte of the input slice.
    pub fn is_full_match(&mut self, input: &[u8], options: MatchOptions) -> Result<bool, u32> {
        self.search(input, options, true)
    }

    /// Return the leftmost, longest whole match as byte offsets.
    ///
    /// The result covers the entire match. This explicit selection rule also
    /// applies to EREs containing shortest-repetition modifiers.
    pub fn find_longest(
        &mut self, input: &[u8], options: MatchOptions,
    ) -> Result<Option<Range<usize>>, u32> {
        if self.regex.references {
            return self.references.search(self.regex, input, options, false, true);
        }
        self.seen.fill(usize::MAX);
        self.work.truncate(0);
        let [current, next] = &mut self.spans;
        current.truncate(0);
        next.truncate(0);
        let mut best: Option<Range<usize>> = None;
        for offset in 0..=input.len() {
            let position = Position::new(input, offset, options);
            if best.is_none() {
                current.extend(&[Origin { pc: 0, start: offset }])?;
            }
            // The input frontier is sorted by start. Each epsilon closure
            // appends its survivors before the next closure runs, so a shared
            // state is always first reached from its earliest possible start.
            for &Origin { pc, start } in current.iter() {
                if best.as_ref().is_some_and(|best| start > best.start) {
                    break;
                }
                enqueue(&mut self.seen, &mut self.work, offset, pc)?;
                let matched = self.regex.advance(
                    &mut self.seen, &mut self.work, position, input, options, true, false,
                    |pc| next.extend(&[Origin { pc, start }]),
                )?;
                if matched {
                    best = Some(start..offset);
                }
            }
            current.truncate(0);
            mem::swap(current, next);
            if best.is_some() && current.is_empty() {
                break;
            }
        }
        Ok(best)
    }

    fn search(&mut self, input: &[u8], options: MatchOptions, whole: bool) -> Result<bool, u32> {
        if self.regex.references {
            return self.references.search(self.regex, input, options, whole, false).map(|result| result.is_some());
        }
        self.seen.fill(usize::MAX);
        self.seeds.truncate(0);
        for offset in 0..=input.len() {
            self.work.truncate(0);
            if offset == 0 || !whole {
                enqueue(&mut self.seen, &mut self.work, offset, 0)?;
            }
            for &pc in self.seeds.iter() {
                enqueue(&mut self.seen, &mut self.work, offset, pc)?;
            }
            self.seeds.truncate(0);
            let position = Position::new(input, offset, options);
            if self.regex.advance(
                &mut self.seen, &mut self.work, position, input, options, !whole || position.byte.is_none(),
                true, |pc| self.seeds.extend(&[pc]),
            )? {
                return Ok(true);
            }
            if whole && self.seeds.is_empty() {
                break;
            }
        }
        Ok(false)
    }
}

fn enqueue(seen: &mut [usize], work: &mut Buffer<usize>, position: usize, pc: usize) -> Result<(), u32> {
    if seen[pc] != position {
        seen[pc] = position;
        work.extend(&[pc])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
