//! Adapt vi completion to shell word and pathname expansion.

use super::{glyph, Shell, Vec};
use crate::{
    io::write_all,
    shell::{
        parameters::WordExpansion,
        pathname,
        run::quote_shell,
        syntax::{Error, ForItems},
        variables::Edits,
        vi::{Completion, Line},
    },
};
use dcpu32_user::{encoding::conversion::LocaleCodeset, stat, stat::{S_IFDIR, S_IFMT}, EINTR, ENOMEM};

pub(super) fn apply(shell: &mut Shell<'_>, line: &mut Line<'_>, action: Completion) -> Result<bool, u32> {
    let Some(span) = line.word_at_cursor() else { return Ok(false) };
    let mut paths = ForItems::new();
    let mut edits = Edits::new();
    let result = {
        let mut expansion = shell.expansion(true, Some(&mut edits), None);
        expansion.wordexp = Some(WordExpansion {
            no_command: action != Completion::List,
            require_defined: false,
        });
        paths.complete(&line.text[span.clone()], &mut expansion, pathname::lookup_completion)
    };
    match result {
        Ok(()) => (),
        Err(Error::Interrupted) => return Err(EINTR),
        Err(_) => return Ok(false),
    }

    let mut values = paths.values();
    let Some(first) = values.next() else { return Ok(false) };
    if action == Completion::List {
        write_all(2, b"\n")?;
        for value in core::iter::once(first).chain(values) {
            display(value, line.case.is_utf8())?;
        }
        return Ok(true);
    }

    let mut replacement = Vec::new();
    match action {
        Completion::Prefix => {
            let mut values = values.peekable();
            let unique = values.peek().is_none();
            let mut length = first.len();
            for value in values {
                length = first[..length].iter().zip(value).take_while(|(left, right)| left == right).count();
            }
            if line.case.is_utf8() {
                length = complete_characters(first, length);
            }
            if length == 0 {
                return Ok(false);
            }
            quote_path(&mut replacement, &first[..length])?;
            if unique {
                if is_directory(first) {
                    if !first.ends_with(b"/") {
                        append(&mut replacement, b"/")?;
                    }
                } else {
                    append(&mut replacement, b" ")?;
                }
            }
        }
        Completion::All => {
            quote_path(&mut replacement, first)?;
            for value in values {
                append(&mut replacement, b" ")?;
                quote_path(&mut replacement, value)?;
            }
        }
        Completion::List => unreachable!(),
    }
    line.replace_word(span, &replacement)?;
    Ok(true)
}

fn is_directory(path: &[u8]) -> bool {
    stat(path).is_ok_and(|info| info.st_mode & S_IFMT == S_IFDIR)
}

fn complete_characters(path: &[u8], length: usize) -> usize {
    let mut at = 0;
    while at < length {
        let end = at + LocaleCodeset::UTF8.first_character_width(&path[at..]);
        if end > length {
            break;
        }
        at = end;
    }
    at
}

fn quote_path(output: &mut Vec<u8>, path: &[u8]) -> Result<(), u32> {
    if !path.is_empty() && path.iter().all(|&byte| byte.is_ascii_alphanumeric() || b"/.-_".contains(&byte)) {
        append(output, path)
    } else {
        quote_shell(path, |bytes| append(output, bytes))
    }
}

fn append(output: &mut Vec<u8>, bytes: &[u8]) -> Result<(), u32> {
    output.try_reserve(bytes.len()).map_err(|_| ENOMEM)?;
    output.extend_from_slice(bytes);
    Ok(())
}

fn display(path: &[u8], multibyte: bool) -> Result<(), u32> {
    let mut output = Vec::new();
    let mut rest = path;
    while !rest.is_empty() {
        let len = if multibyte { LocaleCodeset::UTF8.first_character_width(rest) } else { 1 };
        let glyph = glyph(&rest[..len], multibyte);
        append(&mut output, &glyph.bytes[..glyph.len])?;
        rest = &rest[len..];
    }
    if !path.ends_with(b"/") && is_directory(path) {
        append(&mut output, b"/")?;
    }
    append(&mut output, b"\n")?;
    write_all(2, &output)
}
