use super::{Buffer, CompileError, Instruction, Regex, Syntax};
use crate::regex::{parse, Error, Token};

// Bound expansion of nested intervals before allocating or copying their code.
const MAX_INSTRUCTIONS: usize = 65_536;
const NO_EXIT: usize = usize::MAX;

#[derive(Clone, Copy)]
struct Group {
    choice: usize,
    exits: usize,
    atom: usize,
}

struct Compiler {
    regex: Regex,
    groups: Buffer<Group>,
}

pub(super) fn compile(pattern: &[u8], syntax: Syntax) -> Result<Regex, CompileError> {
    let mut compiler = Compiler {
        regex: Regex { code: Buffer::new(), brackets: Buffer::new() },
        groups: Buffer::new(),
    };
    compiler.open_group()?;
    parse(pattern, syntax, |token| compiler.token(token)).map_err(|error| match error {
        Error::Syntax(error) => CompileError::Syntax(error),
        Error::Output(error) => error,
    })?;
    compiler.close_group();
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

    fn open_group(&mut self) -> Result<(), CompileError> {
        let choice = self.placeholder()?;
        self.groups.extend(&[Group { choice, exits: NO_EXIT, atom: 0 }]).map_err(|_| CompileError::Space)
    }

    fn close_group(&mut self) {
        let group = *self.groups.last().unwrap();
        self.groups.truncate(self.groups.len() - 1);
        let exit = self.regex.code.len();
        let mut pc = group.exits;
        // Each pending jump links the previous alternative until all branches
        // are known. Finally every jump skips to the end of the group.
        while pc != NO_EXIT {
            let Instruction::Jump(next) = self.regex.code[pc] else { unreachable!() };
            self.regex.code[pc] = Instruction::Jump(exit);
            pc = next;
        }
    }

    fn alternative(&mut self) -> Result<(), CompileError> {
        let jump = self.regex.code.len();
        let group = *self.groups.last().unwrap();
        self.emit(Instruction::Jump(group.exits))?;
        let choice = self.placeholder()?;
        self.regex.code[group.choice] = Instruction::Split(choice);
        let group = self.groups.last_mut().unwrap();
        group.exits = jump;
        group.choice = choice;
        Ok(())
    }

    fn placeholder(&mut self) -> Result<usize, CompileError> {
        let pc = self.regex.code.len();
        self.emit(Instruction::Jump(pc + 1))?;
        Ok(pc)
    }

    fn atom(&mut self) -> Result<(), CompileError> {
        let pc = self.placeholder()?;
        self.groups.last_mut().unwrap().atom = pc;
        Ok(())
    }

    fn token(&mut self, token: Token) -> Result<(), CompileError> {
        let instruction = match token {
            Token::Open { .. } => {
                self.atom()?;
                return self.open_group();
            }
            Token::Close => {
                self.close_group();
                return Ok(());
            }
            Token::Alternative => return self.alternative(),
            Token::Repeat { min, max, .. } => return self.repeat(min.into(), max.map(usize::from)),
            Token::BackReference(_) => return Err(CompileError::BackReference),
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

    fn repeat(&mut self, min: usize, max: Option<usize>) -> Result<(), CompileError> {
        let begin = self.groups.last().unwrap().atom;
        let end = self.regex.code.len();
        let width = end - begin;
        let copies = max.unwrap_or(min.max(1));
        if copies == 0 {
            self.regex.code[begin] = Instruction::Jump(end);
            return Ok(());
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
                    instruction => instruction,
                };
                self.emit(instruction)?;
            }
        }
        if max.is_some() {
            for optional in min..copies {
                self.regex.code[begin + optional * width] = Instruction::Split(final_pc);
            }
        } else if min == 0 {
            self.regex.code[begin] = Instruction::Split(final_pc + 1);
            self.emit(Instruction::Jump(begin))?;
        } else {
            self.emit(Instruction::Split(begin + (copies - 1) * width))?;
        }
        Ok(())
    }
}
