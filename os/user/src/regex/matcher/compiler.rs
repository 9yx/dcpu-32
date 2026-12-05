use super::{references::CAPTURES, Buffer, CompileError, Instruction, Regex, Syntax};
use crate::{pattern::ClassLookup, regex::{parse_with_classes, Error, Token}};

// Bound expansion of nested intervals before allocating or copying their code.
const MAX_INSTRUCTIONS: usize = 65_536;
const NO_EXIT: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Group {
    choice: usize,
    exits: usize,
    atom: usize,
    capture: Option<usize>,
    branch: usize,
}

struct Compiler {
    regex: Regex,
    groups: Buffer<Group>,
    capture_limit: usize,
    rank: bool,
    last_group: usize,
}

pub(super) fn compile(pattern: &[u8], syntax: Syntax, capture_all: bool) -> Result<Regex, CompileError> {
    compile_with_classes(pattern, syntax, capture_all, crate::pattern::portable_class)
}

impl Regex {
    pub fn compile_with_classes(pattern: &[u8], syntax: Syntax, classes: ClassLookup) -> Result<Self, CompileError> {
        compile_with_classes(pattern, syntax, false, classes)
    }
}

pub(super) fn compile_with_classes(
    pattern: &[u8], syntax: Syntax, capture_all: bool, classes: ClassLookup,
) -> Result<Regex, CompileError> {
    let has_reference_syntax = syntax == Syntax::Basic
        && pattern.windows(2).any(|pair| matches!(pair, [b'\\', b'1'..=b'9']));
    let capture_limit = if capture_all { u16::MAX as usize }
        else if has_reference_syntax { CAPTURES }
        else { 0 };
    let mut compiler = Compiler {
        regex: Regex { code: Buffer::new(), brackets: Buffer::new(), references: false, groups: 0, shortest_limit: 0 },
        groups: Buffer::new(),
        capture_limit,
        rank: capture_all,
        last_group: 0,
    };
    compiler.open_group(None)?;
    compiler.regex.groups = parse_with_classes(pattern, syntax, classes, |token| compiler.token(token)).map_err(|error| match error {
        Error::Syntax(error) => CompileError::Syntax(error),
        Error::Output(error) => error,
    })?;
    compiler.close_group()?;
    compiler.emit(Instruction::Accept)?;
    Ok(compiler.regex)
}

impl Compiler {
    fn emit(&mut self, instruction: Instruction) -> Result<(), CompileError> {
        if self.regex.code.len() >= MAX_INSTRUCTIONS {
            return Err(CompileError::Space);
        }
        self.regex.code.extend(&[instruction]).map_err(|_| CompileError::Space)
    }

    fn open_group(&mut self, capture: Option<u16>) -> Result<(), CompileError> {
        let start = self.regex.code.len();
        if let Some(index) = capture {
            self.emit(Instruction::CaptureStart { index, clear_to: index + 1, rank: start as u16, optional: false })?;
        }
        let choice = self.placeholder()?;
        let branch = if self.rank { self.placeholder()? } else { NO_EXIT };
        self.groups.extend(&[Group { choice, exits: NO_EXIT, atom: 0, capture: capture.map(|_| start), branch }])
            .map_err(|_| CompileError::Space)
    }

    fn close_group(&mut self) -> Result<(), CompileError> {
        let group = *self.groups.last().unwrap();
        self.groups.truncate(self.groups.len() - 1);
        if group.exits != NO_EXIT {
            self.finish_branch(group.branch)?;
        }
        let exit = self.regex.code.len();
        let mut pc = group.exits;
        // Each pending jump links the previous alternative until all branches
        // are known. Finally every jump skips to the end of the group.
        while pc != NO_EXIT {
            let Instruction::Jump(next) = self.regex.code[pc] else { unreachable!() };
            self.regex.code[pc] = Instruction::Jump(exit);
            pc = next;
        }
        if let Some(start) = group.capture {
            let Instruction::CaptureStart { index, rank, .. } = self.regex.code[start] else { unreachable!() };
            self.regex.code[start] = Instruction::CaptureStart {
                index, clear_to: self.last_group.min(self.capture_limit) as u16, rank, optional: false,
            };
            self.emit(Instruction::CaptureEnd { index, empty_exit: NO_EXIT })?;
        }
        Ok(())
    }

    fn alternative(&mut self) -> Result<(), CompileError> {
        let group = *self.groups.last().unwrap();
        self.finish_branch(group.branch)?;
        let jump = self.regex.code.len();
        self.emit(Instruction::Jump(group.exits))?;
        let choice = self.placeholder()?;
        let branch = if self.rank { self.placeholder()? } else { NO_EXIT };
        self.regex.code[group.choice] = Instruction::Split(choice);
        let group = self.groups.last_mut().unwrap();
        group.exits = jump;
        group.choice = choice;
        group.branch = branch;
        Ok(())
    }

    fn finish_branch(&mut self, branch: usize) -> Result<(), CompileError> {
        if branch != NO_EXIT {
            self.regex.code[branch] = Instruction::RankStart { rank: branch as u16, shortest: false };
            self.emit(Instruction::RankEnd)?;
        }
        Ok(())
    }

    fn placeholder(&mut self) -> Result<usize, CompileError> {
        let pc = self.regex.code.len();
        self.emit(Instruction::Jump(pc + 1))?;
        Ok(pc)
    }

    fn atom(&mut self) -> Result<(), CompileError> {
        if self.rank {
            self.placeholder()?;
        }
        let pc = self.placeholder()?;
        self.groups.last_mut().unwrap().atom = pc;
        Ok(())
    }

    fn token(&mut self, token: Token) -> Result<(), CompileError> {
        let instruction = match token {
            Token::Open { group } => {
                self.last_group = group;
                self.atom()?;
                let capture = (group <= self.capture_limit).then(|| (group - 1) as u16);
                return self.open_group(capture);
            }
            Token::Close => return self.close_group(),
            Token::Alternative => return self.alternative(),
            Token::Repeat { min, max, shortest } => return self.repeat(min.into(), max.map(usize::from), shortest),
            Token::BackReference(group) => {
                self.regex.references = true;
                Instruction::Reference(group - 1)
            }
            Token::Start => return self.emit(Instruction::Start),
            Token::End => return self.emit(Instruction::End),
            Token::Literal(byte) => Instruction::Literal(byte),
            Token::Any => Instruction::Any,
            Token::Bracket(bracket) => {
                let index = self.regex.brackets.len();
                self.regex.brackets.extend(&[bracket]).map_err(|_| CompileError::Space)?;
                Instruction::Bracket(index)
            }
        };
        self.atom()?;
        self.emit(instruction)
    }

    fn repeat(&mut self, min: usize, max: Option<usize>, shortest: bool) -> Result<(), CompileError> {
        let begin = self.groups.last().unwrap().atom;
        let end = self.regex.code.len();
        let width = end - begin;
        let captured = matches!(self.regex.code[begin + 1], Instruction::CaptureStart { .. });
        // A captured unbounded repetition needs a separate optional copy
        // so required iterations can still match empty to reach the minimum.
        let copies = max.unwrap_or_else(|| if captured { min + 1 } else { min.max(1) });
        if self.rank {
            self.regex.code[begin - 1] = Instruction::RankStart { rank: (begin - 1) as u16, shortest };
            if shortest {
                self.regex.shortest_limit = self.regex.shortest_limit.max(begin);
            }
        }
        if copies == 0 {
            self.regex.code[begin] = Instruction::Jump(end);
            return self.finish_repeat();
        }
        let final_pc = width.checked_mul(copies).and_then(|length| begin.checked_add(length))
            .filter(|&pc| pc < MAX_INSTRUCTIONS)
            .ok_or(CompileError::Space)?;
        for copy in 1..copies {
            let delta = copy * width;
            for pc in begin..end {
                let instruction = match self.regex.code[pc] {
                    Instruction::Jump(target) => Instruction::Jump(target + delta),
                    Instruction::Split(target) => Instruction::Split(target + delta),
                    Instruction::CaptureEnd { index, empty_exit } if empty_exit != NO_EXIT => {
                        Instruction::CaptureEnd { index, empty_exit: empty_exit + delta }
                    }
                    instruction => instruction,
                };
                self.emit(instruction)?;
            }
        }
        if max.is_some() {
            for optional in min..copies {
                let at = begin + optional * width;
                self.regex.code[at] = Instruction::Split(final_pc);
                if captured {
                    self.optional_capture(at, width, final_pc);
                }
            }
        } else if min == 0 {
            self.regex.code[begin] = Instruction::Split(final_pc + 1);
            if captured {
                self.optional_capture(begin, width, final_pc + 1);
            }
            self.emit(Instruction::Jump(begin))?;
        } else {
            let last = begin + (copies - 1) * width;
            if captured {
                self.regex.code[last] = Instruction::Split(final_pc + 1);
                self.optional_capture(last, width, final_pc + 1);
            }
            self.emit(Instruction::Split(last))?;
        }
        self.finish_repeat()
    }

    fn optional_capture(&mut self, at: usize, width: usize, exit: usize) {
        let Instruction::CaptureStart { index, clear_to, rank, .. } = self.regex.code[at + 1] else { unreachable!() };
        self.regex.code[at + 1] = Instruction::CaptureStart { index, clear_to, rank, optional: true };
        self.regex.code[at + width - 1] = Instruction::CaptureEnd { index, empty_exit: exit };
    }

    fn finish_repeat(&mut self) -> Result<(), CompileError> {
        if self.rank {
            self.emit(Instruction::RankEnd)?;
        }
        Ok(())
    }
}
