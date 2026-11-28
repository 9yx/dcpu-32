#![no_std]
#![no_main]

use dcpu32_programs::{io::{input, number, write_all}, startup::Startup};
use dcpu32_user::{chdir, execve, exit, fork, mkdir, read, rmdir, waitpid, ENOENT};

dcpu32_programs::entry!(run);

fn run(start: &Startup<'_>) -> i32 {
    let option = start.operands().next();
    if option == Some(b"--unprivileged-date") {
        dcpu32_user::setuid(1000).unwrap();
        execve(b"/bin/date", &[b"date", b"-u", b"010100002000"], &[]).unwrap();
        return 126;
    }
    if option == Some(b"--file-times") {
        let path = start.operands().nth(1).unwrap();
        let info = dcpu32_user::stat(path).unwrap();
        for time in [info.st_atim, info.st_mtim] {
            if time.tv_sec < 0 {
                write_all(1, b"-").unwrap();
            }
            write_all(1, number(time.tv_sec.unsigned_abs(), &mut [0; 20])).unwrap();
            write_all(1, b".").unwrap();
            let mut digits = [0; 20];
            let fraction = number(time.tv_nsec as u64 + 1_000_000_000, &mut digits);
            write_all(1, &fraction[1..]).unwrap();
            write_all(1, b"\n").unwrap();
        }
        return 0;
    }
    if option == Some(b"--effective-test") {
        use dcpu32_user::{access, seteuid, R_OK};
        seteuid(1000).unwrap();
        assert_eq!(access(b"/private", R_OK), Ok(()));
        let _ = execve(b"/bin/test", &[b"test", b"-r", b"/private"], &[]);
        return 126;
    }
    if option == Some(b"--environment") {
        for name in start.operands().skip(1) {
            write_all(1, name).unwrap();
            write_all(1, b"=").unwrap();
            let value = start.environment().find_map(|entry| {
                entry.strip_prefix(name)?.strip_prefix(b"=")
            });
            write_all(1, value.unwrap_or(b"<unset>")).unwrap();
            write_all(1, b"\n").unwrap();
        }
        return 0;
    }
    if option == Some(b"--arguments") {
        for arg in start.operands().skip(1) {
            write_all(1, b"[").unwrap();
            write_all(1, arg).unwrap();
            write_all(1, b"]\n").unwrap();
        }
        return 0;
    }
    if option == Some(b"--cwd-environment") {
        for entry in start.environment() {
            if entry.starts_with(b"PWD=") || entry.starts_with(b"OLDPWD=") {
                write_all(1, entry).unwrap();
                write_all(1, b"\n").unwrap();
            }
        }
        return 0;
    }
    let child = fork().unwrap();
    if child == 0 {
        let mut program = [0; 1024];
        let argv: &[&[u8]] = match input(b"/command", |fd| read(fd, &mut program)) {
            Ok(n) => {
                let command = &program[..n];
                let script = if let Some(script) = command.strip_prefix(b"@detached\n") {
                    mkdir(b"/tmp/detached", 0o755).unwrap();
                    chdir(b"/tmp/detached").unwrap();
                    rmdir(b"/tmp/detached").unwrap();
                    script
                } else {
                    command
                };
                &[b"sh", b"-c", script]
            }
            Err(ENOENT) => &[b"sh", b"/script"],
            Err(_) => exit(125),
        };
        let _ = execve(b"/bin/sh", argv, &[b"PATH=/tools:/bin", b"HOME=/tools", b"CDPATH=/", b"PWD=/stale"]);
        exit(126);
    }
    let (pid, status) = waitpid(child, 0).unwrap();
    assert_eq!(pid, child);
    assert_eq!(status & 255, 0);
    write_all(2, b"shell status ").unwrap();
    write_all(2, number((status >> 8) as u64, &mut [0; 20])).unwrap();
    write_all(2, b"\n").unwrap();
    (status >> 8) as i32
}
