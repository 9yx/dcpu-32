#![no_std]
#![no_main]

use dcpu32_programs::{io::diagnostic, startup::Startup};
use dcpu32_user::{
    close, dup2, execvp_iter, isatty, open_mode,
    signal::{sigaction, SigAction, SIGHUP},
    umask, EBADF, ENAMETOOLONG, ENOENT, ENOTDIR, O_APPEND, O_CLOEXEC, O_CREAT, O_NOCTTY, O_WRONLY,
    PATH_MAX,
};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"nohup";
const OUTPUT: &[u8] = b"nohup.out";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let command = match args.next() {
        Some(b"--") => args.next(),
        Some(option) if option.len() > 1 && option[0] == b'-' => None,
        command => command,
    };
    let Some(command) = command else {
        diagnostic(NAME, b"", b"usage: nohup utility [argument...]");
        return 127;
    };

    if sigaction(SIGHUP, Some(SigAction::IGNORE)).is_err() {
        diagnostic(NAME, b"", b"cannot ignore SIGHUP");
        return 127;
    }
    let home = start.environment().find_map(|value| value.strip_prefix(b"HOME="));
    if redirect_output(home).is_err() {
        diagnostic(NAME, OUTPUT, b"cannot redirect output");
        return 127;
    }

    let path = start.environment().find_map(|value| value.strip_prefix(b"PATH="));
    let argv = core::iter::once(command).chain(args);
    match execvp_iter(command, path, argv, start.environment()) {
        Ok(never) => match never {},
        Err(ENOENT | ENOTDIR) => {
            diagnostic(NAME, command, b"not found");
            127
        }
        Err(_) => {
            diagnostic(NAME, command, b"cannot execute");
            126
        }
    }
}

fn terminal(fd: i32) -> Result<Option<bool>, u32> {
    match isatty(fd) {
        Ok(tty) => Ok(Some(tty)),
        Err(EBADF) => Ok(None),
        Err(error) => Err(error),
    }
}

fn redirect_output(home: Option<&[u8]>) -> Result<(), u32> {
    let stdout = terminal(1)?;
    let stderr = terminal(2)?;
    let stderr_is_tty = stderr == Some(true);
    let stdout_is_tty = stdout == Some(true);
    if !stdout_is_tty {
        if !stderr_is_tty {
            return Ok(());
        }
        if stdout.is_some() {
            return dup2(1, 2).map(|_| ());
        }
    }

    let mut path = [0; PATH_MAX];
    let (fd, name) = open_output(home, &mut path)?;
    // Opening the output may have reused an inherited closed descriptor 2.
    if stdout_is_tty && stderr.is_some() {
        diagnostic(NAME, name, b"appending output");
    }
    let result = (|| {
        if stdout_is_tty {
            dup2(fd, 1)?;
        }
        if stderr_is_tty {
            dup2(fd, 2)?;
        }
        Ok(())
    })();
    let _ = close(fd);
    result
}

fn open_output<'a>(home: Option<&[u8]>, path: &'a mut [u8]) -> Result<(i32, &'a [u8]), u32> {
    // This utility is single-threaded. Force 0600 for new files and restore
    // the caller's mask before invoking the requested utility.
    let mask = umask(0o077)?;
    let result = append(OUTPUT).map(|fd| (fd, OUTPUT)).or_else(|error| {
        let home = home.filter(|home| !home.is_empty()).ok_or(error)?;
        let separator = usize::from(!home.ends_with(b"/"));
        if home.len() >= path.len() - separator - OUTPUT.len() {
            return Err(ENAMETOOLONG);
        }
        let start = home.len() + separator;
        path[..home.len()].copy_from_slice(home);
        if separator != 0 {
            path[home.len()] = b'/';
        }
        path[start..start + OUTPUT.len()].copy_from_slice(OUTPUT);
        let name = &path[..start + OUTPUT.len()];
        append(name).map(|fd| (fd, name))
    });
    if let Err(error) = umask(mask) {
        if let Ok((fd, _)) = result {
            let _ = close(fd);
        }
        return Err(error);
    }
    result
}

fn append(path: &[u8]) -> Result<i32, u32> {
    open_mode(path, O_WRONLY | O_APPEND | O_CREAT | O_CLOEXEC | O_NOCTTY, 0o600)
}
