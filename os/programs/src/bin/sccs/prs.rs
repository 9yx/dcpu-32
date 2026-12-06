//! POSIX CLI adapter for SCCS history reports.
use alloc::vec::Vec;

use dcpu32_programs::{io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{PATH_MAX, realpath};

use super::{edit, history::{full_sid, report::{self, Date, Direction, Options}}, Layout, pending, snapshot, split_path, NAME};

pub(super) fn run<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut options = Options::default();
    while let Some(arg) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if arg == b"--" { break; }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'a' if !options.all => options.all = true,
                b'e' | b'l' if options.direction == Direction::Exact => {
                    options.direction = if flag == b'e' { Direction::Earlier } else { Direction::Later };
                }
                b'r' if !options.explicit_revision => {
                    options.explicit_revision = true;
                    if !rest.is_empty() {
                        if !full_sid(rest) { return usage(); }
                        options.revision = Some(rest);
                    }
                    break;
                }
                b'c' | b'd' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else { return usage(); };
                    if flag == b'c' && options.cutoff.is_none() {
                        let Ok(date) = Date::cutoff(value) else { return usage(); };
                        options.cutoff = Some(date);
                    } else if flag == b'd' && options.dataspec.is_none() {
                        options.dataspec = Some(value);
                    } else {
                        return usage();
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let files: Vec<_> = args.collect();
    if files.is_empty() || (options.cutoff.is_some() && (options.explicit_revision || options.direction == Direction::Exact)) {
        return usage();
    }
    pending::visit(layout, &files, |layout, file, _| {
        let (path, _, module) = layout.paths(file)?;
        let (_, archive) = snapshot(&path)?;
        let (_, name) = split_path(&path);
        let mut resolved = [0; PATH_MAX];
        let has_field = |field: &[u8]| options.dataspec.is_some_and(|spec| spec.windows(4).any(|word| word == field));
        let with_body = has_field(b":GB:");
        let absolute;
        let full = if has_field(b":PN:") {
            realpath(&path, &mut resolved).unwrap_or(&path)
        } else if with_body {
            absolute = edit::keyword_path(&path)?;
            &absolute
        } else {
            &path
        };
        let now = with_body.then(|| edit::keyword_time(start, None)).transpose()?;
        report::print(&archive, name, &path, full, module, now, &options, |bytes| {
            write_all(1, bytes).map_err(|_| b"cannot write SCCS report".as_slice())
        })
    })
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs prs [-a] [-d dataspec] [-e|-l] [-r[SID] | -c cutoff] history...");
    2
}
