//! Compose the SCCS delta and get operations.
use alloc::vec::Vec;

use dcpu32_programs::{io::diagnostic, startup::Startup};

use super::{Layout, NAME, Options, delta, get, history::report::Date, interrupt, mr};

pub(super) fn run<'a>(
    start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>, edit: bool,
) -> i32 {
    let mut args = args.peekable();
    let mut commit = delta::Options { keep: edit, ..delta::Options::default() };
    let mut retrieve = Options {
        edit, no_output: edit,
        ..Options::default()
    };
    while let Some(word) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b's' => { commit.quiet = true; retrieve.quiet = true; }
                b'b' => retrieve.branch = true,
                b'e' => retrieve.edit = true,
                b'k' => retrieve.raw = true,
                b'l' => retrieve.selection.summary = true,
                b'p' => commit.report = true,
                b'y' => { commit.comment = Some(rest); break; }
                b'm' | b'r' | b'c' | b'i' | b'x' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else { return usage(); };
                    match flag {
                        b'm' => commit.requests = Some(value),
                        b'r' => commit.revision = Some(value),
                        b'i' => retrieve.selection.include = Some(value),
                        b'x' => retrieve.selection.exclude = Some(value),
                        _ => {
                            let Ok(cutoff) = Date::get_cutoff(value) else { return usage(); };
                            retrieve.selection.cutoff = Some(cutoff);
                        }
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }

    if args.peek().is_none() { return usage(); }
    if let Err(message) = interrupt::install() {
        diagnostic(NAME, b"", message);
        return 1;
    }
    let mut committed = Vec::new();
    let mut failed = false;
    for file in args {
        match delta::record(start, layout, file, &commit) {
            Ok(id) => committed.push((file, id)),
            Err(message) => {
                diagnostic(NAME, file, message);
                failed = true;
                if message == mr::VALIDATION_FAILED || interrupt::check().is_err() { break; }
            }
        }
    }
    if failed || interrupt::check().is_err() { return interrupt::status(1); }

    let heading = committed.len() > 1;
    for (file, id) in committed {
        let mut selection = retrieve.selection;
        selection.top = selection.cutoff.is_some();
        selection.revision = (!selection.top).then_some(id.as_slice());
        let options = Options { selection, ..retrieve };
        if let Err(message) = interrupt::protected(|| {
            interrupt::check()?;
            get(start, layout, file, &options, heading)
        }) {
            diagnostic(NAME, file, message);
            failed = true;
        }
    }
    interrupt::status(i32::from(failed))
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs {delget|deledit} [-beklps] [-r SID] [-c cutoff] [-i list] [-x list] [-m list] [-ycomment] file...");
    2
}
