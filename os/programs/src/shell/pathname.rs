//! Adapt shell quote metadata to the shared guest pathname expansion.
use super::syntax::{Error, Pattern, PatternLocale};
use dcpu32_user::{glob::expand_shell, PATH_MAX};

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
