#![no_std]
#![no_main]

extern crate alloc;

#[path = "ar/archive.rs"]
mod archive;
#[path = "common/atomic_file.rs"]
mod atomic_file;
#[path = "ar/elf.rs"]
mod elf;

use alloc::{borrow::Cow, format, string::String, vec::Vec};
use dcpu32_programs::{
    calendar::LocalTime, calendar_format, io::{diagnostic, write_all}, listing,
    startup::Startup,
};
use dcpu32_user::{
    EINTR, EINVAL, ENAMETOOLONG, ENOENT, ENOMEM, O_NONBLOCK, O_RDONLY,
    PATH_MAX, close, fstat, getcwd, open, read, realpath_allow_missing,
    stat, stat::{S_IFMT, S_IFREG, Stat},
};
use archive::{Member, Metadata};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"ar";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation { Delete, Move, Print, Append, Replace, List, Extract, Index }

#[derive(Clone, Copy)]
enum Side { Before, After }

struct Request<'a> {
    operation: Operation,
    position: Option<(Side, &'a [u8])>,
    quiet: bool,
    preserve: bool,
    truncate: bool,
    update: bool,
    verbose: bool,
    rebuild: bool,
    archive: &'a [u8],
    paths: Vec<&'a [u8]>,
}

fn run(start: &Startup<'_>) -> i32 {
    let Some(request) = parse(start) else {
        return fail(b"", b"usage: ar [-]dmpqrtsx [abciCTuv] [posname] archive [file ...]");
    };
    let archive_name = request.archive;
    let (source, mode, created) = match load(archive_name) {
        Ok((bytes, info)) => (bytes, Some(info.st_mode & 0o777), false),
        Err(ENOENT) if matches!(request.operation, Operation::Replace | Operation::Append) => {
            (b"!<arch>\n".to_vec(), None, true)
        }
        Err(_) => return fail(archive_name, b"cannot read archive"),
    };
    let Some(mut members) = archive::decode(&source) else {
        return fail(archive_name, b"invalid regular ar archive");
    };
    let mut status = 0;
    let modifies = matches!(request.operation,
        Operation::Delete | Operation::Move | Operation::Append | Operation::Replace | Operation::Index);
    if modifies {
        status = modify(&request, &mut members);
        if status != 0 { return status; }
    }
    if modifies || request.rebuild {
        let data = match archive::encode(&members) {
            Ok(data) => data,
            Err(error) => return fail(archive_name, error),
        };
        let mut path = [0; PATH_MAX];
        let Ok(resolved) = realpath_allow_missing(archive_name, &mut path) else {
            return fail(archive_name, b"cannot resolve archive path");
        };
        if atomic_file::publish(resolved, mode, &data, b".ar.XXXXXX").is_err() {
            return fail(archive_name, b"cannot publish archive");
        }
        if created && !request.quiet {
            diagnostic(NAME, archive_name, b"creating archive");
        }
    }
    if !modifies {
        let timezone = start.environment().find_map(|entry| entry.strip_prefix(b"TZ=")).unwrap_or_default();
        status |= visit(&request, &members, timezone);
    }
    status
}

fn fail(object: &[u8], message: &[u8]) -> i32 {
    diagnostic(NAME, object, message);
    1
}

fn parse<'a>(start: &Startup<'a>) -> Option<Request<'a>> {
    let mut request = Request {
        operation: Operation::Index, position: None, quiet: false, preserve: false,
        truncate: false, update: false, verbose: false, rebuild: false, archive: b"", paths: Vec::new(),
    };
    let mut args = start.operands().peekable();
    let mut operation = None;
    let mut side = None;
    let first = args.next()?;
    if first == b"-" || first == b"--" { return None; }
    for word in core::iter::once(first).chain(core::iter::from_fn(|| {
        args.next_if(|word| word.len() > 1 && word[0] == b'-')
    })) {
        if word == b"--" { break; }
        let word = word.strip_prefix(b"-").unwrap_or(word);
        for &flag in word {
            let action = match flag {
                b'd' => Some(Operation::Delete),
                b'm' => Some(Operation::Move),
                b'p' => Some(Operation::Print),
                b'q' => Some(Operation::Append),
                b'r' => Some(Operation::Replace),
                b't' => Some(Operation::List),
                b'x' => Some(Operation::Extract),
                b'a' if side.is_none() => { side = Some(Side::After); None }
                b'b' | b'i' if side.is_none() => { side = Some(Side::Before); None }
                b'c' => { request.quiet = true; None }
                b'C' => { request.preserve = true; None }
                b'T' => { request.truncate = true; None }
                b'u' => { request.update = true; None }
                b'v' => { request.verbose = true; None }
                b's' => { request.rebuild = true; None }
                _ => return None,
            };
            if let Some(action) = action {
                if operation.replace(action).is_some() { return None; }
            }
        }
    }
    request.operation = operation.or(request.rebuild.then_some(Operation::Index))?;
    if let Some(side) = side {
        request.position = Some((side, basename(args.next()?)?));
    }
    request.archive = args.next()?;
    request.paths = args.collect();
    let operation = request.operation;
    if request.position.is_some() && !matches!(operation, Operation::Move | Operation::Replace)
        || request.quiet && !matches!(operation, Operation::Append | Operation::Replace)
        || request.update && operation != Operation::Replace
        || (request.truncate || request.preserve) && operation != Operation::Extract
        || request.paths.is_empty() && matches!(operation, Operation::Append | Operation::Delete | Operation::Move)
        || !request.paths.is_empty() && operation == Operation::Index
    {
        return None;
    }
    Some(request)
}

fn basename(path: &[u8]) -> Option<&[u8]> {
    let name = path.rsplit(|&byte| byte == b'/').next()?;
    archive::valid_name(name).then_some(name)
}

fn load(path: &[u8]) -> Result<(Vec<u8>, Stat), u32> {
    let fd = open(path, O_RDONLY | O_NONBLOCK)?;
    let result = (|| {
        let info = fstat(fd)?;
        if info.st_mode & S_IFMT != S_IFREG { return Err(EINVAL); }
        let mut bytes = Vec::new();
        let mut block = [0; 8192];
        loop {
            match read(fd, &mut block) {
                Ok(0) => return Ok((bytes, info)),
                Ok(count) => {
                    bytes.try_reserve(count).map_err(|_| ENOMEM)?;
                    bytes.extend_from_slice(&block[..count]);
                }
                Err(EINTR) => {}
                Err(error) => return Err(error),
            }
        }
    })();
    let closed = close(fd);
    result.and_then(|data| closed.map(|()| data))
}

fn find(members: &[Member<'_>], name: &[u8]) -> Option<usize> {
    members.iter().position(|member| member.name == name)
}

fn selected(members: &[Member<'_>], operand: &[u8]) -> Option<usize> {
    find(members, basename(operand)?)
}

fn modify(request: &Request<'_>, members: &mut Vec<Member<'_>>) -> i32 {
    let mut status = 0;
    let mut position = match request.position {
        Some((side, name)) => match find(members, name) {
            Some(index) => Some((side, index)),
            None => return fail(name, b"position member not found"),
        },
        None => None,
    };
    let mut added = Vec::new();
    let mut moved = Vec::new();
    for &path in &request.paths {
        let Some(name) = basename(path) else {
            status |= fail(path, b"invalid member name");
            continue;
        };
        let existing = if request.operation == Operation::Append { None } else { find(members, name) };
        let action = match request.operation {
            Operation::Delete | Operation::Move => {
                let Some(index) = existing else {
                    status |= fail(path, b"member not found");
                    continue;
                };
                if request.operation == Operation::Delete {
                    members.remove(index);
                    b"d"
                } else {
                    if position.is_some_and(|(_, at)| at == index) {
                        return fail(path, b"cannot move the position member");
                    }
                    if !moved.contains(&index) { moved.push(index); }
                    b"m"
                }
            }
            Operation::Append | Operation::Replace => {
                let Ok((data, info)) = load(path) else {
                    status |= fail(path, b"cannot read member file");
                    continue;
                };
                let metadata = Metadata {
                    mtime: info.st_mtim.tv_sec, mode: info.st_mode, uid: info.st_uid, gid: info.st_gid,
                };
                let member = Member { name: name.to_vec(), metadata, data: Cow::Owned(data) };
                if let Some(index) = existing {
                    if request.update && member.metadata.mtime < members[index].metadata.mtime { continue; }
                    members[index] = member;
                    b"r"
                } else {
                    added.push(member);
                    if request.operation == Operation::Append { b"q" } else { b"a" }
                }
            }
            Operation::Index => break,
            _ => unreachable!(),
        };
        if request.verbose && emit(&[action, b" - ", path, b"\n"]).is_err() {
            return fail(b"", b"cannot write stdout");
        }
    }
    if !moved.is_empty() {
        moved.sort_unstable();
        for index in moved.into_iter().rev() {
            added.push(members.remove(index));
            if let Some((_, at)) = &mut position {
                if index < *at { *at -= 1; }
            }
        }
        added.reverse();
    }
    let insertion = match position {
        Some((side, index)) => index + usize::from(matches!(side, Side::After)),
        None => members.len(),
    };
    members.splice(insertion..insertion, added);
    status
}

fn visit(request: &Request<'_>, members: &[Member<'_>], timezone: &[u8]) -> i32 {
    let mut status = 0;
    let mut visit_one = |member: &Member<'_>, display: &[u8]| -> Result<(), u32> {
        match request.operation {
            Operation::List => {
                if request.verbose {
                    let info = member.metadata;
                    let permissions = listing::permissions(info.mode);
                    let mut date = String::new();
                    if let Some(time) = LocalTime::new(info.mtime, timezone).or_else(|| LocalTime::new(info.mtime, b"UTC0")) {
                        let _ = calendar_format::format(&mut date, "%b %e %H:%M %Y", &time);
                    }
                    let fields = format!(" {}/{} {} {} ", info.uid, info.gid, member.data.len(), date);
                    emit(&[&permissions[1..], fields.as_bytes()])?;
                }
                emit(&[display, b"\n"])
            }
            Operation::Print => {
                if request.verbose { emit(&[b"\n<", display, b">\n\n"])?; }
                emit(&[&member.data])
            }
            Operation::Extract => {
                if extract(member, request).is_err() {
                    status |= fail(display, b"cannot extract member");
                    return Ok(());
                }
                if request.verbose { emit(&[b"x - ", display, b"\n"])?; }
                Ok(())
            }
            _ => unreachable!(),
        }
    };
    if request.paths.is_empty() {
        for member in members {
            if visit_one(member, &member.name).is_err() { return fail(b"", b"cannot write stdout"); }
        }
    } else {
        for &path in &request.paths {
            if let Some(index) = selected(members, path) {
                if visit_one(&members[index], path).is_err() { return fail(b"", b"cannot write stdout"); }
            } else {
                // Report missing operands after processing the visited members.
                diagnostic(NAME, path, b"member not found");
            }
        }
        if request.paths.iter().any(|path| selected(members, path).is_none()) { status = 1; }
    }
    status
}

fn extract(member: &Member<'_>, request: &Request<'_>) -> Result<(), u32> {
    let selector = dcpu32_user::config::pathconf_selector(b"NAME_MAX").ok_or(EINVAL)?;
    let max = dcpu32_user::config::pathconf(b".", selector)?.unwrap_or(dcpu32_user::dirent::NAME_MAX as i32);
    let name = if request.truncate {
        &member.name[..member.name.len().min(max as usize)]
    } else {
        &member.name
    };
    if name.len() > max as usize { return Err(ENAMETOOLONG); }
    if !archive::valid_name(name) { return Err(EINVAL); }
    let mode = member.metadata.mode & 0o777;
    if let (Ok(source), Ok(destination)) = (stat(request.archive), stat(name)) {
        if (source.st_dev, source.st_ino) == (destination.st_dev, destination.st_ino) {
            return Err(EINVAL);
        }
    }
    let mut cwd = [0; PATH_MAX];
    let mut path = getcwd(&mut cwd)?.to_vec();
    if !path.ends_with(b"/") { path.push(b'/'); }
    path.extend_from_slice(name);
    atomic_file::publish_with(&path, Some(mode), &member.data, b".ar-x.XXXXXX", request.preserve)
}

fn emit(fields: &[&[u8]]) -> Result<(), u32> {
    for field in fields { write_all(1, field)?; }
    Ok(())
}
