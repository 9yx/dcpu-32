#![no_std]
#![no_main]

extern crate alloc;

#[cfg(target_arch = "dcpu32")]
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;

use alloc::vec::Vec;
use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    EINVAL, EINTR, EPIPE, close, isatty, pipe, waitpid,
    regex::{MatchOptions, Regex, Syntax},
    signal::{SIGPIPE, SigAction, sigaction},
    spawn::{FileActions, posix_spawn},
};
#[cfg(target_arch = "dcpu32")]
use lines::LineReader;

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"man";
#[cfg(target_arch = "dcpu32")]
const CATALOG: &[u8] = b"/usr/share/man/commands.tsv";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut keywords = false;
    while let Some(option) = args.next_if(|arg| arg.len() > 1 && arg[0] == b'-') {
        match option {
            b"--" => break,
            flags if flags[1..].iter().all(|&flag| flag == b'k') => keywords = true,
            _ => {
                diagnostic(NAME, option, b"unknown option");
                return 1;
            }
        }
    }
    let names: Vec<_> = args.collect();
    if names.is_empty() {
        diagnostic(NAME, b"", b"usage: man [-k] name...");
        return 1;
    }
    let result = if keywords {
        search(&names)
    } else if isatty(1) == Ok(true) {
        paged(start, &names)
    } else {
        pages(&names, 1)
    };
    match result {
        Ok(success) => i32::from(!success),
        Err(errno) => {
            diagnostic(NAME, number(u64::from(errno), &mut [0; 20]), b"manual lookup failed");
            1
        }
    }
}

fn records(mut visit: impl FnMut([&[u8]; 4]) -> Result<bool, u32>) -> Result<bool, u32> {
    #[cfg(target_arch = "dcpu32")]
    return dcpu32_programs::io::input(CATALOG, |fd| {
        let mut reader = LineReader::new();
        while let Some(line) = reader.next(fd)? {
            if visit(parse_record(line)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    });
    #[cfg(target_arch = "aarch64")]
    {
        let catalog = include_bytes!("../../../rootfs/usr/share/man/commands.tsv");
        for line in catalog.split(|&byte| byte == b'\n').filter(|line| !line.is_empty()) {
            if visit(parse_record(line)?)? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

fn parse_record(line: &[u8]) -> Result<[&[u8]; 4], u32> {
    let mut fields = line.splitn(4, |&byte| byte == b'\t');
    let record = [
        fields.next().ok_or(EINVAL)?,
        fields.next().ok_or(EINVAL)?,
        fields.next().ok_or(EINVAL)?,
        fields.next().ok_or(EINVAL)?,
    ];
    Ok(record)
}

fn pages(names: &[&[u8]], fd: i32) -> Result<bool, u32> {
    let mut success = true;
    for wanted in names {
        let found = records(|[name, summary, synopsis, details]| {
            if name != *wanted {
                return Ok(false);
            }
            for part in [name, b" - ", summary, b"\n\nSYNOPSIS\n    ", synopsis,
                         b"\n\nDESCRIPTION\n    ", details, b"\n\n"] {
                write_all(fd, part)?;
            }
            Ok(true)
        })?;
        if !found {
            diagnostic(NAME, wanted, b"no manual entry");
            success = false;
        }
    }
    Ok(success)
}

fn search(keywords: &[&[u8]]) -> Result<bool, u32> {
    let patterns = keywords.iter().map(|pattern| Regex::compile(pattern, Syntax::Extended { minimal: false })
        .map_err(|_| EINVAL)).collect::<Result<Vec<_>, _>>()?;
    let mut matchers = patterns.iter().map(Regex::matcher).collect::<Result<Vec<_>, _>>()?;
    let options = MatchOptions { ignore_case: true, ..MatchOptions::default() };
    let mut found = false;
    let mut line = Vec::new();
    records(|[name, summary, _, _]| {
        line.clear();
        line.extend_from_slice(name);
        line.extend_from_slice(b" - ");
        line.extend_from_slice(summary);
        for matcher in &mut matchers {
            if matcher.is_match(&line, options)? {
                write_all(1, &line)?;
                write_all(1, b"\n")?;
                found = true;
                break;
            }
        }
        Ok(false)
    })?;
    Ok(found)
}

fn paged(start: &Startup<'_>, names: &[&[u8]]) -> Result<bool, u32> {
    let command = start.environment().find_map(|value| value.strip_prefix(b"PAGER="))
        .filter(|value| !value.is_empty());
    #[cfg(target_arch = "aarch64")]
    let Some(command) = command else { return pages(names, 1) };
    #[cfg(target_arch = "dcpu32")]
    let command = command.unwrap_or(b"/bin/more");
    let environment: Vec<_> = start.environment().collect();
    let (reader, writer) = pipe()?;
    let child = (|| {
        let mut actions = FileActions::new();
        actions.add_close(writer)?;
        if reader != 0 {
            actions.add_dup2(reader, 0)?;
            actions.add_close(reader)?;
        }
        posix_spawn(b"/bin/sh", Some(&actions), None, &[b"sh", b"-c", command], &environment)
    })();
    let _ = close(reader);
    let child = match child {
        Ok(child) => child,
        Err(error) => {
            let _ = close(writer);
            return Err(error);
        }
    };
    let result = sigaction(SIGPIPE, Some(SigAction::IGNORE)).and_then(|_| pages(names, writer));
    let _ = close(writer);
    let status = loop {
        match waitpid(child, 0) {
            Err(EINTR) => continue,
            result => break result?.1,
        }
    };
    match result {
        Err(EPIPE) if status == 0 => Ok(true),
        result => result.map(|success| success && status == 0),
    }
}
