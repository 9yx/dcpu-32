//! Compose the SCCS delta and get operations.
use alloc::vec::Vec;

use dcpu32_programs::{io::diagnostic, startup::Startup};

use super::{Layout, NAME, Options, delta, get, history::{Selection, report::Date}};

pub(super) fn run<'a>(
    start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>, edit: bool,
) -> i32 {
    let mut args = args.peekable();
    let mut commit = delta::Options { keep: edit, ..delta::Options::default() };
    let mut retrieve = Options {
        edit, no_output: edit, selection: Selection { top: true, ..Selection::default() },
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

    let files: Vec<_> = args.collect();
    if files.is_empty() { return usage(); }
    let mut failed = false;
    for &file in &files {
        if let Err(message) = delta::record(start, layout, file, &commit) {
            diagnostic(NAME, file, message);
            failed = true;
        }
    }
    if failed { return 1; }

    let heading = files.len() > 1;
    for file in files {
        if let Err(message) = get(start, layout, file, &retrieve, heading) {
            diagnostic(NAME, file, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs {delget|deledit} [-beklps] [-r SID] [-c cutoff] [-i list] [-x list] [-m list] [-ycomment] file...");
    2
}
