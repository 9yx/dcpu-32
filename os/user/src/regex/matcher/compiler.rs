use super::{references::CAPTURES, Buffer, CompileError, Instruction, LocalizedBracket, Regex, Syntax};
use crate::{
    encoding::{case::CaseMapping, conversion::LocaleCodeset},
    locale_data::collation::CollationRecord,
    pattern::{collating::{BracketError, Term}, ClassLookup, FNM_NOESCAPE, Pattern},
    regex::{bracket, parse_with_brackets, Error, ErrorKind, SyntaxError, Token},
};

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
    fold_literals: bool,
    last_group: usize,
}

pub(super) fn compile(pattern: &[u8], syntax: Syntax, capture_all: bool) -> Result<Regex, CompileError> {
    compile_with_locale(pattern, syntax, capture_all, crate::pattern::portable_class, None, CaseMapping::PORTABLE, false)
}

impl Regex {
    pub fn compile_with_classes(pattern: &[u8], syntax: Syntax, classes: ClassLookup) -> Result<Self, CompileError> {
        Self::compile_with_locale(pattern, syntax, classes, None, false)
    }

    pub fn compile_with_locale(
        pattern: &[u8], syntax: Syntax, classes: ClassLookup, collation: Option<CollationRecord<'static>>, utf8: bool,
    ) -> Result<Self, CompileError> {
        Self::compile_with_ctype(pattern, syntax, classes, collation,
            if utf8 { CaseMapping::UTF8 } else { CaseMapping::PORTABLE }, utf8)
    }

    /// Compile for the locale and case mode used to execute this pattern.
    pub fn compile_with_ctype(
        pattern: &[u8], syntax: Syntax, classes: ClassLookup, collation: Option<CollationRecord<'static>>,
        case: CaseMapping, ignore_case: bool,
    ) -> Result<Self, CompileError> {
        compile_with_locale(pattern, syntax, false, classes, collation, case, ignore_case)
    }
}

pub(super) fn compile_with_locale(
    pattern: &[u8], syntax: Syntax, capture_all: bool, classes: ClassLookup,
    collation: Option<CollationRecord<'static>>, case: CaseMapping, ignore_case: bool,
) -> Result<Regex, CompileError> {
    let utf8 = case.is_utf8();
    let collation = collation.or_else(|| case.has_local_case()
        .then(|| CollationRecord::identity(LocaleCodeset::for_charmap(case.charmap))));
    let has_reference_syntax = syntax == Syntax::Basic
        && pattern.windows(2).any(|pair| matches!(pair, [b'\\', b'1'..=b'9']));
    let capture_limit = if capture_all { u16::MAX as usize }
        else if has_reference_syntax { CAPTURES }
        else { 0 };
    let mut compiler = Compiler {
        regex: Regex {
            code: Buffer::new(), brackets: Buffer::new(), references: false, groups: 0, shortest_limit: 0,
            collation, case, localized: Buffer::new(), terms: Buffer::new(), pattern: Buffer::new(),
        },
        groups: Buffer::new(),
        capture_limit,
        rank: capture_all,
        fold_literals: ignore_case && case.has_local_case(),
        last_group: 0,
    };
    compiler.open_group(None)?;
    let groups = parse_with_brackets(pattern, syntax, utf8, &mut compiler, |compiler, token| {
        if utf8 && token == Token::Any {
            compiler.emit_widths(4, Instruction::Utf8Any)
        } else {
            compiler.token(token)
        }
    }, |compiler, text, offset| {
        if let Some(record) = collation {
            return compiler.localized_bracket(text, offset, classes, record);
        }
        let (bracket, length) = bracket::parse(text, classes)
            .map_err(|kind| Error::Syntax(SyntaxError { offset, kind }))?;
        compiler.token(Token::Bracket(bracket)).map_err(Error::Output)?;
        Ok(length)
    }).map_err(|error| match error {
        Error::Syntax(error) => CompileError::Syntax(error),
        Error::Output(error) => error,
    })?;
    compiler.regex.groups = groups;
    if !compiler.regex.localized.is_empty() {
        compiler.regex.pattern.extend(pattern).map_err(|_| CompileError::Space)?;
    }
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
            Token::Literal(byte) => {
                if self.fold_literals {
                    if let Some((character, _)) = self.regex.case.decode(&[byte]) {
                        return self.emit_scalar(character);
                    }
                }
                Instruction::Literal(byte)
            }
            Token::Any => Instruction::Any,
            Token::Scalar(character) => {
                if self.fold_literals {
                    return self.emit_scalar(character);
                }
                self.atom()?;
                for &byte in character.encode_utf8(&mut [0; 4]).as_bytes() {
                    self.emit(Instruction::Literal(byte))?;
                }
                return Ok(());
            }
            Token::Bracket(bracket) => {
                let index = self.regex.brackets.len();
                self.regex.brackets.extend(&[bracket]).map_err(|_| CompileError::Space)?;
                Instruction::Bracket(index)
            }
        };
        self.atom()?;
        self.emit(instruction)
    }

    fn emit_scalar(&mut self, character: char) -> Result<(), CompileError> {
        let max_width = if self.regex.case.is_utf8() { 4 } else { 1 };
        self.emit_widths(max_width, |width| Instruction::Scalar { character, width })
    }

    fn localized_bracket(
        &mut self, text: &[u8], offset: usize, classes: ClassLookup, record: CollationRecord<'static>,
    ) -> Result<usize, Error<CompileError>> {
        let start = self.regex.terms.len();
        let pattern = Pattern::posix(text, FNM_NOESCAPE).with_classes(classes);
        let (negated, length) = pattern.visit_bracket(0, b'^', record, |term| self.regex.terms.extend(&[term]))
            .map_err(|error| {
                let kind = match error {
                    BracketError::Bracket => ErrorKind::Bracket,
                    BracketError::Class => ErrorKind::CharacterClass,
                    BracketError::Element => ErrorKind::CollatingElement,
                    BracketError::Range => ErrorKind::Range,
                    BracketError::Resource(_) => return Error::Output(CompileError::Space),
                };
                Error::Syntax(SyntaxError { offset, kind })
            })?;
        let terms = start..self.regex.terms.len();
        let symbol_width = |start, end| {
            if self.fold_literals && record.scalar_width() > 1 {
                let text = core::str::from_utf8(&text[start..end]).unwrap();
                text.chars().count() * record.scalar_width()
            } else {
                end - start
            }
        };
        let width = if negated {
            record.scalar_width()
        } else {
            self.regex.terms[terms.clone()].iter().map(|term| match *term {
                Term::Symbol { start, end } => symbol_width(start, end),
                Term::Equivalent { weights, start, end } =>
                    record.equivalent_width(weights).max(symbol_width(start, end)),
                _ => record.scalar_width(),
            }).max().unwrap()
        };
        let index = self.regex.localized.len();
        self.regex.localized.extend(&[LocalizedBracket {
            offset: offset + 1, start: terms.start, end: terms.end, negated,
        }]).map_err(|_| Error::Output(CompileError::Space))?;
        self.emit_widths(width, |width| Instruction::Collating { index, width }).map_err(Error::Output)?;
        Ok(length)
    }

    fn emit_widths(&mut self, max_width: usize, check: impl Fn(usize) -> Instruction) -> Result<(), CompileError> {
        self.atom()?;
        // Width branches share their byte prefix. The final consuming test
        // validates the entire character or collating element.
        let exit = self.regex.code.len() + (max_width - 1) * 4 + 1;
        for width in 1..max_width {
            let longer = self.regex.code.len() + 3;
            self.emit(Instruction::Split(longer))?;
            self.emit(check(width))?;
            self.emit(Instruction::Jump(exit))?;
            self.emit(Instruction::Byte)?;
        }
        self.emit(check(max_width))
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
