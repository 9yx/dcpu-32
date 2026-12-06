#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    mount_points, stat, statvfs, statvfs::{StatVfs, MOUNT_POINTS_MAX},
    EACCES, EIO, ENOENT, EOVERFLOW,
};

dcpu32_programs::entry!(run; allocator);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Default,
    Portable,
    Total,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut kilo = false;
    let mut format = Format::Default;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            match option {
                b'k' => kilo = true,
                b'P' if format != Format::Total => format = Format::Portable,
                b't' if format != Format::Portable => format = Format::Total,
                _ => {
                    diagnostic(b"df", b"", b"usage: df [-k] [-P|-t] [file...]");
                    return 2;
                }
            }
        }
    }

    let mut names = [0; MOUNT_POINTS_MAX];
    let mounts = match mount_points(&mut names) {
        Ok(mounts) => mounts,
        Err(_) => {
            diagnostic(b"df", b"", b"cannot list mounted filesystems");
            return 1;
        }
    };
    let targets = mounts.split(|&byte| byte == 0).filter(|path| !path.is_empty());
    if header(kilo, format).is_err() {
        return write_error();
    }

    let mut failed = false;
    if args.peek().is_none() {
        for target in targets {
            match statvfs(target) {
                Ok(stats) => {
                    if row(target, stats, kilo, format).is_err() {
                        return write_error();
                    }
                }
                Err(EACCES) => (),
                Err(error) => {
                    query_error(target, error);
                    failed = true;
                }
            }
        }
    } else {
        for path in args {
            let result = stat(path).and_then(|file| {
                let target = targets.clone().find(|target| {
                    stat(target).is_ok_and(|root| root.st_dev == file.st_dev)
                }).ok_or(ENOENT)?;
                statvfs(target).map(|stats| (target, stats))
            });
            match result {
                Ok((target, stats)) => {
                    if row(target, stats, kilo, format).is_err() {
                        return write_error();
                    }
                }
                Err(error) => {
                    query_error(path, error);
                    failed = true;
                }
            }
        }
    }
    i32::from(failed)
}

fn header(kilo: bool, format: Format) -> Result<(), u32> {
    let text: &[u8] = match (kilo, format) {
        (false, Format::Default) => b"Filesystem Available(512-blocks) Free-inodes Mounted on\n",
        (true, Format::Default) => b"Filesystem Available(1024-blocks) Free-inodes Mounted on\n",
        (false, Format::Portable) => b"Filesystem 512-blocks Used Available Capacity Mounted on\n",
        (true, Format::Portable) => b"Filesystem 1024-blocks Used Available Capacity Mounted on\n",
        (false, Format::Total) => b"Filesystem 512-blocks Available Free-inodes Mounted on\n",
        (true, Format::Total) => b"Filesystem 1024-blocks Available Free-inodes Mounted on\n",
    };
    write_all(1, text)
}

fn row(target: &[u8], stats: StatVfs, kilo: bool, format: Format) -> Result<(), u32> {
    let unit = if kilo { 1024 } else { 512 };
    let blocks = |count: u64| {
        let bytes = u128::from(count) * u128::from(stats.f_frsize);
        u64::try_from(bytes.div_ceil(unit)).map_err(|_| EOVERFLOW)
    };
    let available = blocks(stats.f_bavail)?;
    let (columns, count, suffix): ([u64; 4], usize, &[u8]) = match format {
        Format::Default => ([available, stats.f_favail, 0, 0], 2, b""),
        Format::Total => ([blocks(stats.f_blocks)?, available, stats.f_favail, 0], 3, b""),
        Format::Portable => {
            let used = stats.f_blocks.checked_sub(stats.f_bfree).ok_or(EIO)?;
            let capacity = if used == 0 {
                0
            } else {
                let denominator = u128::from(used) + u128::from(stats.f_bavail);
                (u128::from(used) * 100).div_ceil(denominator) as u64
            };
            ([blocks(stats.f_blocks)?, blocks(used)?, available, capacity], 4, b"%")
        }
    };
    let mut output = [0; 2 * MOUNT_POINTS_MAX + 86];
    let mut length = 0;
    let mut append = |bytes: &[u8]| {
        output[length..length + bytes.len()].copy_from_slice(bytes);
        length += bytes.len();
    };
    append(target);
    let mut digits = [0; 20];
    for &value in &columns[..count] {
        append(b" ");
        append(number(value, &mut digits));
    }
    append(suffix);
    append(b" ");
    append(target);
    append(b"\n");
    write_all(1, &output[..length])
}

fn query_error(path: &[u8], error: u32) {
    let message: &[u8] = match error {
        ENOENT => b"no such file or directory",
        EACCES => b"permission denied",
        _ => b"cannot read filesystem statistics",
    };
    diagnostic(b"df", path, message);
}

fn write_error() -> i32 {
    diagnostic(b"df", b"", b"cannot write filesystem statistics");
    1
}
