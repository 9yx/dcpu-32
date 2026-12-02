//! Existence matching with a Thompson NFA and a capture-aware BRE executor.

mod compiler;
mod references;
#[cfg(not(target_arch = "dcpu32"))]
mod host_buffer;
#[cfg(not(target_arch = "dcpu32"))]
use host_buffer::Buffer;
#[cfg(target_arch = "dcpu32")]
use crate::allocator::Buffer;

use super::{Bracket, Syntax, SyntaxError};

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
    Bracket(usize),
    Start,
    End,
    Jump(usize),
    Split(usize),
    CaptureStart { index: u8, clear_to: u8, optional: bool },
    CaptureEnd { index: u8, empty_exit: usize },
    Reference(u8),
    Accept,
}

pub struct Regex {
    code: Buffer<Instruction>,
    brackets: Buffer<Bracket>,
    references: bool,
}

impl Regex {
    /// Compile a BRE or ERE for existence tests.
    pub fn compile(pattern: &[u8], syntax: Syntax) -> Result<Self, CompileError> {
        compiler::compile(pattern, syntax)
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
            references: references::Workspace::new(),
        })
    }

    fn consumes(&self, instruction: Instruction, byte: Option<u8>, options: MatchOptions) -> bool {
        let Some(byte) = byte else { return false; };
        match instruction {
            Instruction::Literal(literal) => {
                if options.ignore_case { literal.eq_ignore_ascii_case(&byte) } else { literal == byte }
            }
            Instruction::Any => byte != 0 && (!options.newline_sensitive || byte != b'\n'),
            Instruction::Bracket(index) => {
                self.brackets[index].matches(byte, options.ignore_case, options.newline_sensitive)
            }
            _ => false,
        }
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

pub struct Matcher<'a> {
    regex: &'a Regex,
    seen: Buffer<usize>,
    work: Buffer<usize>,
    seeds: Buffer<usize>,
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

    fn search(&mut self, input: &[u8], options: MatchOptions, whole: bool) -> Result<bool, u32> {
        if self.regex.references {
            return self.references.search(self.regex, input, options, whole);
        }
        self.seen.fill(usize::MAX);
        self.seeds.truncate(0);
        for position in 0..=input.len() {
            self.work.truncate(0);
            if position == 0 || !whole {
                Self::enqueue(&mut self.seen, &mut self.work, position, 0)?;
            }
            for &pc in self.seeds.iter() {
                Self::enqueue(&mut self.seen, &mut self.work, position, pc)?;
            }
            self.seeds.truncate(0);
            let byte = input.get(position).copied();
            let start = options.line_start(input, position);
            let end = options.line_end(byte);

            while let Some(&pc) = self.work.last() {
                self.work.truncate(self.work.len() - 1);
                let mut enqueue = |target| Self::enqueue(&mut self.seen, &mut self.work, position, target);
                let consumed = match self.regex.code[pc] {
                    Instruction::Accept if !whole || byte.is_none() => return Ok(true),
                    Instruction::Accept => false,
                    Instruction::Jump(target) => {
                        enqueue(target)?;
                        false
                    }
                    Instruction::Split(target) => {
                        enqueue(target)?;
                        enqueue(pc + 1)?;
                        false
                    }
                    Instruction::Start if start => {
                        enqueue(pc + 1)?;
                        false
                    }
                    Instruction::End if end => {
                        enqueue(pc + 1)?;
                        false
                    }
                    Instruction::CaptureStart { .. } | Instruction::CaptureEnd { .. } => {
                        enqueue(pc + 1)?;
                        false
                    }
                    instruction => self.regex.consumes(instruction, byte, options),
                };
                if consumed {
                    self.seeds.extend(&[pc + 1])?;
                }
            }
            if whole && self.seeds.is_empty() {
                break;
            }
        }
        Ok(false)
    }

    fn enqueue(
        seen: &mut [usize], work: &mut Buffer<usize>, position: usize, pc: usize,
    ) -> Result<(), u32> {
        if seen[pc] != position {
            seen[pc] = position;
            work.extend(&[pc])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
