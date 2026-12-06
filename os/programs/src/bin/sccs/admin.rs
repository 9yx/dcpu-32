//! Initialize an SCCS history through the guest POSIX filesystem.
use alloc::{format, vec::Vec};

use dcpu32_programs::{calendar::LocalTime, io::{diagnostic, input, number}, startup::Startup};
use dcpu32_user::{accounts::getpwuid, calendar::format, getuid, time::{clock_gettime, CLOCK_REALTIME}};

use super::{history::{initial_history, InitialDelta}, history_path, publish_file, read_file, split_path, Error, NAME};

#[derive(Default)]
struct Options<'a> {
    create: bool,
    binary: bool,
    source: Option<&'a [u8]>,
    description: Option<&'a [u8]>,
    comment: Option<&'a [u8]>,
    release: Option<u32>,
}

pub(super) fn run<'a>(start: &Startup<'a>, args: impl Iterator<Item = &'a [u8]>) -> i32 {
    let mut args = args.peekable();
    let mut options = Options::default();
    while let Some(option) = args.next_if(|argument| argument.starts_with(b"-") && argument.len() > 1) {
        if option == b"--" { break; }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'n' => options.create = true,
                b'b' => options.binary = true,
                b'i' => { options.source = Some(if rest.is_empty() { b"-" } else { rest }); break; }
                b't' if !rest.is_empty() => { options.description = Some(rest); break; }
                b'y' => { options.comment = Some(rest); break; }
                b'r' => {
                    let argument = if rest.is_empty() { args.next() } else { Some(rest) };
                    options.release = argument.and_then(release);
                    if options.release.is_none() { return usage(); }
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
                if let Err(message) = create.write(path) {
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
    diagnostic(NAME, b"", b"usage: sccs admin {-i[source] [-r release] | -n} [-b] [-tdescription] [-ycomment] history...");
    2
}

fn release(bytes: &[u8]) -> Option<u32> {
    if !bytes.iter().all(u8::is_ascii_digit) { return None; }
    core::str::from_utf8(bytes).ok()?.parse().ok().filter(|value| (1..=9999).contains(value))
}

struct Create {
    contents: Vec<u8>,
}

impl Create {
    fn prepare(start: &Startup<'_>, options: &Options<'_>) -> Result<Self, Error> {
        let source = options.source.map(|path| input(path, read_file)).transpose()
            .map_err(|_| b"cannot read initial source".as_slice())?.unwrap_or_default();
        let description = options.description.map(|path| input(path, read_file)).transpose()
            .map_err(|_| b"cannot read SCCS description".as_slice())?.unwrap_or_default();

        let now = clock_gettime(CLOCK_REALTIME).map_err(|_| b"cannot read guest clock".as_slice())?;
        let timezone = start.environment_value(c"TZ").map_or(b"".as_slice(), |value| value.to_bytes());
        let local = LocalTime::new(now.tv_sec, timezone).ok_or(b"invalid SCCS timestamp".as_slice())?;
        let mut timestamp = Vec::new();
        format::format(&mut |bytes: &[u8]| { timestamp.extend_from_slice(bytes); Ok(()) },
            b"%y/%m/%d %H:%M:%S", &local).map_err(|_| b"cannot format SCCS timestamp".as_slice())?;

        let uid = getuid().map_err(|_| b"cannot read user ID".as_slice())?;
        let mut account = [0; 1024];
        let name = getpwuid(uid, &mut account).ok().flatten().map(|user| user.name.to_bytes());
        let mut uid_bytes = [0; 20];
        let author = name.filter(|name| !name.is_empty() && !name.iter().any(u8::is_ascii_whitespace))
            .unwrap_or_else(|| number(u64::from(uid), &mut uid_bytes));
        let default_comment = || {
            let mut comment = b"date and time created ".to_vec();
            comment.extend_from_slice(&timestamp);
            comment.extend_from_slice(b" by ");
            comment.extend_from_slice(author);
            comment
        };
        let comment = options.comment.map_or_else(default_comment, <[u8]>::to_vec);
        let sid = format!("{}.1", options.release.unwrap_or(1));
        let contents = initial_history(InitialDelta {
            sid: sid.as_bytes(), timestamp: &timestamp, author, comment: &comment,
            description: &description, source: &source, binary: options.binary,
        })?;
        Ok(Self { contents })
    }

    fn write(&self, path: &[u8]) -> Result<(), Error> {
        let (_, name) = split_path(path);
        let module = name.strip_prefix(b"s.").unwrap_or(name);
        if module.is_empty() || matches!(module, b"." | b"..") { return Err(b"invalid history name"); }
        let path = history_path(path);
        publish_file(&path, &self.contents, None).map_err(|_| b"cannot create history without replacing an existing file".as_slice())
    }
}
