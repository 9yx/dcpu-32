//! C ownership and byte offsets for the shared guest regular expression engine.

use core::{ffi::{c_char, c_int, CStr}, mem::{align_of, replace, size_of}, ptr};

use crate::{
    allocator::{allocate, release},
    regex::{CaptureError, CaptureRegex, CompileError, ErrorKind, MatchOptions, Regex, Syntax},
};

pub const REG_EXTENDED: c_int = 1;
pub const REG_ICASE: c_int = 2;
pub const REG_NEWLINE: c_int = 4;
pub const REG_NOSUB: c_int = 8;
pub const REG_MINIMAL: c_int = 16;
pub const REG_NOTBOL: c_int = 1;
pub const REG_NOTEOL: c_int = 2;

pub const REG_NOMATCH: c_int = 1;
pub const REG_BADPAT: c_int = 2;
pub const REG_ECOLLATE: c_int = 3;
pub const REG_ECTYPE: c_int = 4;
pub const REG_EESCAPE: c_int = 5;
pub const REG_ESUBREG: c_int = 6;
pub const REG_EBRACK: c_int = 7;
pub const REG_EPAREN: c_int = 8;
pub const REG_EBRACE: c_int = 9;
pub const REG_BADBR: c_int = 10;
pub const REG_ERANGE: c_int = 11;
pub const REG_ESPACE: c_int = 12;
pub const REG_BADRPT: c_int = 13;

enum Pattern {
    Test(Regex),
    Capture(CaptureRegex),
}

struct Compiled {
    pattern: Pattern,
    flags: c_int,
}

#[repr(C)]
pub struct RegexResult {
    pub re_nsub: usize,
    compiled: *mut Compiled,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RegexMatch {
    pub rm_so: c_int,
    pub rm_eo: c_int,
}

fn compile_code(error: CompileError) -> c_int {
    let CompileError::Syntax(error) = error else { return REG_ESPACE; };
    match error.kind {
        ErrorKind::Nul | ErrorKind::Encoding | ErrorKind::Alternative => REG_BADPAT,
        ErrorKind::Escape => REG_EESCAPE,
        ErrorKind::Parenthesis => REG_EPAREN,
        ErrorKind::BackReference => REG_ESUBREG,
        ErrorKind::Repetition => REG_BADRPT,
        ErrorKind::Interval => REG_BADBR,
        ErrorKind::Brace => REG_EBRACE,
        ErrorKind::Bracket => REG_EBRACK,
        ErrorKind::CharacterClass => REG_ECTYPE,
        ErrorKind::CollatingElement => REG_ECOLLATE,
        ErrorKind::Range => REG_ERANGE,
    }
}

/// # Safety
/// The destination is writable and pattern is a readable C string.
#[no_mangle]
pub unsafe extern "C" fn regcomp(result: *mut RegexResult, pattern: *const c_char, flags: c_int) -> c_int {
    if result.is_null() || pattern.is_null() || flags & !(REG_EXTENDED | REG_ICASE | REG_NEWLINE | REG_NOSUB | REG_MINIMAL) != 0 {
        return REG_BADPAT;
    }
    let syntax = if flags & REG_EXTENDED == 0 { Syntax::Basic }
        else { Syntax::Extended { minimal: flags & REG_MINIMAL != 0 } };
    let source = unsafe { CStr::from_ptr(pattern) }.to_bytes();
    let collation = super::pattern::installed_collation();
    let case = super::locale_regex_case();
    let pattern = if flags & REG_NOSUB != 0 {
        Regex::compile_with_ctype(source, syntax, super::locale_regex_class, collation, case, flags & REG_ICASE != 0).map(Pattern::Test)
    } else {
        CaptureRegex::compile_with_ctype(source, syntax, super::locale_regex_class, collation, case, flags & REG_ICASE != 0).map(Pattern::Capture)
    };
    let pattern = match pattern {
        Ok(pattern) => pattern,
        Err(error) => return compile_code(error),
    };
    let re_nsub = match &pattern {
        Pattern::Test(regex) => regex.capture_count(),
        Pattern::Capture(regex) => regex.capture_count(),
    };
    let compiled = allocate(size_of::<Compiled>(), align_of::<Compiled>()).cast::<Compiled>();
    if compiled.is_null() {
        return REG_ESPACE;
    }
    unsafe {
        compiled.write(Compiled { pattern, flags });
        result.write(RegexResult { re_nsub, compiled });
    }
    0
}

/// # Safety
/// The regex is live, text is a C string and required match slots are writable.
#[no_mangle]
pub unsafe extern "C" fn regexec(
    regex: *const RegexResult, text: *const c_char, count: usize, output: *mut RegexMatch, flags: c_int,
) -> c_int {
    if text.is_null() || flags & !(REG_NOTBOL | REG_NOTEOL) != 0 {
        return REG_BADPAT;
    }
    let Some(regex) = (unsafe { regex.as_ref().and_then(|regex| regex.compiled.as_ref()) }) else {
        return REG_BADPAT;
    };
    let input = unsafe { CStr::from_ptr(text) }.to_bytes();
    let options = MatchOptions {
        ignore_case: regex.flags & REG_ICASE != 0,
        newline_sensitive: regex.flags & REG_NEWLINE != 0,
        not_beginning_of_line: flags & REG_NOTBOL != 0,
        not_end_of_line: flags & REG_NOTEOL != 0,
    };
    let result = match &regex.pattern {
        Pattern::Test(pattern) => pattern.matcher()
            .and_then(|mut matcher| matcher.is_match(input, options)).map_err(|_| REG_ESPACE),
        Pattern::Capture(pattern) => {
            if count != 0 && output.is_null() {
                return REG_BADPAT;
            }
            pattern.matcher().map_err(|_| REG_ESPACE).and_then(|mut matcher| {
                matcher.find_into(input, options, count, |index, span| {
                    let value = match span {
                        Some(span) => RegexMatch { rm_so: span.start as c_int, rm_eo: span.end as c_int },
                        None => RegexMatch { rm_so: -1, rm_eo: -1 },
                    };
                    unsafe { output.add(index).write(value) };
                }).map_err(|error| match error {
                    CaptureError::Resource(_) => REG_ESPACE,
                    CaptureError::Ambiguous => REG_BADPAT,
                })
            })
        }
    };
    match result { Ok(true) => 0, Ok(false) => REG_NOMATCH, Err(error) => error }
}

/// # Safety
/// A nonzero capacity requires a writable buffer of at least that size.
#[no_mangle]
pub unsafe extern "C" fn regerror(
    error: c_int, _: *const RegexResult, buffer: *mut c_char, capacity: usize,
) -> usize {
    let message: &[u8] = match error {
        REG_NOMATCH => b"No match",
        REG_BADPAT => b"Invalid regular expression",
        REG_ECOLLATE => b"Invalid collating element",
        REG_ECTYPE => b"Invalid character class",
        REG_EESCAPE => b"Trailing backslash",
        REG_ESUBREG => b"Invalid backreference",
        REG_EBRACK => b"Unbalanced brackets",
        REG_EPAREN => b"Unbalanced parentheses",
        REG_EBRACE => b"Unbalanced braces",
        REG_BADBR => b"Invalid repetition interval",
        REG_ERANGE => b"Invalid range",
        REG_ESPACE => b"Regular expression storage exhausted",
        REG_BADRPT => b"Invalid repetition",
        _ => b"Unknown regular expression error",
    };
    if capacity != 0 {
        let length = message.len().min(capacity - 1);
        unsafe {
            ptr::copy_nonoverlapping(message.as_ptr(), buffer.cast(), length);
            buffer.add(length).write(0);
        }
    }
    message.len() + 1
}

/// # Safety
/// The regex was initialized by a successful call to regcomp.
#[no_mangle]
pub unsafe extern "C" fn regfree(regex: *mut RegexResult) {
    let Some(regex) = (unsafe { regex.as_mut() }) else { return; };
    let compiled = replace(&mut regex.compiled, ptr::null_mut());
    if !compiled.is_null() {
        unsafe {
            ptr::drop_in_place(compiled);
            release(compiled.cast());
        }
    }
}
