#![no_std]
#![no_main]

use dcpu32_programs::{calendar, io::diagnostic, startup::Startup};
use dcpu32_user::{
    close, futimens, open_mode, stat, utimensat, AT_FDCWD, EINVAL, ENOENT, O_CREAT, O_WRONLY,
    stat::{Timespec, UTIME_NOW, UTIME_OMIT},
    time::{clock_gettime, CLOCK_REALTIME},
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut fields = [false; 2];
    let mut no_create = false;
    let mut source = None;
    while let Some(arg) = args.peek().copied() {
        if arg == b"-" || !arg.starts_with(b"-") {
            break;
        }
        args.next();
        if arg == b"--" {
            break;
        }
        let mut flags = &arg[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'a' => fields[0] = true,
                b'm' => fields[1] = true,
                b'c' => no_create = true,
                b'd' | b'r' | b't' if source.is_none() => {
                    let Some(value) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    source = Some((flag, value));
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return usage();
    }
    let timezone = start.environment().find_map(|entry| entry.strip_prefix(b"TZ=")).unwrap_or(b"");
    let mut times = match source {
        None => [Timespec::new(0, UTIME_NOW); 2],
        Some((b'r', path)) => match stat(path) {
            Ok(info) => [info.st_atim, info.st_mtim],
            Err(_) => {
                diagnostic(b"touch", path, b"cannot read reference times");
                return 1;
            }
        },
        Some((flag, input)) => {
            let parsed = if flag == b'd' {
                calendar::parse_date(input, timezone)
            } else {
                clock_gettime(CLOCK_REALTIME).ok()
                    .and_then(|now| calendar::parse_compact(input, timezone, now.tv_sec))
            };
            let Some(time) = parsed else {
                diagnostic(b"touch", input, b"invalid time or timezone");
                return 1;
            };
            [time; 2]
        }
    };
    if fields != [false; 2] {
        for (time, selected) in times.iter_mut().zip(fields) {
            if !selected {
                *time = Timespec::new(0, UTIME_OMIT);
            }
        }
    }

    let stop_on_range_error = matches!(source, Some((b'd' | b't', _)));
    let mut status = 0;
    for path in args {
        if let Err(errno) = set_file_times(path, times, no_create) {
            diagnostic(b"touch", path, b"cannot set times");
            // The times passed to utimensat and futimens already have valid
            // nanoseconds. EINVAL also reports seconds outside the volume's range.
            if stop_on_range_error && errno == EINVAL {
                return 1;
            }
            status = 1;
        }
    }
    status
}

fn set_file_times(path: &[u8], times: [Timespec; 2], no_create: bool) -> Result<(), u32> {
    match utimensat(AT_FDCWD, path, Some(times), 0) {
        Err(ENOENT) if no_create => Ok(()),
        Err(ENOENT) => {
            let fd = match open_mode(path, O_CREAT | O_WRONLY, 0o666) {
                Ok(fd) => fd,
                Err(errno) => {
                    // A concurrent creator may own a file we cannot open for writing.
                    return match utimensat(AT_FDCWD, path, Some(times), 0) {
                        Err(ENOENT) => Err(errno),
                        result => result,
                    };
                }
            };
            futimens(fd, Some(times)).and(close(fd))
        }
        result => result,
    }
}

fn usage() -> i32 {
    diagnostic(b"touch", b"", b"usage: touch [-acm] [-r ref_file|-t time|-d date_time] file...");
    2
}
