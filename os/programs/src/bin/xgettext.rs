#![no_std]
#![no_main]

extern crate alloc;

#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "common/c_escape.rs"]
mod c_escape;
#[path = "common/po_string.rs"]
mod po_string;
#[path = "xgettext/source.rs"]
mod source;

use alloc::{collections::BTreeSet, vec::Vec};
use dcpu32_programs::{io::{diagnostic, input, number}, startup::Startup};
use dcpu32_user::{EINTR, ENOENT, ENOMEM, PATH_MAX, read, realpath_allow_missing, stat};
use source::{Keyword, Message};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"xgettext";
const HEADER: &[u8] = b"msgid \"\"\nmsgstr \"Plural-Forms: nplurals=2; plural=n != 1;\\n\"\n";

struct Options<'a> {
    all: bool,
    join: bool,
    references: bool,
    defaults: bool,
    domain: &'a [u8],
    directory: &'a [u8],
    exclude: Option<&'a [u8]>,
    keywords: Vec<Keyword<'a>>,
}

fn run(start: &Startup<'_>) -> i32 {
    let Some((options, paths)) = parse(start) else {
        diagnostic(NAME, b"", b"usage: xgettext [-jn] [-d domain] [-K keyword] [-p directory] file ...");
        diagnostic(NAME, b"", b"       xgettext -a [-n] [-d domain] [-p directory] [-x exclude-file] file ...");
        return 2;
    };
    match extract(options, paths) {
        Ok(()) => 0,
        Err((path, message)) => {
            diagnostic(NAME, &path, message);
            1
        }
    }
}

fn extract(options: Options<'_>, paths: Vec<&[u8]>) -> Result<(), (Vec<u8>, &'static [u8])> {
    let mut name = options.directory.to_vec();
    if !name.ends_with(b"/") {
        name.push(b'/');
    }
    name.extend_from_slice(options.domain);
    name.extend_from_slice(b".po");

    let mut resolved = [0; PATH_MAX];
    let path = realpath_allow_missing(&name, &mut resolved)
        .map_err(|_| (name.clone(), b"cannot resolve PO output".as_slice()))?;
    let mut seen = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    if let Some(exclude) = options.exclude {
        let data = load(if exclude == b"-" { b"./-" } else { exclude })
            .map_err(|_| (exclude.to_vec(), b"cannot read exclude file".as_slice()))?;
        collect_ids(&data, &mut excluded).map_err(|message| (exclude.to_vec(), message))?;
    }

    let mut output = if options.join {
        match load(path) {
            Ok(data) => {
                collect_ids(&data, &mut seen).map_err(|message| (name.clone(), message))?;
                data
            }
            Err(ENOENT) => Vec::new(),
            Err(_) => return Err((name, b"cannot read existing PO output")),
        }
    } else {
        Vec::new()
    };
    if output.is_empty() {
        output.extend_from_slice(HEADER);
    } else if !output.ends_with(b"\n") {
        output.push(b'\n');
    }

    for source_path in paths {
        let data = load(source_path)
            .map_err(|_| (source_path.to_vec(), b"cannot read C input".as_slice()))?;
        source::extract(&data, &options.keywords, options.all, |message| {
            if !excluded.contains(&message.singular) {
                let duplicate = message.singular.is_empty() || !seen.insert(message.singular.clone());
                write_message(&mut output, &options, source_path, message, duplicate);
            }
        }).map_err(|message| (source_path.to_vec(), message))?;
    }

    let mode = stat(path).ok().map(|metadata| metadata.st_mode & 0o777);
    atomic_file::publish(path, mode, &output, b".xgettext.XXXXXX")
        .map_err(|_| (name, b"cannot publish PO output".as_slice()))
}

fn parse<'a>(start: &Startup<'a>) -> Option<(Options<'a>, Vec<&'a [u8]>)> {
    let mut options = Options {
        all: false, join: false, references: false, defaults: true,
        domain: b"messages", directory: b".", exclude: None, keywords: Vec::new(),
    };
    let mut args = start.operands().peekable();
    while let Some(word) = args.next_if(|word| word.len() > 1 && word[0] == b'-') {
        if word == b"--" { break; }
        let mut flags = &word[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'a' => options.all = true,
                b'j' => options.join = true,
                b'n' => options.references = true,
                b'd' | b'p' | b'x' | b'K' => {
                    let value = if rest.is_empty() { args.next()? } else { rest };
                    match flag {
                        b'd' if !value.is_empty() && !value.contains(&b'/') && !value.contains(&b'\n') => {
                            options.domain = value;
                        }
                        b'p' if !value.is_empty() => options.directory = value,
                        b'x' if !value.is_empty() => options.exclude = Some(value),
                        b'K' if value.is_empty() => options.defaults = false,
                        b'K' => options.keywords.push(keyword(value)?),
                        _ => return None,
                    }
                    break;
                }
                _ => return None,
            }
        }
    }
    let paths = args.collect::<Vec<_>>();
    if paths.is_empty() || (!options.all && options.exclude.is_some())
        || (options.all && (options.join || !options.defaults || !options.keywords.is_empty()))
    {
        return None;
    }
    if options.defaults {
        for (names, singular, plural) in [
            (b"gettext gettext_l".as_slice(), 1, None),
            (b"ngettext ngettext_l".as_slice(), 1, Some(2)),
            (b"dgettext dgettext_l dcgettext dcgettext_l".as_slice(), 2, None),
            (b"dngettext dngettext_l dcngettext dcngettext_l".as_slice(), 2, Some(3)),
        ] {
            for name in names.split(|&byte| byte == b' ') {
                if !options.keywords.iter().any(|keyword| {
                    keyword.name == name && keyword.singular == singular && keyword.plural == plural
                }) {
                    options.keywords.push(Keyword { name, singular, plural });
                }
            }
        }
    }
    Some((options, paths))
}

fn keyword(spec: &[u8]) -> Option<Keyword<'_>> {
    let mut parts = spec.splitn(2, |&byte| byte == b':');
    let name = parts.next().filter(|name| source::identifier(name))?;
    let mut args = parts.next().into_iter().flat_map(|args| args.split(|&byte| byte == b','));
    let index = |arg: &[u8]| {
        if !arg.iter().all(u8::is_ascii_digit) { return None; }
        core::str::from_utf8(arg).ok()?.parse::<usize>().ok().filter(|&value| value != 0)
    };
    let singular = match args.next() { Some(arg) => index(arg)?, None => 1 };
    let plural = match args.next() { Some(arg) => Some(index(arg)?), None => None };
    (args.next().is_none() && plural != Some(singular)).then_some(Keyword { name, singular, plural })
}

fn load(path: &[u8]) -> Result<Vec<u8>, u32> {
    input(path, |fd| {
        let mut data = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            match read(fd, &mut buffer) {
                Ok(0) => return Ok(data),
                Ok(count) => {
                    data.try_reserve(count).map_err(|_| ENOMEM)?;
                    data.extend_from_slice(&buffer[..count]);
                }
                Err(EINTR) => {}
                Err(error) => return Err(error),
            }
        }
    })
}

fn collect_ids(data: &[u8], ids: &mut BTreeSet<Vec<u8>>) -> Result<(), &'static [u8]> {
    let mut id = None::<Vec<u8>>;
    for line in data.split(|&byte| byte == b'\n').map(<[u8]>::trim_ascii) {
        if let Some(value) = id.as_mut().filter(|_| line.starts_with(b"\"")) {
            po_string::quoted(line, value)?;
            continue;
        }
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        if let Some(value) = id.take() {
            ids.insert(value);
        }
        if let Some(rest) = line.strip_prefix(b"msgid").filter(|rest| rest.first().is_some_and(u8::is_ascii_whitespace)) {
            let mut value = Vec::new();
            po_string::quoted(rest.trim_ascii_start(), &mut value)?;
            id = Some(value);
        }
    }
    if let Some(value) = id {
        ids.insert(value);
    }
    Ok(())
}

fn write_message(output: &mut Vec<u8>, options: &Options<'_>, path: &[u8], message: Message, duplicate: bool) {
    output.push(b'\n');
    if options.references {
        output.extend_from_slice(b"#: ");
        for &byte in path {
            if byte == b'\n' {
                output.extend_from_slice(b"\\n");
            } else {
                output.push(byte);
            }
        }
        output.push(b':');
        output.extend_from_slice(number(message.line as u64, &mut [0; 20]));
        output.push(b'\n');
    }
    write_field(output, duplicate, b"msgid", &message.singular);
    if let Some(plural) = message.plural {
        write_field(output, duplicate, b"msgid_plural", &plural);
        write_field(output, duplicate, b"msgstr[0]", b"");
        write_field(output, duplicate, b"msgstr[1]", b"");
    } else {
        write_field(output, duplicate, b"msgstr", b"");
    }
}

fn write_field(output: &mut Vec<u8>, duplicate: bool, directive: &[u8], value: &[u8]) {
    if duplicate {
        output.extend_from_slice(b"#~ ");
    }
    output.extend_from_slice(directive);
    output.extend_from_slice(b" \"");
    for &byte in value {
        match byte {
            b'\n' => output.extend_from_slice(b"\\n"),
            b'\t' => output.extend_from_slice(b"\\t"),
            b'\r' => output.extend_from_slice(b"\\r"),
            b'\\' | b'"' => output.extend_from_slice(&[b'\\', byte]),
            1..=31 | 127 => output.extend_from_slice(&[b'\\', b'0' + (byte >> 6), b'0' + ((byte >> 3) & 7), b'0' + (byte & 7)]),
            _ => output.push(byte),
        }
    }
    output.extend_from_slice(b"\"\n");
}
