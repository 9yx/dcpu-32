#![no_std]
#![no_main]

extern crate alloc;

#[path = "pax/archive.rs"]
mod archive;
#[path = "pax/cpio.rs"]
mod cpio;
#[path = "pax/create.rs"]
mod create;
#[path = "pax/extract.rs"]
mod extract;
#[path = "pax/invalid.rs"]
mod invalid;
#[path = "common/lines.rs"]
#[allow(dead_code)]
mod lines;
#[path = "pax/listopt.rs"]
mod listopt;
#[path = "pax/rename.rs"]
mod rename;
#[path = "pax/stream.rs"]
mod stream;
#[path = "pax/tar.rs"]
mod tar;
#[path = "common/time_locale.rs"]
mod time_locale;

use alloc::{collections::BTreeMap, format, vec, vec::Vec};
use archive::{Format, Kind, Reader};
use create::{ArchiveFile, Walker, identity};
use dcpu32_programs::{
    calendar::resolve_timezone,
    io::{diagnostic, write_all},
    startup::Startup,
};
use dcpu32_user::{EINVAL, EIO, O_CLOEXEC, O_RDONLY, calendar::{TimeLocale, TimeZone}, fstat, open, pattern::fnmatch, stat, stat::Timespec};
use extract::Extractor;
use rename::Naming;
use stream::{Fd, Writer};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

const NAME: &[u8] = b"pax";

#[derive(Default)]
struct Options {
    read: bool,
    write: bool,
    append: bool,
    format: Option<Format>,
    archive: Option<Vec<u8>>,
    block: usize,
    invert: bool,
    first: bool,
    verbose: bool,
    list_format: Option<listopt::ListFormat>,
    follow_operand: bool,
    follow_all: bool,
    one_device: bool,
    directory_only: bool,
    reset_atime: bool,
    substitutions: Vec<rename::Rule>,
    keep: bool,
    interactive: bool,
    invalid: invalid::Policy,
    link_copy: bool,
    link_data: bool,
    times: bool,
    extension_name: Option<Vec<u8>>,
    fields: tar::HeaderFields,
    global_name: Option<Vec<u8>>,
    update: bool,
    owner: bool,
    mode: bool,
    atime: bool,
    mtime: bool,
}

impl Options {
    fn parse<'a>(
        mut args: impl Iterator<Item = &'a [u8]>,
    ) -> Result<(Self, Vec<&'a [u8]>), &'static [u8]> {
        let mut options = Self {
            block: 10_240,
            atime: true,
            mtime: true,
            ..Self::default()
        };
        let mut operands = Vec::new();
        let mut list_source = None::<Vec<u8>>;
        while let Some(arg) = args.next() {
            if arg == b"--" {
                operands.extend(args);
                break;
            }
            if arg.len() < 2 || arg[0] != b'-' {
                operands.push(arg);
                continue;
            }
            for (index, &flag) in arg[1..].iter().enumerate() {
                match flag {
                    b'r' => options.read = true,
                    b'w' => options.write = true,
                    b'a' => options.append = true,
                    b'c' => options.invert = true,
                    b'd' => options.directory_only = true,
                    b'k' => options.keep = true,
                    b'i' => options.interactive = true,
                    b'l' => options.link_copy = true,
                    b'n' => options.first = true,
                    b't' => options.reset_atime = true,
                    b'u' => options.update = true,
                    b'v' => options.verbose = true,
                    b'H' => {
                        options.follow_operand = true;
                        options.follow_all = false;
                    }
                    b'L' => options.follow_all = true,
                    b'X' => options.one_device = true,
                    b'f' | b'b' | b'x' | b'p' | b's' | b'o' => {
                        let rest = &arg[index + 2..];
                        let value = if rest.is_empty() {
                            args.next().ok_or(b"missing option argument".as_slice())?
                        } else {
                            rest
                        };
                        match flag {
                            b'f' => options.archive = Some(value.to_vec()),
                            b'o' => {
                                let mut remaining = value.trim_ascii_start();
                                while !remaining.is_empty() {
                                    if let Some(format) = remaining.strip_prefix(b"listopt=") {
                                        list_source
                                            .get_or_insert_with(Vec::new)
                                            .extend_from_slice(format);
                                        break;
                                    }
                                    let keyword = take_archive_option(&mut remaining);
                                    if let Some(pattern) = keyword.strip_prefix(b"delete=") {
                                        options.fields.delete.push(pattern.to_vec());
                                    } else if let Some(template) =
                                        keyword.strip_prefix(b"exthdr.name=")
                                    {
                                        options.extension_name = Some(template.to_vec());
                                    } else if let Some(template) =
                                        keyword.strip_prefix(b"globexthdr.name=")
                                    {
                                        options.global_name = Some(template.to_vec());
                                    } else if let Some(action) = keyword.strip_prefix(b"invalid=") {
                                        options.invalid = invalid::Policy::parse(action).ok_or(
                                            b"unsupported invalid naming policy".as_slice(),
                                        )?;
                                    } else if keyword.trim_ascii_end() == b"linkdata" {
                                        options.link_data = true;
                                    } else if keyword.trim_ascii_end() == b"times" {
                                        options.times = true;
                                    } else {
                                        assign_header(&mut options.fields, &keyword)?;
                                    }
                                    remaining = remaining.trim_ascii_start();
                                }
                            }
                            b's' => {
                                let rule = rename::Rule::parse(value, options.substitutions.last())
                                    .map_err(|()| b"invalid pathname substitution".as_slice())?;
                                options.substitutions.push(rule);
                            }
                            b'b' => {
                                options.block = block_size(value)
                                    .ok_or(b"invalid USTAR block size".as_slice())?
                            }
                            b'x' => match value {
                                b"pax" => options.format = Some(Format::Pax),
                                b"ustar" => options.format = Some(Format::Ustar),
                                b"cpio" => options.format = Some(Format::Cpio),
                                _ => return Err(b"archive format must be ustar, pax or cpio"),
                            },
                            b'p' => {
                                for &attribute in value {
                                    match attribute {
                                        b'a' => options.atime = false,
                                        b'm' => options.mtime = false,
                                        b'o' => options.owner = true,
                                        b'p' => options.mode = true,
                                        b'e' => {
                                            options.atime = true;
                                            options.mtime = true;
                                            options.owner = true;
                                            options.mode = true;
                                        }
                                        _ => return Err(b"invalid preservation option"),
                                    }
                                }
                            }
                            _ => {}
                        }
                        break;
                    }
                    _ => return Err(b"unsupported option"),
                }
            }
        }
        if let Some(format) = list_source {
            if options.read || options.write {
                return Err(b"listopt requires list mode");
            }
            options.list_format = Some(
                listopt::ListFormat::parse(&format)
                    .map_err(|()| b"invalid listopt format".as_slice())?,
            );
        }
        if options.interactive && !(options.read || options.write) {
            return Err(b"-i requires read, write or copy mode");
        }
        if options.extension_name.is_some()
            && (options.read
                || !options.write
                || options.format.is_some_and(|format| format != Format::Pax))
        {
            return Err(b"exthdr.name requires pax archive write mode");
        }
        if options.global_name.is_some()
            && (options.read
                || !options.write
                || options.format.is_some_and(|format| format != Format::Pax))
        {
            return Err(b"globexthdr.name requires pax archive write mode");
        }
        if options.link_data
            && (options.read
                || !options.write
                || options.format.is_some_and(|format| format != Format::Pax))
        {
            return Err(b"linkdata requires pax archive write mode");
        }
        if options.times
            && (!options.write || options.format.is_some_and(|format| format != Format::Pax))
        {
            return Err(b"times requires pax archive write or copy mode");
        }
        if options.link_copy && !(options.read && options.write) {
            return Err(b"-l requires copy mode (-rw)");
        }
        let named = options.archive.as_deref().is_some_and(|path| path != b"-");
        if options.append && (!named || !options.write || options.read) {
            return Err(b"append requires -w and a named archive");
        }
        if options.read && options.write && options.archive.is_some() {
            return Err(b"copy mode takes a destination directory instead of -f");
        }
        Ok((options, operands))
    }
}

fn assign_header(fields: &mut tar::HeaderFields, option: &[u8]) -> Result<(), &'static [u8]> {
    let equals = option
        .iter()
        .position(|&byte| byte == b'=')
        .ok_or(b"unsupported -o keyword".as_slice())?;
    let (key, value) = (&option[..equals], &option[equals + 1..]);
    let forced = key.ends_with(b":");
    let key = key.strip_suffix(b":").unwrap_or(key);
    if key.is_empty()
        || !key
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
        || key == b"invalid"
    {
        return Err(b"unsupported -o keyword");
    }
    let value = if key == b"hdrcharset" && value == b"binary" {
        b"BINARY"
    } else {
        value
    };
    if forced {
        fields.defaults.remove(key);
        fields.forced.insert(key.to_vec(), value.to_vec());
    } else {
        fields.forced.remove(key);
        fields.defaults.insert(key.to_vec(), value.to_vec());
    }
    Ok(())
}

fn take_archive_option(input: &mut &[u8]) -> Vec<u8> {
    let mut option = Vec::new();
    while let Some((&byte, rest)) = input.split_first() {
        *input = rest;
        if byte == b',' {
            break;
        }
        if byte == b'\\' && input.starts_with(b",") {
            *input = &input[1..];
            option.push(b',');
        } else {
            option.push(byte);
        }
    }
    option
}

fn block_size(value: &[u8]) -> Option<usize> {
    let (digits, scale) = match value.last()? {
        b'b' => (&value[..value.len() - 1], 512),
        b'k' => (&value[..value.len() - 1], 1024),
        _ => (value, 1),
    };
    let number = core::str::from_utf8(digits)
        .ok()?
        .parse::<usize>()
        .ok()?
        .checked_mul(scale)?;
    (number != 0 && number <= 32_256 && number % tar::BLOCK == 0).then_some(number)
}

fn run(start: &Startup<'_>) -> i32 {
    let (options, mut operands) = match Options::parse(start.operands()) {
        Ok(parsed) => parsed,
        Err(message) => {
            diagnostic(NAME, b"", message);
            return 1;
        }
    };
    let destination = if options.read && options.write {
        let Some(destination) = operands.pop() else {
            diagnostic(NAME, b"", b"missing destination directory");
            return 1;
        };
        Some(destination)
    } else {
        None
    };
    let timezone = start
        .environment()
        .find_map(|entry| entry.strip_prefix(b"TZ="))
        .unwrap_or(b"UTC0");
    let tmpdir = start
        .environment()
        .find_map(|entry| entry.strip_prefix(b"TMPDIR="))
        .unwrap_or(b"/tmp");
    let result = Naming::new(&options.substitutions, options.interactive).and_then(|mut naming| {
        if let Some(destination) = destination {
            copy_tree(&options, &operands, destination, &mut naming)
        } else if options.write {
            write_archive(&options, &operands, &mut naming, tmpdir)
        } else {
            let locale = if !options.read && (options.verbose || options.list_format.is_some()) {
                time_locale::from_environment(start)
            } else {
                dcpu32_user::ffi::time_locale()
            };
            read_archive(&options, &operands, &mut naming, timezone, locale)
        }
    });
    match result {
        Ok(()) => 0,
        Err(error) => {
            diagnostic(
                NAME,
                options.archive.as_deref().unwrap_or(b""),
                format!("operation failed (errno {error})").as_bytes(),
            );
            1
        }
    }
}

fn print_name(fd: i32, name: &[u8]) -> Result<(), u32> {
    write_all(fd, name)?;
    write_all(fd, b"\n")
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum LinkKey {
    Tar(Vec<u8>),
    Cpio(u64),
}

#[derive(Clone, Default)]
struct PatternMatch {
    found: bool,
    selected: bool,
}

fn tar_link_key(path: &[u8]) -> Option<LinkKey> {
    extract::clean(path, false).ok().map(LinkKey::Tar)
}

fn read_archive(
    options: &Options,
    patterns: &[&[u8]],
    naming: &mut Naming<'_>,
    timezone: &[u8],
    locale: &TimeLocale,
) -> Result<(), u32> {
    let input = match options.archive.as_deref() {
        Some(path) if path != b"-" => Some(Fd(open(path, O_RDONLY | O_CLOEXEC)?)),
        _ => None,
    };
    let mut reader = Reader::new(input.as_ref().map_or(0, |fd| fd.0), &options.fields)?;
    let mut extractor = if options.read {
        Some(Extractor::new(b".", options)?)
    } else {
        None
    };
    let limits = extractor.as_ref().map(Extractor::name_limits);
    let mut matches = vec![PatternMatch::default(); patterns.len()];
    let mut directories = Vec::<Vec<u8>>::new();
    let mut links = BTreeMap::<LinkKey, (Vec<u8>, create::Identity)>::new();
    let long_listing = !options.read && options.verbose && options.list_format.is_none();
    let list_timestamps = !options.read
        && (long_listing || options.list_format.as_ref().is_some_and(listopt::ListFormat::uses_timestamp));
    let mut zone_data = Vec::new();
    let timezone = if list_timestamps { resolve_timezone(timezone, &mut zone_data) } else { None };
    let now = if long_listing {
        dcpu32_user::time::clock_gettime(dcpu32_user::time::CLOCK_REALTIME)
            .unwrap_or_default()
    } else {
        Timespec::default()
    };
    let mut listed_links = BTreeMap::<u64, Vec<u8>>::new();
    let mut failed = false;
    while let Some(mut member) = reader.header()? {
        let listed_target = if let Some(group) = reader.group().filter(|_| long_listing) {
            match listed_links.entry(group) {
                alloc::collections::btree_map::Entry::Occupied(entry) => {
                    Some(entry.into_mut().as_slice())
                }
                alloc::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(member.name.clone());
                    None
                }
            }
        } else {
            None
        };
        let eligible = !options.update
            || (!options.first && options.substitutions.is_empty() && !options.interactive)
            || extractor
                .as_ref()
                .is_none_or(|extractor| extractor.newer_than_destination(&member));
        let name = member.name.strip_suffix(b"/").unwrap_or(&member.name);
        let mut selected = patterns.is_empty();
        for (pattern, matched) in patterns.iter().zip(&mut matches) {
            if (!options.first || !matched.selected)
                && (fnmatch(pattern, name, 0)
                    || name
                        .strip_prefix(b"./")
                        .is_some_and(|plain| fnmatch(pattern, plain, 0)))
            {
                selected = true;
                matched.found = true;
                matched.selected |= eligible;
                if !options.directory_only && member.kind == Kind::Directory {
                    directories.push([name, b"/"].concat());
                }
            }
        }
        selected |= directories.iter().any(|dir| name.starts_with(dir));
        let original_link = (options
            .list_format
            .as_ref()
            .is_some_and(listopt::ListFormat::uses_file_data)
            && matches!(reader, Reader::Cpio(_))
            && member.kind == Kind::Symlink
            && !options.substitutions.is_empty())
        .then(|| member.target.clone());
        if !eligible || selected == options.invert || !naming.apply(&mut member)? {
            reader.payload(member.size, None)?;
        } else if let Some(extractor) = &mut extractor {
            let (component, symlink) = limits.ok_or(EINVAL)?;
            match options
                .invalid
                .prepare(Some(&reader), &mut member, component, symlink, naming)?
            {
                invalid::Outcome::Use => {}
                outcome => {
                    failed |= matches!(outcome, invalid::Outcome::Reject);
                    reader.payload(member.size, None)?;
                    continue;
                }
            }
            if options.owner {
                tar::named_owner(
                    &mut member,
                    reader.extended(b"uname"),
                    reader.extended(b"gname"),
                );
            }
            let tar_archive = matches!(reader, Reader::Tar(_));
            let original = tar_archive.then(|| tar_link_key(&member.name)).flatten();
            let group = if tar_archive {
                match member.kind {
                    kind if kind.tracks_links() => original.clone(),
                    Kind::Hardlink => tar_link_key(&member.target),
                    _ => None,
                }
            } else {
                reader.group().map(LinkKey::Cpio)
            };
            let known = group
                .as_ref()
                .and_then(|key| links.get(key))
                .filter(|(path, id)| {
                    (!tar_archive || tar_link_key(path) != original)
                        && extractor.file_identity(path) == Some(*id)
                });
            if let Some((path, _)) = known {
                member.kind = Kind::Hardlink;
                member.target.clone_from(path);
            } else if group.is_some() && member.kind == Kind::Hardlink && reader.link_data(&member)
            {
                // A data-bearing link is independently extractable when its target was skipped.
                member.kind = Kind::File;
            }
            if extractor.receive(&member, None, |fd| reader.payload(member.size, fd))? {
                if let Some(id) = group
                    .as_ref()
                    .and_then(|_| extractor.file_identity(&member.name))
                {
                    // Preserve the canonical path for the group and also index an alias
                    // in case a later tar header links to it instead.
                    if let Some(key) = original {
                        links.insert(key, (member.name.clone(), id));
                    }
                    if let Some(key) = group {
                        if !tar_archive || member.kind.tracks_links() {
                            links.insert(key, (member.name, id));
                        } else {
                            links.entry(key).or_insert((member.name, id));
                        }
                    }
                }
            }
        } else {
            if let Some(format) = &options.list_format {
                failed |=
                    !format.write(&mut reader, &member, timezone.as_ref(), locale, original_link.as_deref())?;
            } else {
                if long_listing {
                    if let Some(target) = listed_target {
                        naming.listed_hardlink(&mut member, target)?;
                    }
                    listopt::write_long(&reader, &member, now, timezone.as_ref().unwrap_or(&TimeZone::UTC), locale)?;
                } else {
                    print_name(1, &member.name)?;
                }
                reader.payload(member.size, None)?;
            }
        }
    }
    for (pattern, matched) in patterns.iter().zip(matches) {
        if !matched.found {
            diagnostic(NAME, pattern, b"pattern did not match");
            failed = true;
        }
    }
    if let Some(mut extractor) = extractor {
        extractor.finish();
        failed |= extractor.failed;
    }
    if failed { Err(EIO) } else { Ok(()) }
}

fn paths(operands: &[&[u8]], mut visit: impl FnMut(&[u8]) -> Result<(), u32>) -> Result<(), u32> {
    if operands.is_empty() {
        return lines::for_each_line(0, visit);
    }
    for path in operands {
        visit(path)?;
    }
    Ok(())
}

fn write_archive(
    options: &Options,
    operands: &[&[u8]],
    naming: &mut Naming<'_>,
    tmpdir: &[u8],
) -> Result<(), u32> {
    let output = options
        .archive
        .as_deref()
        .filter(|&path| path != b"-")
        .map(ArchiveFile::new)
        .transpose()?;
    let mut writer = Writer::new(output.as_ref().map_or(1, |file| file.fd.0), options.block);
    let mut times = BTreeMap::new();
    let mut format = options.format;
    let mut max_id = 0;
    if let Some(file) = &output {
        if options.append || options.update {
            (times, max_id) = file.append(&mut writer, &mut format)?;
        }
    }
    if (options.link_data
        || options.times
        || !options.fields.delete.is_empty()
        || !options.fields.defaults.is_empty()
        || !options.fields.forced.is_empty()
        || options.extension_name.is_some()
        || options.global_name.is_some())
        && format != Some(Format::Pax)
    {
        diagnostic(
            NAME,
            b"",
            if options.link_data {
                b"linkdata requires -x pax or an existing pax archive"
            } else if options.times {
                b"times requires -x pax or an existing pax archive"
            } else {
                b"extended header options require -x pax or an existing pax archive"
            },
        );
        return Err(EINVAL);
    }
    let excluded = output.as_ref().map_or_else(
        || [fstat(1).ok().map(|info| identity(&info)), None],
        |file| file.excludes,
    );
    let cpio = format == Some(Format::Cpio);
    let pax = if format == Some(Format::Pax) {
        Some(tar::PaxHeader {
            pid: dcpu32_user::getpid()?,
            link_data: options.link_data,
            fields: &options.fields,
            extension_name: options.extension_name.as_deref(),
            global_name: options.global_name.as_deref(),
            tmpdir,
        })
    } else {
        None
    };
    let mut global_pending = pax.as_ref();
    let mut cpio_encoder = cpio::Encoder::new(max_id);
    let mut walker = Walker::new(options, excluded, !cpio);
    paths(operands, |path| {
        walker.walk(path, &mut |member, source, origin| {
            if options.update
                && times.get(&member.name).is_some_and(|old| {
                    (member.mtime.tv_sec, member.mtime.tv_nsec) <= (old.tv_sec, old.tv_nsec)
                })
            {
                return Ok(false);
            }
            let Some(member) = naming.rewritten(member)? else {
                return Ok(false);
            };
            if let Some(header) = global_pending.take() {
                tar::write_global(&mut writer, header)?;
            }
            if options.verbose {
                write_all(2, &member.name)?;
            }
            let written = if cpio {
                cpio_encoder.write(
                    &mut writer,
                    &member,
                    source,
                    identity(origin.info),
                    origin.info.st_nlink,
                )
            } else {
                tar::write(&mut writer, &member, source, pax.as_ref())
            };
            let progress = if options.verbose {
                write_all(2, b"\n")
            } else {
                Ok(())
            };
            written
                .inspect_err(|_| diagnostic(NAME, &member.name, b"cannot write archive member"))?;
            progress?;
            Ok(true)
        })
    })?;
    if cpio {
        cpio::finish(writer)?;
    } else {
        create::finish(writer)?;
    }
    if walker.failed {
        return Err(EIO);
    }
    if let Some(file) = output {
        file.publish()?;
    }
    Ok(())
}

fn copy_tree(
    options: &Options,
    operands: &[&[u8]],
    destination: &[u8],
    naming: &mut Naming<'_>,
) -> Result<(), u32> {
    let delete_atime = tar::deleted(&options.fields.delete, b"atime");
    let delete_mtime = tar::deleted(&options.fields.delete, b"mtime");
    let assign_fields = !options.fields.defaults.is_empty() || !options.fields.forced.is_empty();
    let mut extractor = Extractor::new(destination, options)?;
    let (component, symlink) = extractor.name_limits();
    let mut invalid_name = false;
    let mut walker = Walker::new(options, [Some(identity(&stat(destination)?)), None], true);
    paths(operands, |path| {
        walker.walk(path, &mut |member, source, origin| {
            let Some(member) = naming.rewritten(member)? else {
                return Ok(false);
            };
            let mut member = member;
            if delete_atime || delete_mtime {
                let transformed = member.to_mut();
                if delete_atime {
                    transformed.atime = None;
                }
                if delete_mtime {
                    tar::ustar_seconds(transformed.mtime)?;
                    transformed.mtime.tv_nsec = 0;
                }
            }
            if assign_fields {
                tar::copy_fields(member.to_mut(), &options.fields)?;
            }
            // A native source name is already in the guest filesystem's byte encoding.
            if !invalid::native_valid(&member, component, symlink) {
                let prepared =
                    options
                        .invalid
                        .prepare(None, member.to_mut(), component, symlink, naming)?;
                if !matches!(prepared, invalid::Outcome::Use) {
                    invalid_name |= matches!(prepared, invalid::Outcome::Reject);
                    return Ok(false);
                }
            }
            let installed =
                extractor.receive(&member, Some(origin), |out| match (source, out) {
                    (Some(source), Some(out)) => stream::copy(source, Some(out), member.size),
                    (None, Some(out)) if options.link_copy => {
                        let source = origin.open()?;
                        let result = stream::copy(source.0, Some(out), member.size);
                        if options.reset_atime {
                            origin.restore_atime(source.0)?;
                        }
                        result
                    }
                    (_, Some(_)) => Err(EINVAL),
                    (_, None) => Ok(()),
                })?;
            Ok(installed)
        })
    })?;
    extractor.finish();
    if extractor.failed || walker.failed || invalid_name {
        Err(EIO)
    } else {
        Ok(())
    }
}
