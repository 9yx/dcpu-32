use alloc::vec::Vec;
use dcpu32_programs::{accounts, file_mode::{octal_mode, symbolic_mode}};
use dcpu32_user::{
    lstat, stat, ENOENT, ENOTDIR,
    stat::{Timespec, S_IFBLK, S_IFCHR, S_IFDIR, S_IFIFO, S_IFLNK, S_IFREG, S_IFSOCK},
    walk::{FTW_DEPTH, FTW_MOUNT, FTW_XDEV},
};

pub enum Instruction<'a> {
    And(usize),
    Or(usize),
    Not,
    Literal(bool),
    Pattern(&'a [u8], bool, bool),
    Type(u32),
    Links(Number),
    Size(Number, bool),
    Age(Number, TimeField),
    Perm(u32, bool),
    Id(u32, bool),
    Unmapped(bool),
    Newer(Timespec),
    Prune,
    Print(u8),
    Execute(Execution<'a>),
}

pub struct Execution<'a> {
    pub args: &'a [&'a [u8]],
    pub confirm: bool,
    pub batch: Option<Batch>,
}

pub struct Batch {
    pub paths: Vec<Vec<u8>>,
    pub bytes: usize,
}

#[derive(Clone, Copy)]
pub enum TimeField {
    Access,
    Change,
    Modification,
}

pub struct Number {
    value: i64,
    comparison: core::cmp::Ordering,
}

impl Number {
    fn parse(input: &[u8]) -> Option<Self> {
        use core::cmp::Ordering::*;
        let (comparison, digits) = match input {
            [b'+', rest @ ..] => (Greater, rest),
            [b'-', rest @ ..] => (Less, rest),
            _ => (Equal, input),
        };
        Some(Self { value: decimal(digits)?, comparison })
    }

    pub fn matches(&self, value: i64) -> bool {
        value.cmp(&self.value) == self.comparison
    }
}

fn decimal<T: core::str::FromStr>(value: &[u8]) -> Option<T> {
    if value.is_empty() || !value.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(value).ok()?.parse().ok()
}

pub struct Expression<'a> {
    pub code: Vec<Instruction<'a>>,
    pub flags: u32,
}

pub fn parse<'a>(args: &'a [&'a [u8]], follow: bool, mask: u32) -> Result<Expression<'a>, &'a [u8]> {
    let mut parser = Parser {
        args, code: Vec::new(), flags: 0, has_action: false, follow, mask,
    };
    if !args.is_empty() {
        parser.alternation(0)?;
        if let Some(unused) = parser.peek() {
            return Err(unused);
        }
        if !parser.has_action {
            parser.code.push(Instruction::And(parser.code.len() + 2));
        }
    }
    if !parser.has_action {
        parser.code.push(Instruction::Print(b'\n'));
    }
    Ok(Expression { code: parser.code, flags: parser.flags })
}

struct Parser<'a> {
    args: &'a [&'a [u8]],
    code: Vec<Instruction<'a>>,
    flags: u32,
    has_action: bool,
    follow: bool,
    mask: u32,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&'a [u8]> {
        self.args.first().copied()
    }

    fn take(&mut self) -> Option<&'a [u8]> {
        let (first, rest) = self.args.split_first()?;
        self.args = rest;
        Some(first)
    }

    fn alternation(&mut self, depth: usize) -> Result<(), &'a [u8]> {
        self.conjunction(depth)?;
        while self.peek() == Some(b"-o") {
            self.take();
            let jump = self.code.len();
            self.code.push(Instruction::Or(0));
            self.conjunction(depth)?;
            self.code[jump] = Instruction::Or(self.code.len());
        }
        Ok(())
    }

    fn conjunction(&mut self, depth: usize) -> Result<(), &'a [u8]> {
        self.operand(depth)?;
        while !matches!(self.peek(), None | Some(b")" | b"-o")) {
            if self.peek() == Some(b"-a") {
                self.take();
            }
            let jump = self.code.len();
            self.code.push(Instruction::And(0));
            self.operand(depth)?;
            self.code[jump] = Instruction::And(self.code.len());
        }
        Ok(())
    }

    fn operand(&mut self, depth: usize) -> Result<(), &'a [u8]> {
        let mut negate = false;
        while self.peek() == Some(b"!") {
            self.take();
            negate = !negate;
        }
        let word = self.take().ok_or(b"expression".as_slice())?;
        if word == b"(" {
            if depth == 64 {
                return Err(word);
            }
            self.alternation(depth + 1)?;
            if self.take() != Some(b")") {
                return Err(word);
            }
        } else {
            let instruction = self.primary(word).ok_or(word)?;
            self.code.push(instruction);
        }
        if negate {
            self.code.push(Instruction::Not);
        }
        Ok(())
    }

    fn primary(&mut self, word: &[u8]) -> Option<Instruction<'a>> {
        use Instruction::*;
        Some(match word {
            b"-depth" | b"-xdev" | b"-mount" => {
                self.flags |= match word { b"-depth" => FTW_DEPTH, b"-xdev" => FTW_XDEV, _ => FTW_MOUNT };
                Literal(true)
            }
            b"-prune" => Prune,
            b"-name" | b"-iname" | b"-path" => Pattern(self.take()?, word == b"-path", word == b"-iname"),
            b"-type" => Type(match self.take()? {
                b"b" => S_IFBLK,
                b"c" => S_IFCHR,
                b"d" => S_IFDIR,
                b"f" => S_IFREG,
                b"l" => S_IFLNK,
                b"p" => S_IFIFO,
                b"s" => S_IFSOCK,
                _ => return None,
            }),
            b"-links" => Links(Number::parse(self.take()?)?),
            b"-size" => {
                let input = self.take()?;
                let bytes = input.strip_suffix(b"c");
                Size(Number::parse(bytes.unwrap_or(input))?, bytes.is_some())
            }
            b"-atime" | b"-ctime" | b"-mtime" => {
                let field = match word { b"-atime" => TimeField::Access, b"-ctime" => TimeField::Change, _ => TimeField::Modification };
                Age(Number::parse(self.take()?)?, field)
            }
            b"-perm" => {
                let input = self.take()?;
                let subset = input.strip_prefix(b"-");
                let mode = subset.unwrap_or(input);
                if mode.starts_with(b"-") {
                    return None;
                }
                // Issue 8 applies chmod's umask rules to an initially empty template.
                Perm(octal_mode(mode).or_else(|| symbolic_mode(mode, 0, self.mask, false))?, subset.is_some())
            }
            b"-user" | b"-group" => {
                let name = self.take()?;
                let user = word == b"-user";
                let id = if user { accounts::uid(name) } else { accounts::gid(name) };
                Id(id.or_else(|| decimal(name))?, user)
            }
            b"-nouser" | b"-nogroup" => Unmapped(word == b"-nouser"),
            b"-newer" => {
                let reference = self.take()?;
                let info = if self.follow {
                    match stat(reference) {
                        Err(ENOENT | ENOTDIR) => lstat(reference),
                        other => other,
                    }
                } else {
                    lstat(reference)
                }.ok()?;
                Newer(info.st_mtim)
            }
            b"-print" | b"-print0" => {
                self.has_action = true;
                Print(if word == b"-print0" { 0 } else { b'\n' })
            }
            b"-exec" | b"-ok" => Execute(self.execution(word == b"-ok")?),
            _ => return None,
        })
    }

    fn execution(&mut self, confirm: bool) -> Option<Execution<'a>> {
        let args = self.args;
        let mut end = 0;
        let mut batch = None;
        loop {
            let word = self.take()?;
            if word == b";" {
                break;
            }
            if !confirm && word == b"+" && end > 1 && args[end - 1] == b"{}" {
                end -= 1;
                batch = Some(Batch { paths: Vec::new(), bytes: 0 });
                break;
            }
            end += 1;
        }
        if end == 0 || args[0].is_empty() || (batch.is_some() && args[..end].contains(&b"{}".as_slice())) {
            return None;
        }
        self.has_action = true;
        Some(Execution { args: &args[..end], confirm, batch })
    }
}
