//! Initialize an SCCS history through the guest POSIX filesystem.
use alloc::{format, vec::Vec};

use dcpu32_programs::{io::{diagnostic, input}, startup::Startup};

use super::{edit, history::{self, initial_history, InitialDelta, MrPolicy}, mr, Layout, pending, publish_file, read_file, snapshot, Error, NAME};

#[derive(Default)]
struct Options<'a> {
    create: bool,
    binary: bool,
    branches: bool,
    joint: bool,
    source: Option<&'a [u8]>,
    description: Option<&'a [u8]>,
    comment: Option<&'a [u8]>,
    release: Option<u32>,
    policy: MrPolicy<'a>,
    requests: Option<&'a [u8]>,
}

pub(super) fn run<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    if let Some(mode) = args.next_if(|arg| matches!(*arg, b"-h" | b"-z")) {
        let literal = args.next_if_eq(&b"--".as_slice()).is_some();
        let paths: Vec<_> = args.collect();
        if paths.is_empty() || (!literal && paths.iter().any(|arg| arg.starts_with(b"-") && *arg != b"-")) {
            return usage();
        }
        return pending::visit(layout, &paths, |layout, path, _| validate(layout, path, mode == b"-z"));
    }
    let mut options = Options::default();
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => options.create = true,
                b'b' => options.binary = true,
                b'f' => {
                    let value = if rest.is_empty() { args.next() } else { Some(rest) };
                    match value {
                        Some(b"b") => options.branches = true,
                        Some(b"j") => options.joint = true,
                        Some([b'v', program @ ..]) => options.policy.validator = Some(program),
                        Some([b't', kind @ ..]) => options.policy.kind = kind,
                        _ => return usage(),
                    }
                    break;
                }
                b'i' => { options.source = Some(if rest.is_empty() { b"-" } else { rest }); break; }
                b't' if !rest.is_empty() => { options.description = Some(rest); break; }
                b'y' => { options.comment = Some(rest); break; }
                b'r' | b'm' => {
                    let argument = if rest.is_empty() { args.next() } else { Some(rest) };
                    if flag == b'm' {
                        if argument.is_none() { return usage(); }
                        options.requests = argument;
                    } else {
                        options.release = argument.and_then(release);
                        if options.release.is_none() { return usage(); }
                    }
                    break;
                }
                _ => return usage(),
            }
        }
    }
    let Some(first) = args.next() else { return usage(); };
    if (!options.create && options.source.is_none())
        || (options.source.is_none() && options.release.is_some())
        || (options.source.is_some() && args.peek().is_some())
    {
        return usage();
    }

    match Create::prepare(start, &options) {
        Ok(create) => {
            let mut failed = false;
            for path in core::iter::once(first).chain(args) {
                if let Err(message) = create.write(start, layout, &options, path) {
                    diagnostic(NAME, path, message);
                    failed = true;
                }
            }
            i32::from(failed)
        }
        Err(message) => {
            diagnostic(NAME, first, message);
            1
        }
    }
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs admin {-i[source] [-r release] | -n} [-b] [-f flag] [-m list] [-tdescription] [-ycomment] history... | sccs admin {-h|-z} history...");
    2
}

fn validate(layout: Layout<'_>, path: &[u8], repair: bool) -> Result<(), Error> {
    let (path, _, _) = layout.paths(path)?;
    if repair {
        edit::locked(&path, || {
            let (original, mut archive) = snapshot(&path)?;
            history::repair_checksum(&mut archive)?;
            publish_file(&path, &archive, Some(original), original.st_mode & 0o777)
        })
    } else {
        let (_, archive) = snapshot(&path)?;
        history::inspect(&archive)?;
        Ok(())
    }
}

fn release(bytes: &[u8]) -> Option<u32> {
    if !bytes.iter().all(u8::is_ascii_digit) { return None; }
    core::str::from_utf8(bytes).ok()?.parse().ok().filter(|value| (1..=9999).contains(value))
}

struct Create {
    source: Vec<u8>,
    description: Vec<u8>,
    timestamp: Vec<u8>,
    author: Vec<u8>,
    comment: Vec<u8>,
    sid: alloc::string::String,
}

impl Create {
    fn prepare(start: &Startup<'_>, options: &Options<'_>) -> Result<Self, Error> {
        let source = options.source.map(|path| input(path, read_file)).transpose()
            .map_err(|_| b"cannot read initial source".as_slice())?.unwrap_or_default();
        let description = options.description.map(|path| input(path, read_file)).transpose()
            .map_err(|_| b"cannot read SCCS description".as_slice())?.unwrap_or_default();

        let timestamp = edit::timestamp(start)?;
        let author = edit::identity()?;
        let default_comment = || {
            let mut comment = b"date and time created ".to_vec();
            comment.extend_from_slice(&timestamp);
            comment.extend_from_slice(b" by ");
            comment.extend_from_slice(&author);
            comment
        };
        let comment = options.comment.map_or_else(default_comment, <[u8]>::to_vec);
        let sid = format!("{}.1", options.release.unwrap_or(1));
        Ok(Self { source, description, timestamp, author, comment, sid })
    }

    fn write(&self, start: &Startup<'_>, layout: Layout<'_>, options: &Options<'_>, path: &[u8]) -> Result<(), Error> {
        let (history_path, working, _) = layout.paths(path)?;
        let requests = mr::validate(start, &working, options.policy, options.requests)?;
        let contents = initial_history(InitialDelta {
            sid: self.sid.as_bytes(), timestamp: &self.timestamp, author: &self.author, comment: &self.comment,
            description: &self.description, source: &self.source, binary: options.binary,
            branches: options.branches, joint: options.joint,
            policy: options.policy, requests: &requests,
        })?;
        publish_file(&history_path, &contents, None, 0o444).map_err(|_| b"cannot create history without replacing an existing file".as_slice())
    }
}
