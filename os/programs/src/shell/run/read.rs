//! Guest stdin and shell variable adapter for the read builtin.

extern crate alloc;

use alloc::vec::Vec;
use super::{lookup_pattern_locale, Shell};
use super::super::{
    ifs::Ifs,
    parameters::LocaleUse,
    read_fields,
    variables::{valid_name, Edits},
};
use crate::io::diagnostic;
use dcpu32_user::{isatty, signal::SIGINT, EINTR};

const NAME: &[u8] = b"read";

struct Options {
    raw: bool,
    delimiter: u8,
}

impl Options {
    fn parse<'a>(args: &mut core::iter::Peekable<impl Iterator<Item = &'a [u8]>>) -> Option<Self> {
        let mut options = Self { raw: false, delimiter: b'\n' };
        while let Some(arg) = args.peek().copied().filter(|arg| arg.starts_with(b"-")) {
            args.next();
            if arg == b"--" {
                break;
            }
            let mut flags = &arg[1..];
            if flags.is_empty() {
                return None;
            }
            while let Some((&flag, rest)) = flags.split_first() {
                flags = rest;
                match flag {
                    b'r' => options.raw = true,
                    b'd' => {
                        let argument = if rest.is_empty() { args.next()? } else { rest };
                        options.delimiter = match argument {
                            [] => 0,
                            [byte] => *byte,
                            _ => return None,
                        };
                        break;
                    }
                    _ => return None,
                }
            }
        }
        Some(options)
    }
}

enum InputError {
    Descriptor(u32),
    NoMemory,
    NullByte,
}

fn line(
    options: Options,
    interactive: bool,
    preserve_escapes: bool,
    mut next_byte: impl FnMut() -> Result<Option<u8>, u32>,
    mut prompt: impl FnMut(),
    bytes: &mut Vec<u8>,
    escaped: &mut Vec<u8>,
) -> Result<bool, InputError> {
    let mut invalid = None;
    let mut terminated = false;
    let mut push = |byte: u8, quoted: bool| {
        // Drain an invalid record so later commands start at the next record.
        if invalid.is_some() {
            return;
        }
        if byte == 0 {
            invalid = Some(InputError::NullByte);
            return;
        }
        if bytes.try_reserve(1).is_err() {
            invalid = Some(InputError::NoMemory);
            return;
        }
        if quoted && !preserve_escapes {
            let index = bytes.len() / 8;
            if index >= escaped.len() {
                if escaped.try_reserve(index + 1 - escaped.len()).is_err() {
                    invalid = Some(InputError::NoMemory);
                    return;
                }
                escaped.resize(index + 1, 0);
            }
            escaped[index] |= 1 << (bytes.len() % 8);
        }
        bytes.push(byte);
    };
    while let Some(mut byte) = next_byte().map_err(InputError::Descriptor)? {
        if byte == options.delimiter {
            terminated = true;
            break;
        }
        let quoted = !options.raw && byte == b'\\';
        if quoted {
            let following = next_byte().map_err(InputError::Descriptor)?;
            if following == Some(b'\n') && interactive && isatty(0).unwrap_or(false) {
                prompt();
            }
            // Continue at the selected delimiter, which defaults to newline.
            if following == Some(options.delimiter) {
                continue;
            }
            if preserve_escapes {
                push(b'\\', false);
            }
            let Some(following) = following else { break };
            byte = following;
        }
        push(byte, quoted);
    }
    invalid.map_or(Ok(terminated), Err)
}

#[inline(never)]
pub(super) fn run<'a>(
    args: impl Iterator<Item = &'a [u8]>,
    shell: &mut Shell<'_>,
    temporary: Option<&Edits>,
) -> u8 {
    let mut args = args.peekable();
    let Some(options) = Options::parse(&mut args) else {
        diagnostic(NAME, b"", b"usage: read [-r] [-d delim] var...");
        return 2;
    };
    let mut names = Vec::new();
    for name in args {
        if !valid_name(name) {
            diagnostic(NAME, name, b"invalid variable name");
            return 2;
        }
        if names.try_reserve(1).is_err() {
            diagnostic(NAME, b"", b"cannot allocate variable names");
            return 2;
        }
        names.push(name);
    }
    if names.is_empty() {
        diagnostic(NAME, b"", b"expected at least one variable name");
        return 2;
    }
    let mut fields = Vec::new();
    if fields.try_reserve_exact(names.len()).is_err() {
        diagnostic(NAME, b"", b"cannot allocate field boundaries");
        return 2;
    }
    fields.resize(names.len(), (0, 0));

    let mut bytes = Vec::new();
    let mut escaped = Vec::new();
    let interruptible = shell.signal_prompt;
    let view = shell.variables.view();
    let view = temporary.map_or(view, |edits| view.with(edits));
    let preserve_escapes = view.ifs().is_empty();
    // Empty IFS skips field splitting and its removal of escape backslashes.
    let terminated = match line(
        options, shell.interactive, preserve_escapes, || super::input_byte(0, interruptible),
        || shell.prompt(b"PS2", b"> ", temporary), &mut bytes, &mut escaped,
    ) {
        Ok(input) => input,
        Err(InputError::Descriptor(EINTR)) => return 128 + SIGINT as u8,
        Err(error) => {
            let reason: &[u8] = match error {
                InputError::Descriptor(_) => b"cannot read standard input",
                InputError::NoMemory => b"cannot allocate input record",
                InputError::NullByte => b"unexpected NUL byte",
            };
            diagnostic(NAME, b"", reason);
            return 2;
        }
    };
    let view = shell.variables.view();
    let view = temporary.map_or(view, |edits| view.with(edits));
    let separators = view.ifs();
    if separators.is_empty() {
        fields[0] = (0, bytes.len());
    } else {
        let ifs = Ifs::new(separators, || lookup_pattern_locale(view, LocaleUse::Characters).ctype.is_multibyte());
        read_fields::split(&bytes, &escaped, ifs, &mut fields);
    }
    for (&name, &(start, end)) in names.iter().zip(&fields) {
        if let Err(error) = shell.variables.assign(name, &bytes[start..end], false) {
            diagnostic(NAME, name, error.message());
            return 2;
        }
    }
    u8::from(!terminated)
}
