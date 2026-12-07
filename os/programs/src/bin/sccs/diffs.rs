//! Compare a working copy with an SCCS revision through the shared diff engine.
use alloc::vec::Vec;

use dcpu32_programs::{calendar::resolve_timezone, io::{diagnostic, write_all}, startup::Startup};
use dcpu32_user::{EINTR, calendar::TimeZone, close, dup2, encoding::case::CaseMapping, execvp_iter, exit, fork, pipe, waitpid};

use super::{
    Error, Layout, NAME, compare::{self, Difference}, history::{self, Selection, report::Date},
    lines::BufferedOutput, pending, render::Format, snapshot, time_locale,
};

struct Options<'a> {
    selection: Selection<'a>,
    format: Format,
    space: bool,
    identical: bool,
    paginate: bool,
}

pub(super) fn run<'a>(
    start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>,
) -> i32 {
    let mut args = args.peekable();
    let mut options = Options {
        selection: Selection::default(), format: Format::Normal, space: false,
        identical: false, paginate: false,
    };
    while let Some(word) = args.next_if(|word| word.starts_with(b"-") && word.len() > 1) {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'b' => options.space = true,
                b'e' => options.format = Format::Ed,
                b'f' => options.format = Format::Forward,
                b'u' => options.format = Format::Unified(3),
                b'h' => (), // The shared matcher already handles large files.
                b't' => options.selection.top = true,
                b's' => options.identical = true,
                b'l' => options.paginate = true,
                b'C' => {
                    let width = if rest.is_empty() {
                        args.next_if(|word| !word.is_empty() && word.iter().all(u8::is_ascii_digit))
                            .map_or(Some(3), compare::decimal)
                    } else {
                        compare::decimal(rest)
                    };
                    let Some(width) = width.filter(|&width| width != 0) else { return usage(); };
                    options.format = Format::Context(width);
                    break;
                }
                b'r' | b'c' | b'i' | b'x' | b'U' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else { return usage(); };
                    match flag {
                        b'r' => options.selection.revision = Some(value),
                        b'i' => options.selection.include = Some(value),
                        b'x' => options.selection.exclude = Some(value),
                        b'c' => {
                            let Ok(cutoff) = Date::get_cutoff(value) else { return usage(); };
                            options.selection.cutoff = Some(cutoff);
                        }
                        b'U' => {
                            let Some(width) = compare::decimal(value) else { return usage(); };
                            options.format = Format::Unified(width);
                        }
                        _ => unreachable!(),
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let files: Vec<_> = args.collect();
    if files.is_empty() { return usage(); }
    if matches!(options.format, Format::Context(_)) {
        time_locale::from_environment(start);
    }
    let ctype = compare::whitespace_locale(options.space);
    let timezone = start.environment_value(c"TZ").map_or(b"".as_slice(), |value| value.to_bytes());
    let mut storage = Vec::new();
    let zone = if options.format.has_header() { resolve_timezone(timezone, &mut storage) } else { None };
    pending::visit(layout, &files, |layout, file, _| {
        compare_file(start, layout, file, &options, ctype, zone.as_ref())
    })
}

fn compare_file(
    start: &Startup<'_>, layout: Layout<'_>, file: &[u8], options: &Options<'_>,
    ctype: Option<CaseMapping>, zone: Option<&TimeZone<'_>>,
) -> Result<(), Error> {
    let (path, working, module) = layout.paths(file)?;
    let (archive_stat, archive) = snapshot(&path)?;
    let (working_stat, bytes) = snapshot(&working)?;
    let revision = history::decode(&archive, &options.selection, module, history::Keywords::Raw, None)?;
    let difference = compare::files(&revision.text, &bytes, options.format, ctype)
        .map_err(|_| b"cannot compare SCCS revision and working file".as_slice())?;
    for part in [b"\n------- ".as_slice(), &working, b" -------\n"] {
        write_all(1, part).map_err(|_| b"cannot write SCCS differences".as_slice())?;
    }
    if matches!(difference, Difference::Same) && !options.identical { return Ok(()); }

    let write = |fd| {
        let mut output = BufferedOutput::new(fd);
        if matches!(difference, Difference::Same) {
            for part in [b"Files ".as_slice(), &path, b" and ", &working, b" are identical\n"] {
                output.append(part)?;
            }
        } else {
            difference.write(&mut output, options.format, zone,
                (&path, archive_stat.st_mtim), (&working, working_stat.st_mtim))?;
        }
        output.flush()
    };
    if options.paginate {
        paginate(start, write)
    } else {
        write(1).map_err(|_| b"cannot write SCCS differences".as_slice())
    }
}

fn paginate(start: &Startup<'_>, write: impl FnOnce(i32) -> Result<(), u32>) -> Result<(), Error> {
    let (input, output) = pipe().map_err(|_| b"cannot create SCCS diff pipe".as_slice())?;
    let child = match fork() {
        Ok(0) => {
            let _ = close(output);
            if input != 0 {
                if dup2(input, 0).is_err() { exit(126); }
                let _ = close(input);
            }
            let _ = execvp_iter(b"/bin/pr", None, [b"pr".as_slice()].into_iter(), start.environment());
            exit(127);
        }
        Ok(child) => child,
        Err(_) => {
            let _ = close(input);
            let _ = close(output);
            return Err(b"cannot start SCCS diff paginator");
        }
    };
    let _ = close(input);
    let result = write(output).and(close(output));
    loop {
        match waitpid(child, 0) {
            Ok((_, 0)) => return result.map_err(|_| b"cannot write SCCS differences".as_slice()),
            Ok(_) => return Err(b"SCCS diff paginator failed"),
            Err(EINTR) => (),
            Err(_) => return Err(b"cannot wait for SCCS diff paginator"),
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs diffs [-belstfh] [-r SID] [-c cutoff] [-i list] [-x list] [-C lines] file...");
    2
}
