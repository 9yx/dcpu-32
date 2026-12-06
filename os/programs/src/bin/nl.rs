#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/lines.rs"]
mod lines;

use core::num::NonZeroUsize;
use dcpu32_programs::{
    io::{diagnostic, input},
    nl::{Alignment, Page, Section},
    startup::Startup,
};
use dcpu32_user::{
    EOVERFLOW,
    encoding::case::CaseMapping,
    ffi::{LC_COLLATE, ctype_codeset, iswblank, locale_name_from_environment, locale_regex_case,
        locale_regex_class, named_collation, select_environment_ctype},
    regex::{MatchOptions, Matcher, Regex, Syntax},
};
use lines::{BufferedOutput, LineReader};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

enum Rule {
    Never,
    Text,
    All,
    Pattern(Regex),
}

impl Rule {
    fn parse(value: &[u8], start: &Startup<'_>) -> Option<Self> {
        Some(match value {
            b"n" => Self::Never,
            b"t" => Self::Text,
            b"a" => Self::All,
            [b'p', pattern @ ..] => {
                let collation = locale_name_from_environment(LC_COLLATE, |name| start.environment_value(name))
                    .and_then(|name| named_collation(name).ok())
                    .and_then(|profile| profile.pattern_record());
                Self::Pattern(Regex::compile_with_ctype(
                    pattern, Syntax::Basic, locale_regex_class, collation, locale_regex_case(), false,
                ).ok()?)
            }
            _ => return None,
        })
    }

    fn matcher(&self) -> Result<Option<Matcher<'_>>, u32> {
        match self {
            Self::Pattern(regex) => regex.matcher().map(Some),
            _ => Ok(None),
        }
    }
}

fn run(start: &Startup<'_>) -> i32 {
    let _ = unsafe { select_environment_ctype() };
    let codeset = ctype_codeset();
    let mut args = start.operands().peekable();
    let mut rules = [Rule::Never, Rule::Text, Rule::Never];
    let mut marker = [b"\\".as_slice(), b":".as_slice()];
    let (mut initial, mut increment) = (1, 1);
    let mut continuous = false;
    let mut group = NonZeroUsize::new(1).unwrap();
    let mut alignment = Alignment::Right;
    let mut separator = b"\t".as_slice();
    let mut width = 6;
    while let Some(option) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            if flag == b'p' {
                continuous = true;
                continue;
            }
            let value = if rest.is_empty() {
                let Some(value) = args.next() else { return usage() };
                value
            } else {
                rest
            };
            flags = b"";
            match flag {
                b'h' | b'b' | b'f' => {
                    let Some(rule) = Rule::parse(value, start) else { return usage() };
                    let section = match flag { b'h' => Section::Header, b'b' => Section::Body, _ => Section::Footer };
                    rules[section as usize] = rule;
                }
                b'd' => {
                    if value.is_empty() { return usage(); }
                    let (first, rest) = value.split_at(codeset.first_character_width(value));
                    if rest.len() > codeset.first_character_width(rest) { return usage(); }
                    marker = [first, if rest.is_empty() { b":" } else { rest }];
                }
                b'i' | b'v' => {
                    let Some(number) = core::str::from_utf8(value).ok().and_then(|value| value.parse::<i64>().ok()) else {
                        return usage();
                    };
                    if flag == b'i' { increment = number } else { initial = number }
                }
                b'l' | b'w' => {
                    let Some(number) = core::str::from_utf8(value).ok().and_then(|value| value.parse::<NonZeroUsize>().ok()) else {
                        return usage();
                    };
                    if flag == b'l' { group = number } else { width = number.get() }
                }
                b'n' => alignment = match value {
                    b"ln" => Alignment::Left,
                    b"rn" => Alignment::Right,
                    b"rz" => Alignment::Zero,
                    _ => return usage(),
                },
                b's' => separator = value,
                _ => return usage(),
            }
        }
    }
    let file = args.next().unwrap_or(b"-");
    if args.next().is_some() {
        return usage();
    }
    if input(file, |fd| {
        let page = Page::new(marker, initial, increment, continuous, group);
        process(fd, page, &rules, alignment, width, separator)
    }).is_err() {
        diagnostic(b"nl", file, b"cannot number input or write output");
        return 1;
    }
    0
}

fn process(
    fd: i32, mut page: Page<'_>, rules: &[Rule; 3], alignment: Alignment, width: usize, separator: &[u8],
) -> Result<(), u32> {
    let ctype = locale_regex_case();
    let [header, body, footer] = rules.each_ref().map(Rule::matcher);
    let mut matchers = [header?, body?, footer?];
    let mut reader = LineReader::new();
    let mut output = BufferedOutput::new(1);
    while let Some((line, terminated)) = reader.next_record(fd)? {
        if !page.delimiter(line) {
            let section = page.section() as usize;
            let number = match &rules[section] {
                Rule::Never => false,
                Rule::Text => !line.is_empty(),
                Rule::All => page.all(is_blank_line(line, ctype)),
                Rule::Pattern(_) => matchers[section].as_mut().unwrap().is_match(line, MatchOptions::default())?,
            };
            if number {
                alignment.write(page.number().ok_or(EOVERFLOW)?, width, |bytes| output.append(bytes))?;
                output.append(separator)?;
            }
            output.append(line)?;
        }
        if terminated {
            output.append(b"\n")?;
        }
    }
    output.flush()
}

fn is_blank_line(mut line: &[u8], ctype: CaseMapping) -> bool {
    while !line.is_empty() {
        let Some((character, width)) = ctype.decode(line) else { return false };
        if iswblank(character as u32) == 0 {
            return false;
        }
        line = &line[width..];
    }
    true
}

fn usage() -> i32 {
    diagnostic(b"nl", b"", b"invalid options or numbering style");
    1
}
