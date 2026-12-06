#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/collation.rs"]
mod collation;

use alloc::vec::Vec;
use dcpu32_programs::{
    expr::{self, Error, Match},
    io::{diagnostic, write_all},
    startup::Startup,
};
use dcpu32_user::{
    ffi::{ctype_codeset, locale_regex_case, locale_regex_class, select_environment_ctype},
    locale_data::collation::CollationRecord,
    regex::{CaptureRegex, CompileError, MatchOptions, Syntax},
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut operands = start.operands().peekable();
    operands.next_if(|word| *word == b"--");
    let mut arguments = Vec::new();
    for word in operands {
        if arguments.try_reserve(1).is_err() {
            return report(Error::Resource);
        }
        arguments.push(word);
    }
    let _ = unsafe { select_environment_ctype() };
    let profile = collation::profile_from_environment(start);
    let pattern_collation = profile.pattern_record();
    let value = match expr::evaluate(&arguments, collation::comparator(profile), |input, pattern| {
        match_bre(input, pattern, pattern_collation)
    }) {
        Ok(value) => value,
        Err(error) => return report(error),
    };
    if write_all(1, value.bytes()).and_then(|()| write_all(1, b"\n")).is_err() {
        diagnostic(b"expr", b"", b"cannot write result");
        return 3;
    }
    i32::from(!value.is_true())
}

fn match_bre(
    input: &[u8],
    pattern: &[u8],
    collation: Option<CollationRecord<'static>>,
) -> Result<Match, Error> {
    let regex = CaptureRegex::compile_with_ctype(
        pattern, Syntax::Basic, locale_regex_class, collation, locale_regex_case(), false,
    ).map_err(|error| match error {
        CompileError::Syntax(_) => Error::InvalidPattern,
        CompileError::Space => Error::Resource,
    })?;
    let mut captures = [None, None];
    regex.matcher().map_err(|_| Error::Resource)?
        .find_captures_longest(input, MatchOptions::default(), &mut captures)
        .map_err(|_| Error::Resource)?;
    let [whole, first] = captures;
    let anchored = whole.filter(|span| span.start == 0);
    if regex.capture_count() == 0 {
        Ok(Match::Length(anchored.map_or(0, |span| ctype_codeset().character_count(&input[span]))))
    } else {
        Ok(Match::Capture(anchored.and(first)))
    }
}

fn report(error: Error) -> i32 {
    let (message, status): (&[u8], _) = match error {
        Error::Syntax => (b"invalid expression", 2),
        Error::NonInteger => (b"non-integer argument", 2),
        Error::DivisionByZero => (b"division by zero", 2),
        Error::InvalidPattern => (b"invalid basic regular expression", 2),
        Error::Overflow => (b"integer overflow", 3),
        Error::Resource => (b"cannot evaluate expression", 3),
    };
    diagnostic(b"expr", b"", message);
    status
}
