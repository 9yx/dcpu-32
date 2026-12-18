//! One file manager action per console invocation.
#![no_std]
#![no_main]
extern crate alloc;
mod files;
mod launch;

use alloc::{vec, vec::Vec};
use dcpu32_programs::{
    file_copy::{Copier, Links, Options, Pair},
    io::{diagnostic, number, write_all},
    startup::Startup,
};
use dcpu32_user::{
    chdir,
    dirent::DT_DIR,
    lstat, mkdir, rename, rmdir, stat,
    stat::{S_IFDIR, S_IFLNK, S_IFMT},
    umask, unlink, AT_FDCWD, EINVAL, ELOOP, ENOENT, EXDEV,
};

dcpu32_programs::entry!(run; allocator);

fn list() -> Result<i32, u32> {
    for entry in files::entries()? {
        write_all(1, entry.name())?;
        write_all(
            1,
            if entry.d_type == DT_DIR {
                b"/\n"
            } else {
                b"\n"
            },
        )?;
    }
    Ok(0)
}

// Selection is a single directory entry, just like a row in the PMWIN view.
fn selected(name: &[u8]) -> Result<(), u32> {
    if matches!(name, b"" | b"." | b"..") || name.contains(&b'/') || name.contains(&0) {
        return Err(EINVAL);
    }
    Ok(())
}

fn action(start: &Startup<'_>, args: &[&[u8]]) -> Result<i32, u32> {
    match args {
        [] | [b"list"] => return list(),
        [b"up"] => {
            chdir(b"..")?;
            return list();
        }
        [b"open", name, rest @ ..] => {
            selected(name)?;
            if stat(name)?.st_mode & S_IFMT == S_IFDIR {
                if !rest.is_empty() {
                    return Err(EINVAL);
                }
                chdir(name)?;
                return list();
            }
            let path = [b"./".as_slice(), name].concat();
            let mut argv = vec![path.as_slice()];
            argv.extend_from_slice(rest);
            return launch::run(start, &argv);
        }
        [b"mkdir", name] => {
            selected(name)?;
            mkdir(name, 0o777)?;
        }
        [b"delete", name, b"--confirm"] => {
            selected(name)?;
            if lstat(name)?.st_mode & S_IFMT == S_IFDIR {
                rmdir(name)?;
            } else {
                unlink(name)?;
            }
        }
        [b"move", name, target, b"--confirm"] => {
            selected(name)?;
            match rename(name, target) {
                Err(EXDEV) => return launch::run(start, &[b"/bin/mv", b"-f", b"--", name, target]),
                result => result?,
            }
        }
        [b"copy", name, target, b"--confirm"] => {
            selected(name)?;
            match lstat(target) {
                Ok(info) if info.st_mode & S_IFMT == S_IFLNK => return Err(ELOOP),
                Ok(_) | Err(ENOENT) => (),
                Err(error) => return Err(error),
            }
            let mut copier = Copier::new(
                Options {
                    force: false,
                    preserve: false,
                    recursive: true,
                    links: Links::Physical,
                },
                umask(0)?,
                None,
            );
            copier.entry(Pair::new(AT_FDCWD, name, AT_FDCWD, target));
            return Ok(i32::from(copier.failed));
        }
        _ => {
            diagnostic(b"pmfile", b"", b"usage: pmfile DIR [list|up|open NAME [ARGS...]|mkdir NAME|copy NAME TO --confirm|move NAME TO --confirm|delete NAME --confirm]");
            return Ok(2);
        }
    }
    Ok(0)
}

fn run(start: &Startup<'_>) -> i32 {
    let mut operands = start.operands();
    let dir = operands.next().unwrap_or(b".");
    let args: Vec<_> = operands.collect();
    chdir(dir)
        .and_then(|()| action(start, &args))
        .unwrap_or_else(|error| {
            diagnostic(b"pmfile", dir, number(error.into(), &mut [0; 20]));
            1
        })
}
