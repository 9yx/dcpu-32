//! Adapt shell quote metadata to the shared guest pathname expansion.
use super::syntax::{Error, Pattern, PatternLocale, Word};
use dcpu32_user::{encoding::conversion::LocaleCodeset, glob::expand_shell, locale_data::collation::UnicodeOrder, PATH_MAX};

type Emit<'a> = dyn FnMut(&[u8]) -> Result<(), Error> + 'a;

pub(super) fn lookup(
    pattern: Pattern<'_>, locale: PatternLocale<'static>, emit: &mut Emit<'_>,
) -> Result<(), Error> {
    // An unquoted backslash produced by an expansion escapes the next byte
    // in the pattern. If no match is found the caller still has the original.
    let mut bytes = [0; PATH_MAX - 1];
    let mut quoted = [0; (PATH_MAX - 1).div_ceil(8)];
    let mut len = 0;
    let mut escape = false;
    for (index, &byte) in pattern.bytes().iter().enumerate() {
        if !escape && byte == b'\\' && pattern.unquoted(index) && index + 1 < pattern.bytes().len() {
            escape = true;
            continue;
        }
        let Some(dest) = bytes.get_mut(len) else { return Ok(()); };
        *dest = byte;
        if escape || !pattern.unquoted(index) {
            quoted[len / 8] |= 1 << (len % 8);
        }
        len += 1;
        escape = false;
    }
    let pattern = Pattern::new(&bytes[..len], &quoted).with_ctype(locale.ctype);
    let mut error = Error::Limit;
    let complete = expand_shell(pattern, locale.matching_record(), |path| match emit(path) {
        Ok(()) => true,
        Err(cause) => {
            error = cause;
            false
        }
    });
    if complete { Ok(()) } else { Err(error) }
}

pub(super) fn lookup_completion(
    pattern: Pattern<'_>, locale: PatternLocale<'static>, emit: &mut Emit<'_>,
) -> Result<(), Error> {
    if pattern.might_expand() {
        return lookup(pattern, locale, emit);
    }
    let len = pattern.bytes().len();
    let mut bytes = [0; PATH_MAX - 1];
    if len >= bytes.len() {
        return Ok(());
    }
    bytes[..len].copy_from_slice(pattern.bytes());
    bytes[len] = b'*';
    let mut quoted = [0; (PATH_MAX - 1).div_ceil(8)];
    for at in 0..len {
        if !pattern.unquoted(at) {
            quoted[at / 8] |= 1 << (at % 8);
        }
    }
    lookup(Pattern::new(&bytes[..=len], &quoted), locale, emit)
}

/// Order one list without encoding pathnames as lines or shell source.
pub(super) fn sort_unicode(
    text: &[u8], paths: &mut [Word], codeset: LocaleCodeset, order: UnicodeOrder,
) -> Result<(), Error> {
    use dcpu32_user::{close, dup2, execve, exit, fork, pipe, waitpid, wordexp::MAX_WORDS, EINTR};

    let mut argv = [&[][..]; MAX_WORDS + 2];
    argv[0] = b"sort";
    argv[1] = crate::sort::PATHNAME_ORDER_OPTION;
    let argc = paths.len() + 2;
    let arguments = argv.get_mut(2..argc).ok_or(Error::Limit)?;
    for (argument, path) in arguments.iter_mut().zip(paths.iter()) {
        *argument = path.get(text);
    }
    let key = b"DCPU32_PATHNAME_CODESET=";
    let mut variable = [0; 48];
    let len = key.len() + codeset.name().len();
    variable[..key.len()].copy_from_slice(key);
    variable[key.len()..len].copy_from_slice(codeset.name());

    let (reader, writer) = pipe().map_err(|_| Error::Capture)?;
    let child = match fork() {
        Ok(0) => {
            let _ = close(reader);
            if writer != 1 {
                if dup2(writer, 1).is_err() {
                    exit(1);
                }
                let _ = close(writer);
            }
            let environment: [&[u8]; 2] = [&variable[..len], b"DCPU32_PATHNAME_ROOT=1"];
            let count = 1 + usize::from(matches!(order, UnicodeOrder::Root));
            let _ = execve(b"/bin/sort", &argv[..argc], &environment[..count]);
            exit(1);
        }
        Ok(child) => child,
        Err(_) => {
            let _ = close(reader);
            let _ = close(writer);
            return Err(Error::Capture);
        }
    };
    let _ = close(writer);

    let mut indices = [0; MAX_WORDS];
    let count = crate::io::read_bounded(reader, &mut indices[..paths.len()]);
    let _ = close(reader);
    let status = loop {
        match waitpid(child, 0) {
            Err(EINTR) => continue,
            result => break result.map_err(|_| Error::Capture)?.1,
        }
    };
    if status != 0 || count != Ok(Some(paths.len())) {
        return Err(Error::Capture);
    }

    let mut sorted = [paths[0]; MAX_WORDS];
    let mut seen = [false; MAX_WORDS];
    for (slot, &index) in indices[..paths.len()].iter().enumerate() {
        let index = usize::from(index);
        sorted[slot] = *paths.get(index).ok_or(Error::Capture)?;
        if core::mem::replace(&mut seen[index], true) {
            return Err(Error::Capture);
        }
    }
    paths.copy_from_slice(&sorted[..paths.len()]);
    Ok(())
}
