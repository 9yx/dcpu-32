#![no_std]
#![no_main]

use dcpu32_user::signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1};
use dcpu32_user::{close, exit, fork, open, pipe, read, waitpid, write, EINTR, O_RDONLY, WNOHANG};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let mut bytes = [0; 2];
    // Input edits to "ab\n", followed by a line terminated by EOF and
    // a separate empty EOF. A short read must preserve the first delimiter.
    if read(0, &mut bytes) != Ok(2) || &bytes != b"ab" {
        return 1;
    }
    if read(0, &mut bytes) != Ok(1) || bytes[0] != b'\n' {
        return 2;
    }
    if read(0, &mut bytes) != Ok(1) || bytes[0] != b'q' {
        return 3;
    }
    if read(0, &mut bytes) != Ok(0) {
        return 4;
    }
    // EOF applies to one read. It does not close stdin.
    if read(0, &mut bytes) != Ok(2) || &bytes != b"z\n" {
        return 5;
    }
    assert_eq!(write(1, b"terminal ok\n"), Ok(12));
    interrupted_reader(0);
    interrupted_reader(SA_RESTART);
    0
}

extern "C" fn caught(number: i32) {
    assert_eq!(number, SIGUSR1);
    assert_eq!(write(1, b"[signal]"), Ok(8));
}

fn interrupted_reader(flags: u32) {
    let (ready, announce) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, flags))).unwrap();
        assert_eq!(write(announce, b"R"), Ok(1));
        close(announce).unwrap();
        let mut input = [0; 24];
        if flags == 0 {
            assert_eq!(read(0, &mut input), Err(EINTR));
        } else {
            assert_eq!(read(0, &mut input), Ok(2));
            assert_eq!(&input[..2], b"x\n");
        }
        exit(0);
    }
    close(announce).unwrap();
    let mut marker = [0];
    assert_eq!(read(ready, &mut marker), Ok(1));
    assert_eq!(marker, *b"R");
    close(ready).unwrap();
    // Allow the child to issue its read before touching the POSIX endpoint.
    for _ in 0..24 {
        assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    }
    let file = open(b"/marker", O_RDONLY).unwrap();
    assert_eq!(read(file, &mut marker), Ok(1));
    assert_eq!(marker, *b"M");
    close(file).unwrap();
    assert_eq!(write(1, b"[ipc]"), Ok(5));
    kill(child, SIGUSR1).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}
