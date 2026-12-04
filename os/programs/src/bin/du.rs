#![no_std]
#![no_main]

extern crate alloc;

use alloc::{collections::BTreeSet, vec::Vec};
use dcpu32_programs::{
    io::{diagnostic, number, write_all},
    listing::block_units,
    startup::Startup,
};
use dcpu32_user::{
    allocator::Allocator,
    walk::{Control, FTW_DEPTH, FTW_MOUNT, FTW_PHYS, Visit, walk_tree},
    EACCES, ENOENT,
};

dcpu32_programs::entry!(run);

#[global_allocator]
static ALLOCATOR: Allocator = Allocator;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Report {
    Directories,
    All,
    Summary,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Follow {
    Physical,
    Operands,
    All,
}

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut report = Report::Directories;
    let mut follow = Follow::Physical;
    let mut flags = FTW_DEPTH;
    let mut kilo = false;
    while let Some(arg) = args.peek().copied().filter(|arg| arg.len() > 1 && arg[0] == b'-') {
        args.next();
        if arg == b"--" {
            break;
        }
        for &option in &arg[1..] {
            match option {
                b'a' if report != Report::Summary => report = Report::All,
                b's' if report != Report::All => report = Report::Summary,
                b'H' => follow = Follow::Operands,
                b'L' => follow = Follow::All,
                b'k' => kilo = true,
                b'x' => flags |= FTW_MOUNT,
                _ => {
                    error(b"", b"usage: du [-a|-s] [-kx] [-H|-L] [file...]");
                    return 2;
                }
            }
        }
    }
    if follow != Follow::All {
        flags |= FTW_PHYS;
    }
    let first = args.next().unwrap_or(b".");
    let track_all = follow == Follow::All || args.peek().is_some();
    let mut seen = BTreeSet::new();
    let mut failed = false;
    for root in core::iter::once(first).chain(args) {
        failed |= report_operand(root, flags, follow, report, kilo, track_all, &mut seen);
    }
    i32::from(failed)
}

fn report_operand(
    root: &[u8], flags: u32, follow: Follow, report: Report, kilo: bool, track_all: bool,
    seen: &mut BTreeSet<(u32, u64)>,
) -> bool {
    let mut subtotals = Vec::<u64>::new();
    let mut failed = false;
    let result = walk_tree(root, flags, follow == Follow::Operands, |path, stat, visit, location| {
        let path = path.to_bytes();
        let directory = matches!(visit, Visit::DirectoryAfter | Visit::Unreadable);
        match visit {
            Visit::Cycle | Visit::NoStat | Visit::Dangling => {
                let message: &[u8] = match visit {
                    Visit::Cycle => b"directory cycle",
                    Visit::Dangling => b"cannot stat symbolic link target",
                    _ => b"cannot stat",
                };
                error(path, message);
                failed = true;
                return Control::Continue;
            }
            Visit::Unreadable => {
                error(path, b"cannot read directory");
                failed = true;
            }
            _ => {}
        }

        let depth = location.level as usize;
        if depth >= subtotals.len() {
            if subtotals.try_reserve(depth + 1 - subtotals.len()).is_err() {
                error(path, b"out of memory");
                return Control::Stop(1);
            }
            subtotals.resize(depth + 1, 0);
        }
        let children = core::mem::take(&mut subtotals[depth]);
        if (track_all || stat.st_nlink > 1)
            && !seen.insert((stat.st_dev, stat.st_ino))
        {
            return Control::Continue;
        }
        let own = stat.st_blocks.max(0) as u64;
        let Some(sectors) = own.checked_add(children) else {
            error(path, b"block count overflow");
            return Control::Stop(1);
        };
        if depth > 0 {
            let parent = &mut subtotals[depth - 1];
            let Some(sum) = parent.checked_add(sectors) else {
                error(path, b"block count overflow");
                return Control::Stop(1);
            };
            *parent = sum;
        }
        if depth == 0 || report == Report::All || (directory && report == Report::Directories) {
            let mut digits = [0; 20];
            let mut prefix = [0; 21];
            let count = number(block_units(sectors, kilo), &mut digits);
            prefix[..count.len()].copy_from_slice(count);
            prefix[count.len()] = b' ';
            if write_all(1, &prefix[..count.len() + 1])
                .and_then(|()| write_all(1, path))
                .and_then(|()| write_all(1, b"\n"))
                .is_err()
            {
                error(path, b"cannot write output");
                return Control::Stop(1);
            }
        }
        Control::Continue
    });
    match result {
        Ok(status) => failed || status != 0,
        Err(errno) => {
            let message: &[u8] = match errno {
                ENOENT => b"no such file or directory",
                EACCES => b"permission denied",
                _ => b"cannot walk path",
            };
            error(root, message);
            true
        }
    }
}

fn error(path: &[u8], message: &[u8]) {
    diagnostic(b"du", path, message);
}
