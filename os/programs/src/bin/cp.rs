#![no_std]
#![no_main]

use dcpu32_programs::{
    file_copy::{report, split_name, Copier, Error, Links, Options, Pair},
    io::{LocalizedConfirmation, diagnostic},
    startup::Startup,
};
use dcpu32_user::{close, lstat, openat, stat, umask, AT_FDCWD, ELOOP, ENOENT, O_CLOEXEC, O_SEARCH,
                  stat::{S_IFDIR, S_IFLNK, S_IFMT}};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: dcpu32_user::allocator::Allocator = dcpu32_user::allocator::Allocator;

fn run(start: &Startup<'_>) -> i32 {
    let mut options = Options {
        force: false, preserve: false, recursive: false, links: Links::Default,
    };
    let mut interactive = false;
    let mut args = start.operands().peekable();
    let mut option_count = 0;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        option_count += 1;
        if arg == b"--" {
            break;
        }
        for flag in &arg[1..] {
            match flag {
                b'f' => options.force = true,
                b'i' => interactive = true,
                b'p' => options.preserve = true,
                b'R' => options.recursive = true,
                b'H' => options.links = Links::Operands,
                b'L' => options.links = Links::Follow,
                b'P' => options.links = Links::Physical,
                _ => return usage(),
            }
        }
    }
    if !options.recursive && matches!(options.links, Links::Operands | Links::Follow) {
        return usage();
    }
    let Some(first) = args.next() else { return usage() };
    let (count, target) = args.fold((0, first), |(count, _), arg| (count + 1, arg));
    if count == 0 {
        return usage();
    }
    let target_is_directory = match stat(target) {
        Ok(info) if info.st_mode & S_IFMT == S_IFDIR => true,
        Ok(_) if count == 1 && !options.recursive => false,
        Err(ENOENT | ELOOP) if count == 1 => false,
        Err(_) if count == 1 && options.force && lstat(target).is_ok_and(|info| info.st_mode & S_IFMT == S_IFLNK) => false,
        Ok(_) | Err(ENOENT) => return report(target, Error::NotDirectory),
        Err(error) => return report(target, error.into()),
    };
    let mask = match umask(0) {
        Ok(mask) => mask,
        Err(error) => return report(b"", error.into()),
    };
    let confirmation = if interactive {
        match LocalizedConfirmation::from_environment(start) {
            Ok(confirmation) => Some(confirmation),
            Err(_) => {
                diagnostic(b"cp", b"", b"cannot compile affirmative response pattern");
                return 1;
            }
        }
    } else {
        None
    };
    let mut copy = Copier::new(options, mask, confirmation);
    if !target_is_directory {
        copy.entry(Pair::new(AT_FDCWD, first, AT_FDCWD, target));
        return i32::from(copy.failed);
    }
    let directory = match openat(AT_FDCWD, target, O_SEARCH | O_CLOEXEC, 0) {
        Ok(fd) => fd,
        Err(error) => return report(target, error.into()),
    };
    for source in start.operands().skip(option_count).take(count) {
        let (_, leaf) = split_name(source);
        copy.entry(Pair::new(AT_FDCWD, source, directory, leaf));
    }
    let status = close(directory).err().map_or(0, |error| report(target, error.into()));
    status | i32::from(copy.failed)
}

fn usage() -> i32 {
    diagnostic(b"cp", b"", b"usage: cp [-Pfip] source... target, or cp -R [-H|-L|-P] [-fip] source... target");
    2
}
