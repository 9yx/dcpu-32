//! Initialize an SCCS history through the guest POSIX filesystem.
use alloc::{format, vec::Vec};
use core::iter::Peekable;

use dcpu32_programs::{io::{diagnostic, input, write_all}, startup::Startup};

use dcpu32_user::{ENOENT, PATH_MAX, link, lstat, realpath, stat::Stat, unlink};

use super::{edit, history::{self, initial_history, InitialDelta, MrPolicy, metadata::Changes}, mr, Layout, joined, pending, publish_file, read_file, same_file, snapshot, split_path, Error, NAME};

#[derive(Default)]
struct Options<'a> {
    create: bool,
    binary: bool,
    source: Option<&'a [u8]>,
    description: Option<&'a [u8]>,
    comment: Option<&'a [u8]>,
    initial_sid: Option<(u32, u32)>,
    metadata: Changes<'a>,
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
    let Some(options) = parse(&mut args) else { return usage(); };
    if !options.create && options.source.is_none() {
        let paths: Vec<_> = args.collect();
        if paths.is_empty() || options.initial_sid.is_some() || options.requests.is_some()
            || options.comment.is_some() || options.binary
        {
            return usage();
        }
        let description = match options.read_description() {
            Ok(description) => description,
            Err(message) => { diagnostic(NAME, b"", message); return 1; }
        };
        return pending::visit(layout, &paths, |layout, path, _| {
            modify(layout, path, &options.metadata, description.as_deref())
        });
    }
    let operands: Vec<_> = args.collect();
    if operands.is_empty() || (options.source.is_none() && options.initial_sid.is_some()) {
        return usage();
    }
    let names;
    let paths = if operands == [b"-".as_slice()] {
        if options.source == Some(b"-") { return usage(); }
        names = match input(b"-", read_file) {
            Ok(names) => names,
            Err(_) => {
                diagnostic(NAME, b"-", b"cannot read new SCCS history names");
                return 1;
            }
        };
        names.split(|&byte| byte == b'\n').filter(|path| {
            let name = split_path(path).1;
            name.starts_with(b"s.") && name.len() > 2
        }).collect()
    } else {
        operands
    };
    let Some(&first) = paths.first() else { return 0; };
    if options.source.is_some() && paths.len() > 1 { return usage(); }

    match Create::prepare(start, &options) {
        Ok(create) => {
            let mut failed = false;
            for path in paths {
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

pub(super) fn create<'a>(start: &Startup<'a>, layout: Layout<'_>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    if args.peek().is_some_and(|arg| matches!(*arg, b"-h" | b"-z")) {
        return run(start, layout, args);
    }
    let Some(options) = parse(&mut args) else { return create_usage(); };
    let Some(first) = args.next() else { return create_usage(); };
    if options.source.is_some() && args.peek().is_some() { return create_usage(); }
    let create = match Create::prepare(start, &options) {
        Ok(create) => create,
        Err(message) => { diagnostic(NAME, first, message); return 1; }
    };
    let mut failed = false;
    for path in core::iter::once(first).chain(args) {
        if let Err(message) = create.install(start, layout, &options, path) {
            diagnostic(NAME, path, message);
            failed = true;
        }
    }
    i32::from(failed)
}

fn create_usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs create [-b] [-f flag] [-i[source]] [-m list] [-r SID] [-tdescription] [-ycomment] file...");
    2
}

fn parse<'a>(args: &mut Peekable<impl Iterator<Item = &'a [u8]>>) -> Option<Options<'a>> {
    let mut options = Options::default();
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => options.create = true,
                b'b' => options.binary = true,
                b'a' | b'e' | b'd' | b'f' => {
                    let argument = if rest.is_empty() { args.next()? } else { rest };
                    match flag {
                        b'a' | b'e' => {
                            let name = argument.strip_prefix(b"!").unwrap_or(argument);
                            if name.is_empty() || argument.iter().any(|byte| {
                                byte.is_ascii_whitespace() || byte.is_ascii_control()
                            }) { return None; }
                            let users = if flag == b'a' { &mut options.metadata.add_users }
                                else { &mut options.metadata.remove_users };
                            users.push(argument);
                        }
                        _ => options.metadata.flag(argument, flag == b'd')?,
                    }
                    break;
                }
                b'i' => { options.source = Some(if rest.is_empty() { b"-" } else { rest }); break; }
                b't' => { options.description = Some(rest); break; }
                b'y' => { options.comment = Some(rest); break; }
                b'r' | b'm' => {
                    let argument = if rest.is_empty() { args.next() } else { Some(rest) };
                    if flag == b'm' {
                        if argument.is_none() { return None; }
                        options.requests = argument;
                    } else {
                        options.initial_sid = argument.and_then(history::initial_trunk_sid);
                        if options.initial_sid.is_none() { return None; }
                    }
                    break;
                }
                _ => return None,
            }
        }
    }
    Some(options)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: sccs admin [-i[source] [-r SID] | -n] [-a login] [-e login] [-f flag] [-d flag] [-t[description]] history... | sccs admin {-h|-z} history...");
    2
}

fn modify(layout: Layout<'_>, path: &[u8], changes: &Changes<'_>, description: Option<&[u8]>) -> Result<(), Error> {
    if changes.is_empty() && description.is_none() { return validate(layout, path, false); }
    let (path, _, _) = layout.paths(path)?;
    edit::locked(&path, || {
        let (original, archive) = snapshot(&path)?;
        let updated = changes.apply(&archive, description)?;
        if updated == archive { return Ok(()); }
        publish_file(&path, &updated, Some(original), original.st_mode & 0o777)
    })
}

impl Options<'_> {
    fn read_description(&self) -> Result<Option<Vec<u8>>, Error> {
        self.description.map(|path| {
            if path.is_empty() { return Ok(Vec::new()); }
            input(path, read_file).map_err(|_| b"cannot read SCCS description".as_slice())
        }).transpose()
    }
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
        let description = options.read_description()?.unwrap_or_default();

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
        let (release, level) = options.initial_sid.unwrap_or((1, 1));
        let sid = format!("{release}.{level}");
        Ok(Self { source, description, timestamp, author, comment, sid })
    }

    fn write(&self, start: &Startup<'_>, layout: Layout<'_>, options: &Options<'_>, path: &[u8]) -> Result<(), Error> {
        let (history_path, working, _) = layout.paths(path)?;
        edit::locked(&history_path, || {
            match lstat(&history_path) {
                Err(ENOENT) => (),
                Err(_) => return Err(b"cannot check new SCCS history path"),
                Ok(_) => return Err(b"cannot create history without replacing an existing file"),
            }
            if options.source.is_some() {
                history::check_identification(&self.source, options.metadata.value(b'i'))?;
            }
            let contents = self.archive(start, options, &working, &self.source)?;
            publish_file(&history_path, &contents, None, 0o444)
                .map_err(|_| b"cannot create history without replacing an existing file".as_slice())
        })
    }

    fn archive(
        &self, start: &Startup<'_>, options: &Options<'_>, working: &[u8], source: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let policy = MrPolicy {
            validator: options.metadata.value(b'v'), kind: options.metadata.value(b't').unwrap_or_default(),
        };
        let requests = mr::validate(start, working, policy, options.requests)?;
        let archive = initial_history(InitialDelta {
            sid: self.sid.as_bytes(), timestamp: &self.timestamp, author: &self.author, comment: &self.comment,
            description: &self.description, source, binary: options.binary,
            requests: &requests,
        })?;
        if options.metadata.is_empty() { Ok(archive) } else { options.metadata.apply(&archive, None) }
    }

    fn install(&self, start: &Startup<'_>, layout: Layout<'_>, options: &Options<'_>, path: &[u8]) -> Result<(), Error> {
        let (history_path, working, module) = layout.paths(path)?;
        let (_, operand_name) = split_path(path);
        let source_path = if operand_name.starts_with(b"s.") { &working } else { path };
        edit::locked(&history_path, || {
            let (original, working_bytes) = snapshot(source_path)?;
            let in_place = same_path(source_path, &working)?;
            let source = if options.source.is_some() { &self.source } else { &working_bytes };
            history::check_identification(source, options.metadata.value(b'i'))?;
            let archive = self.archive(start, options, &working, source)?;
            let absolute = edit::keyword_path(&history_path)?;
            let keyword_context = history::keywords::Context {
                name: split_path(&history_path).1, path: &absolute, now: Some(edit::keyword_time(start, None)?),
            };
            let revision = history::decode(
                &archive, &history::Selection::default(), module, history::Keywords::Expand(&keyword_context), None,
            )?;

            let (parent, name) = split_path(source_path);
            let mut backup = joined(parent, b",");
            backup.extend_from_slice(name);
            if !same_file(source_path, original) { return Err(b"SCCS source changed before backup"); }
            link(source_path, &backup).map_err(|_| b"cannot save original without replacing an existing backup".as_slice())?;
            let saved = lstat(&backup).map_err(|_| b"cannot verify saved SCCS source".as_slice())?;
            if !same_source(original, saved) || !same_file(source_path, saved) {
                return Err(b"SCCS source changed while saving original");
            }
            if publish_file(&history_path, &archive, None, 0o444).is_err() {
                undo_backup(source_path, &backup, saved)?;
                return Err(b"cannot create history without replacing an existing file");
            }
            let published = publish_file(&working, &revision.text, in_place.then_some(saved), 0o444);
            if let Err(message) = published {
                rollback_publication(&history_path, &archive)?;
                undo_backup(source_path, &backup, saved)?;
                return Err(message);
            }
            if !in_place && (!same_file(source_path, saved) || unlink(source_path).is_err()) {
                rollback_publication(&working, &revision.text)?;
                rollback_publication(&history_path, &archive)?;
                undo_backup(source_path, &backup, saved)?;
                return Err(b"cannot remove original after saving SCCS backup");
            }
            let lines = revision.text.split_inclusive(|&byte| byte == b'\n').count();
            write_all(1, revision.id)
                .and_then(|()| write_all(1, format!("\n{lines} lines\n").as_bytes()))
                .map_err(|_| b"cannot report created SCCS revision".as_slice())
        })
    }
}

fn same_path(source: &[u8], working: &[u8]) -> Result<bool, Error> {
    if source == working { return Ok(true); }
    match lstat(working) {
        Err(ENOENT) => return Ok(false),
        Err(_) => return Err(b"cannot check SCCS working file"),
        Ok(_) => (),
    }
    let mut source_buffer = [0; PATH_MAX];
    let mut working_buffer = [0; PATH_MAX];
    let source = realpath(source, &mut source_buffer).map_err(|_| b"cannot resolve SCCS source".as_slice())?;
    let working = realpath(working, &mut working_buffer).map_err(|_| b"cannot resolve SCCS working file".as_slice())?;
    if source == working { Ok(true) } else { Err(b"SCCS working file already exists") }
}

fn same_source(before: Stat, after: Stat) -> bool {
    // Creating the backup hard link changes link count and ctime.
    (before.st_dev, before.st_ino, before.st_mode, before.st_size, before.st_mtim)
        == (after.st_dev, after.st_ino, after.st_mode, after.st_size, after.st_mtim)
}

fn undo_backup(working: &[u8], backup: &[u8], saved: Stat) -> Result<(), Error> {
    if !same_file(working, saved) || !same_file(backup, saved) {
        return Err(b"SCCS source changed; original backup retained");
    }
    unlink(backup).map_err(|_| b"cannot remove temporary SCCS backup".as_slice())
}

fn rollback_publication(path: &[u8], published: &[u8]) -> Result<(), Error> {
    let (info, actual) = snapshot(path).map_err(|_| b"cannot verify new SCCS file for rollback".as_slice())?;
    if actual != published || !same_file(path, info) { return Err(b"SCCS file changed before rollback"); }
    unlink(path).map_err(|_| b"cannot roll back newly created SCCS file".as_slice())
}
