//! Guest stdin and shell variable adapter for the read builtin.

use super::{
    read_fields,
    syntax::{MAX_ARGS, MAX_LINE},
    variables::{valid_name, Edits, Variables},
};
use crate::io::{diagnostic, read_byte, write_all};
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
    TooLong,
    NullByte,
}

fn line(
    options: Options,
    interactive: bool,
    ps2: &[u8],
    bytes: &mut [u8; MAX_LINE],
    escaped: &mut [u8],
) -> Result<(usize, bool), InputError> {
    let mut len = 0;
    let mut quoted = false;
    let mut invalid = None;
    let mut terminated = false;
    while let Some(byte) = read_byte(0).map_err(InputError::Descriptor)? {
        if !quoted && byte == options.delimiter {
            terminated = true;
            break;
        }
        if quoted && (byte == b'\n' || byte == options.delimiter) {
            quoted = false;
            if byte == b'\n' && interactive && isatty(0).unwrap_or(false) {
                let _ = write_all(2, ps2);
            }
            continue;
        }
        if !quoted && !options.raw && byte == b'\\' {
            quoted = true;
            continue;
        }
        // Drain an invalid record so later commands start at the next record.
        if byte == 0 {
            invalid = Some(InputError::NullByte);
        } else if len == bytes.len() {
            invalid = Some(InputError::TooLong);
        } else {
            bytes[len] = byte;
            if quoted {
                escaped[len / 8] |= 1 << (len % 8);
            }
            len += 1;
        }
        quoted = false;
    }
    invalid.map_or(Ok((len, terminated)), Err)
}

#[inline(never)]
pub(super) fn run<'a>(
    args: impl Iterator<Item = &'a [u8]>,
    variables: &mut Variables<'_>,
    temporary: Option<&Edits>,
    interactive: bool,
) -> u8 {
    let mut args = args.peekable();
    let Some(options) = Options::parse(&mut args) else {
        diagnostic(NAME, b"", b"usage: read [-r] [-d delim] var...");
        return 2;
    };
    let mut names = [&b""[..]; MAX_ARGS];
    let mut count = 0;
    for name in args {
        if !valid_name(name) || count == names.len() {
            diagnostic(NAME, name, b"invalid variable name or too many operands");
            return 2;
        }
        names[count] = name;
        count += 1;
    }
    if count == 0 {
        diagnostic(NAME, b"", b"expected at least one variable name");
        return 2;
    }

    let view = variables.view();
    let view = temporary.map_or(view, |edits| view.with(edits));
    let ps2 = view.value(b"PS2").unwrap_or(b"> ");
    let mut bytes = [0; MAX_LINE];
    let mut escaped = [0; MAX_LINE.div_ceil(8)];
    let (len, terminated) = match line(options, interactive, ps2, &mut bytes, &mut escaped) {
        Ok(input) => input,
        Err(InputError::Descriptor(EINTR)) => return 128 + SIGINT as u8,
        Err(error) => {
            let reason: &[u8] = match error {
                InputError::Descriptor(_) => b"cannot read standard input",
                InputError::TooLong => b"input exceeds shell limits",
                InputError::NullByte => b"unexpected NUL byte",
            };
            diagnostic(NAME, b"", reason);
            return 2;
        }
    };
    let bytes = &bytes[..len];
    let mut fields = [(0, 0); MAX_ARGS];
    let ifs = view.ifs();
    if ifs.is_empty() {
        fields[0] = (0, len);
    } else {
        read_fields::split(bytes, &escaped, ifs, &mut fields[..count]);
    }
    for (&name, &(start, end)) in names[..count].iter().zip(&fields) {
        if let Err(error) = variables.assign(name, &bytes[start..end], false) {
            diagnostic(NAME, name, error.message());
            return 2;
        }
    }
    u8::from(!terminated)
}
