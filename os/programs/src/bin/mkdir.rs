#![no_std]
#![no_main]

use dcpu32_programs::{
    file_mode::{octal_mode, symbolic_mode, PERMISSIONS},
    io::diagnostic,
    startup::Startup,
};
use dcpu32_user::{
    mkdirat, stat, umask, AT_FDCWD, EEXIST, ENOENT, ENOTDIR,
    stat::{S_IFDIR, S_IFMT},
};

dcpu32_programs::entry!(run; allocator);

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut parents = false;
    let mut explicit = None;
    while let Some(option) = args.peek().copied() {
        if option == b"-" || !option.starts_with(b"-") {
            break;
        }
        args.next();
        if option == b"--" {
            break;
        }
        let mut flags = &option[1..];
        while let Some((&flag, rest)) = flags.split_first() {
            flags = rest;
            match flag {
                b'p' => parents = true,
                b'm' => {
                    let Some(mode) = (if rest.is_empty() { args.next() } else { Some(rest) }) else {
                        return usage();
                    };
                    explicit = Some(mode);
                    break;
                }
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return usage();
    }

    // This utility creates directories with explicit modes after capturing its own mask.
    let mask = if parents || explicit.is_some() {
        let Ok(mask) = umask(0) else {
            diagnostic(b"mkdir", b"", b"cannot read umask");
            return 1;
        };
        mask
    } else {
        0
    };
    let default = PERMISSIONS & !mask;
    let mode = if let Some(input) = explicit {
        // Symbolic additions and removals start from the default creation mode.
        let Some(mode) = octal_mode(input).or_else(|| symbolic_mode(input, default, mask, true)) else {
            diagnostic(b"mkdir", input, b"invalid mode");
            return 2;
        };
        mode
    } else {
        default
    };
    let mut status = 0;
    for path in args {
        let result = if parents {
            create_parents(path, mode, default | 0o300)
        } else {
            mkdirat(AT_FDCWD, path, mode)
        };
        if let Err(error) = result {
            let message = match error {
                EEXIST => b"already exists".as_slice(),
                ENOENT => b"parent directory does not exist",
                ENOTDIR => b"path component is not a directory",
                _ => b"cannot create directory",
            };
            diagnostic(b"mkdir", path, message);
            status = 1;
        }
    }
    status
}

fn create_parents(path: &[u8], mode: u32, intermediate: u32) -> Result<(), u32> {
    match ensure_dir(path, mode) {
        Err(ENOENT) => {}
        result => return result,
    }
    if let Some(last) = path.iter().rposition(|&byte| byte != b'/') {
        for (index, pair) in path[..=last].windows(2).enumerate() {
            if pair[0] != b'/' && pair[1] == b'/' {
                ensure_dir(&path[..index + 1], intermediate)?;
            }
        }
    }
    ensure_dir(path, mode)
}

fn ensure_dir(path: &[u8], mode: u32) -> Result<(), u32> {
    match mkdirat(AT_FDCWD, path, mode) {
        Err(EEXIST) => match stat(path) {
            Ok(info) if info.st_mode & S_IFMT == S_IFDIR => Ok(()),
            Ok(_) => Err(ENOTDIR),
            Err(error) => Err(error),
        },
        result => result,
    }
}

fn usage() -> i32 {
    diagnostic(b"mkdir", b"", b"usage: mkdir [-p] [-m mode] dir...");
    2
}
