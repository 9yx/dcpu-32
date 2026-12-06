#![no_std]
#![no_main]

use dcpu32_programs::{io::{diagnostic, number, write_all}, startup::Startup};
use dcpu32_user::{
    EPERM,
    accounts::getpwuid,
    file_usage::{CURRENT_DIRECTORY, OPEN, ROOT_DIRECTORY, snapshot},
};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"fuser";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands().peekable();
    let mut filesystem = false;
    let mut names = false;
    while let Some(option) = args.next_if(|argument| argument.len() > 1 && argument.starts_with(b"-")) {
        if option == b"--" {
            break;
        }
        for flag in &option[1..] {
            match flag {
                b'c' => filesystem = true,
                b'f' => filesystem = false,
                b'u' => names = true,
                _ => return usage(),
            }
        }
    }
    if args.peek().is_none() {
        return usage();
    }
    let mut failed = false;
    for path in args {
        let report = match snapshot(path, filesystem) {
            Ok(report) => report,
            Err(error) => {
                diagnostic(NAME, path, if error == EPERM { b"permission denied" } else { b"cannot inspect file" });
                failed = true;
                continue;
            }
        };
        let result = write_all(2, path)
            .and_then(|()| write_all(2, b":"))
            .and_then(|()| {
                for user in report.users() {
                    let mut digits = [0; 20];
                    write_all(1, b" ")?;
                    write_all(1, number(u64::from(user.pid), &mut digits))?;
                    for (usage, label) in [(CURRENT_DIRECTORY, b"c"), (ROOT_DIRECTORY, b"r"), (OPEN, b"o")] {
                        if user.usage & usage != 0 {
                            write_all(2, label)?;
                        }
                    }
                    if names {
                        let mut record = [0; 1024];
                        let account = getpwuid(user.uid, &mut record).ok().flatten();
                        let label = account.as_ref().map_or_else(
                            || number(u64::from(user.uid), &mut digits),
                            |entry| entry.name.to_bytes(),
                        );
                        write_all(2, b"(")?;
                        write_all(2, label)?;
                        write_all(2, b")")?;
                    }
                }
                write_all(2, b"\n")
            });
        if result.is_err() {
            diagnostic(NAME, b"", b"cannot write report");
            return 1;
        }
    }
    i32::from(failed)
}

fn usage() -> i32 {
    diagnostic(NAME, b"", b"usage: fuser [-cfu] file...");
    2
}
