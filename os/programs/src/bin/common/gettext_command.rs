//! Command-line adapter for the guest libc translation interfaces.
use alloc::{ffi::CString, vec::Vec};
use core::{ffi::{c_ulong, CStr}, ptr};
use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::ffi::{bindtextdomain, dgettext, dngettext, setlocale, LC_MESSAGES};

use super::c_escape;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    Singular,
    Plural,
}

impl Mode {
    fn name(self) -> &'static [u8] {
        match self {
            Self::Singular => b"gettext",
            Self::Plural => b"ngettext",
        }
    }

    fn usage(self) -> &'static [u8] {
        match self {
            Self::Singular => b"usage: gettext [-e|-E] [-d domain] [domain] msgid | gettext [-e|-E] [-n] -s [-d domain] msgid ...",
            Self::Plural => b"usage: ngettext [-e|-E] [-d domain] [domain] msgid msgid_plural n",
        }
    }
}

struct Request<'a> {
    domain: Option<&'a [u8]>,
    messages: Vec<&'a [u8]>,
    plural: Option<(&'a [u8], c_ulong)>,
    escapes: bool,
    newline: bool,
}

impl<'a> Request<'a> {
    fn parse(start: &Startup<'a>, mode: Mode) -> Option<Self> {
        let mut args = start.operands().peekable();
        let mut domain = None;
        let mut escapes = None;
        let mut separate = false;
        let mut no_newline = false;
        while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
            if word == b"--" {
                break;
            }
            let mut flags = &word[1..];
            while let Some((&flag, rest)) = flags.split_first() {
                flags = rest;
                match flag {
                    b'd' => {
                        domain = Some(if rest.is_empty() { args.next()? } else { rest });
                        break;
                    }
                    b'e' | b'E' => {
                        let enabled = flag == b'e';
                        if escapes.is_some_and(|previous| previous != enabled) {
                            return None;
                        }
                        escapes = Some(enabled);
                    }
                    b'n' if mode == Mode::Singular => no_newline = true,
                    b's' if mode == Mode::Singular => separate = true,
                    _ => return None,
                }
            }
        }
        if no_newline && !separate {
            return None;
        }

        let mut messages: Vec<_> = args.collect();
        let plural = match mode {
            Mode::Singular if separate && !messages.is_empty() => None,
            Mode::Singular if matches!(messages.len(), 1 | 2) => {
                if messages.len() == 2 {
                    domain = Some(messages.remove(0));
                }
                None
            }
            Mode::Plural if matches!(messages.len(), 3 | 4) => {
                if messages.len() == 4 {
                    domain = Some(messages.remove(0));
                }
                let count = parse_count(messages.pop()?)?;
                Some((messages.pop()?, count))
            }
            _ => return None,
        };
        let domain = domain.or_else(|| environment(start, b"TEXTDOMAIN=")).filter(|domain| !domain.is_empty());
        Some(Self { domain, messages, plural, escapes: escapes.unwrap_or(false), newline: separate && !no_newline })
    }
}

pub(super) fn run(start: &Startup<'_>, mode: Mode) -> i32 {
    let Some(request) = Request::parse(start, mode) else {
        diagnostic(mode.name(), b"", mode.usage());
        return 2;
    };
    match translate(start, request) {
        Ok(()) => 0,
        Err(message) => {
            diagnostic(mode.name(), b"", message);
            1
        }
    }
}

fn environment<'a>(start: &Startup<'a>, prefix: &[u8]) -> Option<&'a [u8]> {
    start.environment().find_map(|value| value.strip_prefix(prefix)).filter(|value| !value.is_empty())
}

fn parse_count(text: &[u8]) -> Option<c_ulong> {
    let text = text.trim_ascii_start();
    let digits = text.strip_prefix(b"+").unwrap_or(text);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    core::str::from_utf8(digits).ok()?.parse().ok()
}

fn translate(start: &Startup<'_>, request: Request<'_>) -> Result<(), &'static [u8]> {
    let domain = request.domain.map(cstring).transpose()?;
    if let Some(domain) = &domain {
        configure(start, domain)?;
    }
    let plural = request.plural
        .map(|(text, n)| operand(text, request.escapes).map(|(value, _)| (value, n)))
        .transpose()?;
    let mut newline = request.newline;
    for (index, text) in request.messages.into_iter().enumerate() {
        let (key, cancelled) = operand(text, request.escapes)?;
        newline &= !cancelled;
        if index != 0 {
            output(b" ")?;
        }
        let translated = match (&domain, &plural) {
            (Some(domain), Some((plural, n))) => unsafe { dngettext(domain.as_ptr(), key.as_ptr(), plural.as_ptr(), *n) },
            (Some(domain), None) => unsafe { dgettext(domain.as_ptr(), key.as_ptr()) },
            (None, _) => ptr::null_mut(),
        };
        // The returned C string remains readable until a configuration change.
        let text = if translated.is_null() { key.as_c_str() } else { unsafe { CStr::from_ptr(translated) } };
        output(text.to_bytes())?;
    }
    if newline {
        output(b"\n")?;
    }
    Ok(())
}

fn configure(start: &Startup<'_>, domain: &CStr) -> Result<(), &'static [u8]> {
    // The tablet startup adapter has already installed this environment.
    #[cfg(target_arch = "dcpu32")]
    for name in [c"LC_ALL", c"LC_MESSAGES", c"LANG", c"LANGUAGE", c"NLSPATH"] {
        let value = start.environment().find_map(|entry| {
            entry.strip_prefix(name.to_bytes()).and_then(|tail| tail.strip_prefix(b"="))
        });
        if let Some(value) = value {
            let value = cstring(value)?;
            if unsafe { dcpu32_user::ffi::setenv(name.as_ptr(), value.as_ptr(), 1) } != 0 {
                return Err(b"cannot initialize locale environment");
            }
        }
    }
    // Message lookup uses LC_MESSAGES. The other locale categories in the
    // guest can still be C when the environment selects a translation.
    let _ = unsafe { setlocale(LC_MESSAGES, c"".as_ptr()) };
    if let Some(directory) = environment(start, b"TEXTDOMAINDIR=") {
        let directory = cstring(directory)?;
        if unsafe { bindtextdomain(domain.as_ptr(), directory.as_ptr()) }.is_null() {
            return Err(b"cannot bind catalog directory");
        }
    }
    Ok(())
}

fn operand(mut text: &[u8], escapes: bool) -> Result<(CString, bool), &'static [u8]> {
    if !escapes {
        return Ok((cstring(text)?, false));
    }
    let mut decoded = Vec::new();
    decoded.try_reserve(text.len()).map_err(|_| b"cannot allocate message".as_slice())?;
    let mut cancelled = false;
    while let Some((&byte, rest)) = text.split_first() {
        text = rest;
        if byte == b'\\' && text.first() == Some(&b'c') {
            cancelled = true;
            break;
        }
        let decoded_byte = if byte == b'\\' { c_escape::byte(&mut text)? } else { byte };
        decoded.push(decoded_byte);
    }
    if let Some(nul) = decoded.iter().position(|&byte| byte == 0) {
        decoded.truncate(nul);
    }
    CString::new(decoded).map(|value| (value, cancelled)).map_err(|_| b"invalid message".as_slice())
}

fn cstring(bytes: &[u8]) -> Result<CString, &'static [u8]> {
    CString::new(bytes).map_err(|_| b"invalid string".as_slice())
}

fn output(bytes: &[u8]) -> Result<(), &'static [u8]> {
    write_all(1, bytes).map_err(|_| b"cannot write output".as_slice())
}
