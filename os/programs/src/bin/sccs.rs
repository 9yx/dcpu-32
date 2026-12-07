#![no_std]
#![no_main]

extern crate alloc;

#[path = "sccs/admin.rs"]
mod admin;
#[path = "common/what.rs"]
mod what;
#[path = "diff/changes.rs"]
mod changes;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "diff/compare.rs"]
mod compare;
#[path = "sccs/diffs.rs"]
mod diffs;
#[path = "diff/render.rs"]
#[allow(dead_code)]
mod render;
#[path = "common/time_locale.rs"]
mod time_locale;
#[path = "sccs/delta.rs"]
mod delta;
#[path = "sccs/edit.rs"]
mod edit;
#[path = "sccs/prs.rs"]
mod prs;
#[path = "sccs/rmdel.rs"]
mod rmdel;
#[path = "sccs/checkpoint.rs"]
mod checkpoint;
#[path = "sccs/clean.rs"]
mod clean;
#[path = "sccs/status.rs"]
mod status;
#[path = "sccs/pending.rs"]
mod pending;
#[path = "sccs/layout.rs"]
mod layout;
#[path = "sccs/val.rs"]
mod val;
#[path = "sccs/mr.rs"]
mod mr;
#[path = "sccs/interrupt.rs"]
mod interrupt;
#[path = "sccs/history.rs"]
mod history;
#[path = "common/uu.rs"]
#[allow(dead_code)]
mod uu;

use alloc::vec::Vec;
use layout::Layout;
use dcpu32_programs::{io::{diagnostic, input, number, write_all}, startup::Startup};
use dcpu32_user::{ENOENT, NGROUPS_MAX, close, fchmod, getgid, getgroups, getresgid, getresuid, link, lstat, read, rename, setresgid, setresuid, unlink};
use dcpu32_user::{stat::{S_IFMT, S_IFREG, Stat}, temporary::mkstemp};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"sccs";
type Error = &'static [u8];

#[derive(Default)]
struct Options<'a> {
    stdout: bool,
    quiet: bool,
    raw: bool,
    edit: bool,
    branch: bool,
    no_output: bool,
    list_stdout: bool,
    selection: history::Selection<'a>,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let (_, name) = split_path(start.name().unwrap_or_default());
    if matches!(name, b"admin" | b"delta" | b"get" | b"prs" | b"rmdel" | b"sact" | b"unget" | b"val") {
        if !select_credentials(name, false) { return 1; }
        return execute(start, Layout::DEFAULT, name, args);
    }

    let mut explicit_root = None;
    let mut directory = None;
    let mut real_user = false;
    while let Some(arg) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if arg == b"--" { break; }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            let value = match flag {
                b'r' => { real_user = true; continue; }
                b'd' => &mut explicit_root,
                b'p' => &mut directory,
                _ => return front_usage(),
            };
            *value = if rest.is_empty() { args.next() } else { Some(rest) };
            if value.is_none() { return front_usage(); }
            break;
        }
    }
    let Some(command) = args.next() else { return front_usage(); };
    if !select_credentials(command, real_user) { return 1; }
    if command == b"what" { return what::run(args); }
    let project;
    let root = if let Some(root) = explicit_root {
        root
    } else {
        let value = start.environment_value(c"PROJECTDIR").map_or(b"".as_slice(), |value| value.to_bytes());
        project = match layout::project_root(value) {
            Ok(project) => project,
            Err(message) => { diagnostic(NAME, value, message); return 1; }
        };
        &project
    };
    let layout = Layout {
        root,
        directory: directory.unwrap_or(Layout::DEFAULT.directory),
        configured: !root.is_empty() || directory.is_some(),
    };
    execute(start, layout, command, args)
}

fn execute<'a>(
    start: &Startup<'a>, layout: Layout<'_>, command: &[u8], args: impl Iterator<Item = &'a [u8]>,
) -> i32 {
    match command {
        b"get" | b"edit" => run_get(start, layout, args, command == b"edit"),
        b"admin" => admin::run(start, layout, args),
        b"diffs" => diffs::run(start, layout, args),
        b"create" => admin::create(start, layout, args),
        b"delget" | b"deledit" => checkpoint::run(start, layout, args, command == b"deledit"),
        b"delta" => delta::run(start, layout, args),
        b"prs" | b"print" => prs::run(start, layout, args),
        b"info" => status::run(layout, status::Mode::Info, args),
        b"tell" => status::run(layout, status::Mode::Tell, args),
        b"clean" => clean::run(start, layout, args),
        b"check" => status::run(layout, status::Mode::Check, args),
        b"rmdel" | b"fix" => rmdel::run(start, layout, args, command == b"fix"),
        b"sact" => pending::sact(layout, args),
        b"unedit" => pending::unedit(start, layout, args),
        b"unget" => pending::unget(layout, args),
        b"val" => val::run(layout, args),
        _ => front_usage(),
    }
}

fn front_usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs [-r] [-d root] [-p directory] {admin|check|clean|create|deledit|delget|delta|diffs|edit|fix|get|info|print|prs|rmdel|sact|tell|unedit|unget|val|what} ...");
    2
}

fn select_credentials(command: &[u8], real_user: bool) -> bool {
    if (real_user || matches!(command, b"admin" | b"check" | b"clean" | b"create" | b"diffs" | b"fix" | b"info" | b"rmdel" | b"tell")) && drop_effective_credentials().is_err() {
        diagnostic(NAME, b"", b"cannot switch to real user and group IDs");
        return false;
    }
    true
}

fn drop_effective_credentials() -> Result<(), u32> {
    let [group, effective, saved] = getresgid()?;
    if group != effective || group != saved { setresgid(group, group, group)?; }
    let [user, effective, saved] = getresuid()?;
    if user != effective || user != saved { setresuid(user, user, user)?; }
    Ok(())
}

fn run_get<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>, edit: bool) -> i32 {
    let mut args = args.peekable();
    let mut options = Options { edit, ..Options::default() };
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'p' => options.stdout = true,
                b's' => options.quiet = true,
                b'k' => options.raw = true,
                b'e' => options.edit = true,
                b'b' => options.branch = true,
                b'g' => options.no_output = true,
                b'm' => options.selection.prefix_sid = true,
                b'n' => options.selection.prefix_module = true,
                b'l' => options.selection.summary = true,
                b'L' => { options.selection.summary = true; options.list_stdout = true; }
                b't' => options.selection.top = true,
                b'r' | b'i' | b'x' | b'c' => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    let selection = &mut options.selection;
                    match flag {
                        b'i' => selection.include = Some(value),
                        b'x' => selection.exclude = Some(value),
                        b'c' => {
                            let Ok(cutoff) = history::report::Date::get_cutoff(value) else { return usage(); };
                            selection.cutoff = Some(cutoff);
                        }
                        _ => selection.revision = Some(value),
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let paths: Vec<_> = args.collect();
    if paths.is_empty() { return usage(); }
    if options.no_output {
        options.selection.prefix_sid = false;
        options.selection.prefix_module = false;
    }
    pending::visit(layout, &paths, |layout, path, heading| {
        get(start, layout, path, &options, heading)
    })
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs get [-begkLlmnpst] [-c cutoff] [-r sid] [-i list] [-x list] file...");
    2
}

fn get(start: &Startup<'_>, layout: Layout<'_>, path: &[u8], options: &Options<'_>, heading: bool) -> Result<(), Error> {
    let (history_path, working_path, module) = layout.paths(path)?;
    retrieve(start, &history_path, &working_path, module, options, heading.then_some(path))
}

fn retrieve(
    start: &Startup<'_>, history_path: &[u8], working_path: &[u8], module: &[u8], options: &Options<'_>,
    heading: Option<&[u8]>,
) -> Result<(), Error> {
    let retrieve = |context: Option<&history::Edit<'_>>, pending: Option<(&[u8], Option<Stat>, &[u8])>| {
        let archive = input(&history_path, read_file).map_err(|_| b"cannot read SCCS history".as_slice())?;
        let absolute;
        let keyword_context;
        let keywords = if options.raw || options.edit || options.no_output {
            history::Keywords::Raw
        } else {
            absolute = edit::keyword_path(history_path)?;
            keyword_context = history::keywords::Context {
                name: split_path(history_path).1, path: &absolute, now: Some(edit::keyword_time(start, None)?),
            };
            history::Keywords::RequireWhenConfigured(&keyword_context)
        };
        let selection = history::Selection { report_lists: !options.quiet, ..options.selection };
        let revision = history::decode(&archive, &selection, module, keywords, context)?;
        let output = || {
            if let Some(summary) = &revision.summary {
                if options.list_stdout {
                    write_all(1, summary).map_err(|_| b"cannot write SCCS delta summary".as_slice())?;
                } else {
                    let (directory, _) = split_path(working_path);
                    let mut list_file = joined(directory, b"l.");
                    list_file.extend_from_slice(module);
                    publish_file(&list_file, summary, working_file(&list_file)?, 0o444)?;
                }
            }
            if options.no_output {
                Ok(())
            } else if options.stdout {
                write_all(1, &revision.text).map_err(|_| b"cannot write revision to stdout".as_slice())
            } else {
                let original = working_file(&working_path)?;
                let mode = if options.raw || options.edit { 0o644 } else { 0o444 };
                publish_file(&working_path, &revision.text, original, mode)
            }
        };
        if let (Some(edit), Some((path, original, bytes))) = (context, pending) {
            edit::reserve(path, original, bytes, &revision, &options.selection, edit.person, &edit::timestamp(start)?, output)?;
        } else {
            output()?;
        }
        if !options.quiet {
            let fd = if options.stdout || options.list_stdout { 2 } else { 1 };
            report_get(fd, heading, &revision, options.no_output)?;
        }
        Ok(())
    };
    if options.edit {
        let author = edit::identity()?;
        let mut groups = [0; NGROUPS_MAX + 1];
        let count = getgroups(&mut groups[..NGROUPS_MAX]).map_err(|_| b"cannot read group IDs".as_slice())?;
        groups[count] = getgid().map_err(|_| b"cannot read group ID".as_slice())?;
        edit::locked(&history_path, || {
            let path = edit::auxiliary(history_path, b"p.")?;
            let (original, bytes) = pending::snapshot_if_present(&path)?;
            let reservations = pending::records(&bytes).map(|record| record.map(|record| (record.base, record.next)))
                .collect::<Result<Vec<_>, _>>()?;
            let context = history::Edit { person: &author, groups: &groups[..=count], branch: options.branch, reserved: &reservations };
            retrieve(Some(&context), Some((&path, original, &bytes)))
        })
    } else {
        retrieve(None, None)
    }
}

fn report_get(fd: i32, heading: Option<&[u8]>, revision: &history::Revision<'_>, no_output: bool) -> Result<(), Error> {
    let write = |bytes| write_all(fd, bytes).map_err(|_| b"cannot write SCCS retrieval report".as_slice());
    if let Some(path) = heading {
        write(b"\n")?;
        write(path)?;
        write(b":\n")?;
    }
    write(&revision.selection_report)?;
    write(revision.id)?;
    write(b"\n")?;
    if let Some(next) = &revision.next {
        write(b"new delta ")?;
        write(next)?;
        write(b"\n")?;
    }
    if !no_output {
        let lines = revision.text.split_inclusive(|&byte| byte == b'\n').count();
        let mut digits = [0; 20];
        write(number(lines as u64, &mut digits))?;
        write(b" lines\n")?;
    }
    Ok(())
}

fn read_file(fd: i32) -> Result<Vec<u8>, u32> {
    let mut bytes = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        match read(fd, &mut buffer) {
            Ok(0) => return Ok(bytes),
            Ok(count) => {
                bytes.try_reserve(count).map_err(|_| dcpu32_user::ENOMEM)?;
                bytes.extend_from_slice(&buffer[..count]);
            }
            Err(dcpu32_user::EINTR) => (),
            Err(error) => return Err(error),
        }
    }
}

fn working_file(path: &[u8]) -> Result<Option<Stat>, Error> {
    match lstat(path) {
        Ok(info) if info.st_mode & S_IFMT == S_IFREG && info.st_mode & 0o222 == 0 => Ok(Some(info)),
        Ok(_) => Err(b"refusing to replace a writable or non-regular file"),
        Err(ENOENT) => Ok(None),
        Err(_) => Err(b"cannot stat working file"),
    }
}

fn publish_file(path: &[u8], text: &[u8], original: Option<Stat>, mode: u32) -> Result<(), Error> {
    let (parent, _) = split_path(path);
    let mut temporary = joined(parent, b".sccs-XXXXXX");
    let fd = mkstemp(&mut temporary).map_err(|_| b"cannot create working file".as_slice())?;
    let prepared = write_all(fd, text).and_then(|()| fchmod(fd, mode));
    let closed = close(fd);
    let result = prepared.and(closed).map_err(|_| b"cannot prepare working file".as_slice()).and_then(|()| {
        if let Some(before) = original {
            if !same_file(path, before) { return Err(b"file changed before SCCS publication"); }
            rename(&temporary, path).map_err(|_| b"cannot replace working file".as_slice())
        } else {
            link(&temporary, path).map_err(|_| b"cannot install working file".as_slice())
        }
    });
    let _ = unlink(&temporary);
    result
}

fn same_file(path: &[u8], before: Stat) -> bool {
    lstat(path).is_ok_and(|after| {
        (before.st_dev, before.st_ino, before.st_mode, before.st_size, before.st_mtim, before.st_ctim)
            == (after.st_dev, after.st_ino, after.st_mode, after.st_size, after.st_mtim, after.st_ctim)
    })
}

fn snapshot(path: &[u8]) -> Result<(Stat, Vec<u8>), Error> {
    let info = lstat(path).map_err(|_| b"cannot stat SCCS file".as_slice())?;
    if info.st_mode & S_IFMT != S_IFREG { return Err(b"SCCS operation requires regular files"); }
    let bytes = input(path, read_file).map_err(|_| b"cannot read SCCS file".as_slice())?;
    if !same_file(path, info) { return Err(b"SCCS file changed while reading"); }
    Ok((info, bytes))
}

fn split_path(path: &[u8]) -> (&[u8], &[u8]) {
    path.split_at(path.iter().rposition(|&byte| byte == b'/').map_or(0, |index| index + 1))
}

fn joined(parent: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = parent.to_vec();
    path.extend_from_slice(name);
    path
}
