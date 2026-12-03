#![no_std]
#![no_main]

use dcpu32_user::signal::{kill, sigaction, SigAction, SA_RESTART, SIGUSR1};
use dcpu32_user::poll::{poll, PollFd, POLLIN, POLLOUT};
use dcpu32_user::{
    chdir, close, ctermid, dirent::{DirEntry, DT_CHR}, dup, dup2, exit, fcntl, fstat, fork, isatty, open,
    openat, pipe, read, read_dir, seteuid, stat, tcgetattr, tcgetsid, tcgetwinsize, ttyname,
    waitpid, write, writev,
    EACCES, EAGAIN, EBADF, EINTR, F_SETFL, O_CREAT, O_DIRECTORY, O_NONBLOCK, O_RDONLY, O_RDWR,
    O_WRONLY, WNOHANG,
};

dcpu32_user::entry!(run);

const EROFS: u32 = 30;

fn run() -> i32 {
    null_device();
    let tty = controlling_terminal();
    let mut bytes = [0; 2];
    // Input edits to "ab\n", followed by a line terminated by EOF and
    // a separate empty EOF. A short read must preserve the first delimiter.
    if read(tty, &mut bytes) != Ok(2) || &bytes != b"ab" {
        return 1;
    }
    if read(tty, &mut bytes) != Ok(1) || bytes[0] != b'\n' {
        return 2;
    }
    if read(tty, &mut bytes) != Ok(1) || bytes[0] != b'q' {
        return 3;
    }
    if read(tty, &mut bytes) != Ok(0) {
        return 4;
    }
    // EOF applies to one read. It does not close stdin.
    if read(tty, &mut bytes) != Ok(2) || &bytes != b"z\n" {
        return 5;
    }
    let console = system_console();
    assert_eq!(writev(tty, &[b"terminal", b" "]), Ok(9));
    assert_eq!(write(console, b"ok\n"), Ok(3));
    close(console).unwrap();
    interrupted_reader(tty, 0);
    interrupted_reader(tty, SA_RESTART);
    let mut descriptors = [PollFd::new(tty, POLLIN | POLLOUT)];
    assert_eq!(poll(&mut descriptors, 0), Ok(1));
    assert_eq!(descriptors[0].revents, POLLOUT);
    fcntl(tty, F_SETFL, O_NONBLOCK).unwrap();
    assert_eq!(read(tty, &mut bytes), Err(EAGAIN));
    close(tty).unwrap();
    0
}

fn system_console() -> i32 {
    let path = b"/dev/console";
    let metadata = stat(path).unwrap();
    assert_eq!(metadata.st_mode, dcpu32_user::stat::S_IFCHR | 0o200);
    assert_eq!(metadata.st_uid, 0);
    assert_ne!(metadata.st_rdev, fstat(1).unwrap().st_rdev);
    assert_eq!(open(path, O_RDONLY), Err(EACCES));
    assert_eq!(open(path, O_RDWR), Err(EACCES));
    seteuid(1000).unwrap();
    assert_eq!(open(path, O_WRONLY), Err(EACCES));
    seteuid(0).unwrap();
    let fd = open(path, O_WRONLY).unwrap();
    assert_eq!(isatty(fd), Ok(true));
    assert_eq!(ttyname(fd, &mut [0; dcpu32_user::TTY_NAME_MAX]), Ok(c"/dev/console"));
    assert_eq!(read(fd, &mut [0]), Err(EBADF));
    fd
}

fn controlling_terminal() -> i32 {
    let input = open(b"/dev/null", O_RDONLY).unwrap();
    assert_eq!(dup2(input, 0), Ok(0));
    close(input).unwrap();
    assert_eq!(isatty(0), Ok(false));
    assert_eq!(ctermid(), Ok(c"/dev/tty"));

    let directory = open(b"/dev", O_RDONLY | O_DIRECTORY).unwrap();
    let terminal = openat(directory, b"tty", O_RDWR, 0).unwrap();
    close(directory).unwrap();
    let tty = dup(terminal).unwrap();
    close(terminal).unwrap();
    assert_eq!(isatty(tty), Ok(true));
    assert_eq!(ttyname(tty, &mut [0; dcpu32_user::TTY_NAME_MAX]), Ok(c"/dev/tty"));
    assert_eq!(tcgetsid(tty), tcgetsid(1));
    assert_eq!(tcgetattr(tty), tcgetattr(1));
    assert_eq!(tcgetwinsize(tty), tcgetwinsize(1));
    assert_eq!(fstat(tty).unwrap().st_rdev, fstat(1).unwrap().st_rdev);

    let input = open(b"/dev/tty", O_RDONLY).unwrap();
    assert_eq!(write(input, b"x"), Err(EBADF));
    close(input).unwrap();
    let output = open(b"/dev/tty", O_WRONLY).unwrap();
    assert_eq!(read(output, &mut [0]), Err(EBADF));
    close(output).unwrap();
    tty
}

fn null_device() {
    let metadata = stat(b"/dev/null").unwrap();
    assert_eq!(metadata.st_mode, dcpu32_user::stat::S_IFCHR | 0o666);
    let dir = open(b"/dev", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entries = [DirEntry::EMPTY; 4];
    let mut found_null = false;
    let mut found_console = false;
    while !found_null || !found_console {
        let count = read_dir(dir, &mut entries, 0).unwrap();
        assert!(count != 0, "standard character device missing from /dev");
        for entry in &entries[..count] {
            found_null |= entry.d_type == DT_CHR && entry.name() == b"null";
            found_console |= entry.d_type == DT_CHR && entry.name() == b"console";
        }
    }
    let null = openat(dir, b"null", O_RDWR, 0).unwrap();
    close(dir).unwrap();
    assert_eq!(isatty(null), Ok(false));
    let opened = fstat(null).unwrap();
    assert_eq!((opened.st_dev, opened.st_ino), (metadata.st_dev, metadata.st_ino));
    let copy = dup(null).unwrap();
    close(null).unwrap();
    let mut bytes = [0x55; 64];
    assert_eq!(write(copy, &bytes), Ok(bytes.len()));
    assert_eq!(read(copy, &mut bytes), Ok(0));
    assert_eq!(bytes, [0x55; 64]);
    close(copy).unwrap();

    chdir(b"/dev").unwrap();
    let input = open(b"null", O_RDONLY).unwrap();
    assert_eq!(read(input, &mut bytes), Ok(0));
    assert_eq!(write(input, b"x"), Err(EBADF));
    close(input).unwrap();
    let output = open(b"null", O_WRONLY).unwrap();
    assert_eq!(read(output, &mut bytes), Err(EBADF));
    close(output).unwrap();
    assert_eq!(openat(dcpu32_user::AT_FDCWD, b"missing", O_CREAT | O_WRONLY, 0o600), Err(EROFS));
    chdir(b"/").unwrap();
}

extern "C" fn caught(number: i32) {
    assert_eq!(number, SIGUSR1);
    assert_eq!(write(1, b"[signal]"), Ok(8));
}

fn interrupted_reader(tty: i32, flags: u32) {
    let (ready, announce) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        sigaction(SIGUSR1, Some(SigAction::handler(caught, 0, flags))).unwrap();
        assert_eq!(write(announce, b"R"), Ok(1));
        close(announce).unwrap();
        let mut input = [0; 24];
        if flags == 0 {
            assert_eq!(read(tty, &mut input), Err(EINTR));
        } else {
            assert_eq!(read(tty, &mut input), Ok(2));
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
