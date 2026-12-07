//! Adapter for the expansion-only invocation used by libc.

use super::{lookup_pattern_locale, pathname, syntax, Documents, Edits, Error, Expansion, ForItems, Variables, JOBS};
use crate::{io::write_all, shell::parameters::WordExpansion};
use dcpu32_user::wordexp as protocol;

pub(super) fn run<'a>(
    environment: &'a [&'a [u8]], mut args: impl Iterator<Item = &'a [u8]>,
) -> i32 {
    let (Some([flag]), Some(source), None) = (args.next(), args.next(), args.next()) else {
        return protocol::SYNTAX;
    };
    let flags = flag.wrapping_sub(b'0');
    if flags & !(protocol::NO_COMMAND | protocol::REQUIRE_DEFINED) != 0 {
        return protocol::SYNTAX;
    }
    let mode = Some(WordExpansion {
        no_command: flags & protocol::NO_COMMAND != 0,
        require_defined: flags & protocol::REQUIRE_DEFINED != 0,
    });
    let mut items = ForItems::new();
    let documents = syntax::may_have_here_documents(source).then(|| Documents::new(source));
    let here = documents.as_ref().map(Documents::root);
    let result = (|| {
        // Validate the entire input before any substitution can run.
        let mut checking = Expansion { wordexp: mode, ..Expansion::syntax_at(0, here) };
        items.load(Some(source), &mut checking, None)?;

        let mut edits = Edits::new();
        let mut variables = Variables::new(environment, &mut edits);
        if let Some(ifs) = environment.iter().find_map(|entry| entry.strip_prefix(b"IFS=")) {
            variables.assign(b"IFS", ifs, false)?;
        }
        let mut jobs = JOBS.borrow_mut();
        let mut expansion = Expansion {
            variables: variables.writable(None),
            locale_lookup: Some(lookup_pattern_locale),
            wordexp: mode,
            here,
            pid: dcpu32_user::getpid().unwrap_or(0),
            user_home: Some(|login, path| crate::accounts::home(login, path).map_err(|_| Error::Limit)),
            capture: Some(&mut *jobs),
            ..Expansion::new(0, None)
        };
        items.load(Some(source), &mut expansion, Some(pathname::lookup))?;
        if items.values().map(<[u8]>::len).sum::<usize>() > protocol::MAX_BYTES {
            return Err(Error::Limit);
        }
        for word in items.values() {
            write_all(1, word).map_err(|_| Error::Capture)?;
            write_all(1, b"\0").map_err(|_| Error::Capture)?;
        }
        Ok(())
    })();
    match result {
        Ok(()) => 0,
        Err(Error::BadCharacter) => protocol::BADCHAR,
        Err(Error::BadValue) => protocol::BADVAL,
        Err(Error::Parameter) if flags & protocol::REQUIRE_DEFINED != 0 => protocol::BADVAL,
        Err(Error::CommandSubstitution) => protocol::CMDSUB,
        Err(Error::Limit | Error::Capture) => protocol::NOSPACE,
        Err(_) => protocol::SYNTAX,
    }
}
