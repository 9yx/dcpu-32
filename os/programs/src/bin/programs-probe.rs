#![no_std]
#![no_main]

use dcpu32_programs::{io::{input, number, write_all}, startup::Startup};
use dcpu32_user::{chdir, execve, exit, fork, mkdir, read, rmdir, waitpid, ENOENT};

dcpu32_programs::entry!(run; allocator);

fn check_device_copy() -> i32 {
    use dcpu32_user::{
        chmod, close, dirent::{DirEntry, DT_BLK, DT_CHR}, dup, dup2, fchmod, fstat, link, lseek, lstat, mknod, open,
        read_dir, seteuid, unlink, write,
        stat::{S_IFBLK, S_IFCHR, S_IFMT}, EACCES, ENXIO, EPERM, ESPIPE,
        O_DIRECTORY, O_RDONLY, O_RDWR, O_WRONLY, SEEK_SET,
    };

    let child = fork().unwrap();
    if child == 0 {
        seteuid(1000).unwrap();
        assert_eq!(mknod(b"denied-device", S_IFCHR | 0o600, 0), Err(EPERM));
        exit(0);
    }
    assert_eq!(waitpid(child, 0).unwrap().1, 0);
    let disk_id = 0x1234_5678;
    mknod(b"block-device", S_IFBLK | 0o640, disk_id).unwrap();

    for (source, target, kind) in [
        (&b"/dev/null"[..], &b"character-copy"[..], S_IFCHR),
        (&b"block-device"[..], &b"block-copy"[..], S_IFBLK),
    ] {
        let child = fork().unwrap();
        if child == 0 {
            let _ = execve(b"/bin/cp", &[b"cp", b"-Rp", source, target], &[]);
            exit(126);
        }
        if waitpid(child, 0).unwrap().1 != 0 {
            return 1;
        }
        let original = lstat(source).unwrap();
        let copy = lstat(target).unwrap();
        assert_eq!(copy.st_mode & S_IFMT, kind);
        assert_eq!(copy.st_mode, original.st_mode);
        assert_eq!(copy.st_rdev, original.st_rdev);
        assert_ne!((copy.st_dev, copy.st_ino), (original.st_dev, original.st_ino));
    }
    assert_eq!(lstat(b"block-copy").unwrap().st_rdev, disk_id);
    assert_eq!(open(b"block-copy", O_RDONLY), Err(ENXIO));
    let random_id = lstat(b"/dev/urandom").unwrap().st_rdev;
    assert_ne!(lstat(b"/dev/null").unwrap().st_rdev, random_id);
    let dir = open(b".", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entry = [DirEntry::EMPTY];
    let mut seen = 0;
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        match entry[0].name() {
            b"character-copy" => assert_eq!(entry[0].d_type, DT_CHR),
            b"block-copy" => assert_eq!(entry[0].d_type, DT_BLK),
            _ => continue,
        }
        seen += 1;
    }
    assert_eq!(seen, 2);
    close(dir).unwrap();

    let null = open(b"character-copy", O_RDWR).unwrap();
    let node = lstat(b"character-copy").unwrap();
    let opened = fstat(null).unwrap();
    assert_eq!((opened.st_dev, opened.st_ino), (node.st_dev, node.st_ino));
    assert_eq!(lseek(null, 0, SEEK_SET), Err(ESPIPE));
    fchmod(null, 0o600).unwrap();
    assert_eq!(lstat(b"character-copy").unwrap().st_mode, S_IFCHR | 0o600);
    assert_eq!(lstat(b"/dev/null").unwrap().st_mode, S_IFCHR | 0o666);
    seteuid(1000).unwrap();
    assert_eq!(open(b"character-copy", O_RDONLY), Err(EACCES));
    seteuid(0).unwrap();
    let alias = dup(null).unwrap();
    unlink(b"character-copy").unwrap();
    close(null).unwrap();
    mknod(b"character-copy", S_IFCHR | 0o600, random_id).unwrap();
    let unlinked = fstat(alias).unwrap();
    assert_eq!((unlinked.st_ino, unlinked.st_nlink, unlinked.st_rdev), (node.st_ino, 0, node.st_rdev));
    assert_eq!(write(alias, b"discard"), Ok(7));
    assert_eq!(read(alias, &mut [0; 8]), Ok(0));
    close(alias).unwrap();
    assert_eq!(open(b"character-copy", O_WRONLY), Err(EACCES));
    let entropy = open(b"character-copy", O_RDONLY).unwrap();
    assert_eq!(read(entropy, &mut [0; 16]), Ok(16));
    close(entropy).unwrap();

    mkdir(b"replace-src", 0o755).unwrap();
    let number = lstat(b"/dev/null").unwrap().st_rdev;
    mknod(b"replace-src/node", S_IFCHR | 0o640, number).unwrap();
    mkdir(b"replace-dst", 0o755).unwrap();
    mkdir(b"replace-dst/replace-src", 0o777).unwrap();
    chmod(b"replace-dst/replace-src", 0o777).unwrap();
    let target = b"replace-dst/replace-src/node";
    link(b"block-copy", target).unwrap();
    let original = lstat(target).unwrap();
    for privileged in [false, true] {
        let child = fork().unwrap();
        if child == 0 {
            if !privileged {
                seteuid(1000).unwrap();
                let sink = open(b"/dev/null", O_WRONLY).unwrap();
                dup2(sink, 2).unwrap();
                if sink != 2 {
                    close(sink).unwrap();
                }
            }
            let _ = execve(b"/bin/cp", &[b"cp", b"-Rfp", b"replace-src", b"replace-dst"], &[]);
            exit(126);
        }
        let status = waitpid(child, 0).unwrap().1;
        if !privileged {
            assert_eq!(status, 1 << 8);
            let unchanged = lstat(target).unwrap();
            assert_eq!((unchanged.st_ino, unchanged.st_mode, unchanged.st_rdev),
                       (original.st_ino, original.st_mode, original.st_rdev));
        } else {
            assert_eq!(status, 0);
            let replaced = lstat(target).unwrap();
            let device = lstat(b"replace-src/node").unwrap();
            assert_ne!(replaced.st_ino, original.st_ino);
            assert_eq!((replaced.st_mode, replaced.st_rdev), (device.st_mode, device.st_rdev));
        }
    }
    let dir = open(b"replace-dst/replace-src", O_RDONLY | O_DIRECTORY).unwrap();
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        assert!(!entry[0].name().starts_with(b".cp-"));
    }
    close(dir).unwrap();
    0
}

fn check_socket_copy() -> i32 {
    use dcpu32_user::{
        chmod, close, lstat, seteuid,
        socket::{bind, connect, getpeername, listen, socket, UnixAddress, AF_UNIX, SOCK_STREAM},
        stat::{S_IFMT, S_IFSOCK},
        ECONNREFUSED, ENOTCONN,
    };

    seteuid(1000).unwrap();
    mkdir(b"socket-src", 0o700).unwrap();
    let source = UnixAddress::new(b"socket-src/endpoint").unwrap();
    let target = UnixAddress::new(b"socket-dst/endpoint").unwrap();
    let listener = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    bind(listener, &source).unwrap();
    listen(listener, 1).unwrap();
    chmod(source.path().unwrap(), 0o760).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        let _ = execve(b"/bin/cp", &[b"cp", b"-Rp", b"socket-src", b"socket-dst"], &[]);
        exit(126);
    }
    if waitpid(child, 0).unwrap().1 != 0 {
        return 1;
    }
    let original = lstat(source.path().unwrap()).unwrap();
    let copy = lstat(target.path().unwrap()).unwrap();
    assert_eq!(copy.st_mode & (S_IFMT | 0o777), S_IFSOCK | 0o760);
    assert_eq!((copy.st_uid, copy.st_gid), (original.st_uid, original.st_gid));
    assert_ne!(copy.st_ino, original.st_ino);
    let client = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    assert_eq!(connect(client, &target), Err(ECONNREFUSED));
    assert!(matches!(getpeername(client), Err(ENOTCONN)));
    close(client).unwrap();
    let client = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    let absolute = UnixAddress::new(b"/tmp/socket-dst/endpoint").unwrap();
    assert_eq!(connect(client, &absolute), Err(ECONNREFUSED));
    connect(client, &source).unwrap();
    close(client).unwrap();
    close(listener).unwrap();
    0
}

fn check_symlink_copy() -> i32 {
    use dcpu32_user::{fchmodat, lstat, readlink, symlink, AT_FDCWD, AT_SYMLINK_NOFOLLOW};

    let source = b"mode-link";
    let target = b"mode-copy";
    let contents = b"missing-referent";
    symlink(contents, source).unwrap();
    fchmodat(AT_FDCWD, source, 0o641, AT_SYMLINK_NOFOLLOW).unwrap();
    for _ in 0..2 {
        let child = fork().unwrap();
        if child == 0 {
            let _ = execve(b"/bin/cp", &[b"cp", b"-pP", source, target], &[]);
            exit(126);
        }
        assert_eq!(waitpid(child, 0).unwrap().1, 0);
        assert_eq!(lstat(target).unwrap().st_mode, lstat(source).unwrap().st_mode);
        let mut path = [0; 32];
        assert_eq!(readlink(target, &mut path), Ok(contents.len()));
        assert_eq!(&path[..contents.len()], contents);
    }
    0
}

fn check_move_descriptor_limit() -> i32 {
    use dcpu32_user::dup2;

    // Reserve the only free slot for the destination parent.
    for fd in 3..31 {
        dup2(0, fd).unwrap();
    }
    let _ = execve(b"/bin/mv", &[b"mv", b"-f", b"/readonly", b"/tmp/limited-move"], &[]);
    126
}

fn check_deep_copy() -> i32 {
    use dcpu32_user::{
        close, dup2, mkdirat, openat, seteuid, AT_FDCWD, O_CREAT, O_DIRECTORY, O_RDONLY, O_SEARCH,
        O_WRONLY, PATH_MAX,
    };

    const COMPONENT: &[u8] = &[b'd'; 180];
    const DEPTH: usize = 6;
    const _: () = assert!(DEPTH * (COMPONENT.len() + 1) > PATH_MAX);
    let flags = O_DIRECTORY | O_SEARCH;
    seteuid(1000).unwrap();
    mkdirat(AT_FDCWD, b"deep-src", 0o700).unwrap();
    let mut parent = openat(AT_FDCWD, b"deep-src", flags, 0).unwrap();
    mkdirat(parent, b"read-only", 0o400).unwrap();
    for _ in 0..DEPTH {
        mkdirat(parent, COMPONENT, 0o700).unwrap();
        let next = openat(parent, COMPONENT, flags, 0).unwrap();
        close(parent).unwrap();
        parent = next;
    }
    let fd = openat(parent, b"end", O_WRONLY | O_CREAT, 0o600).unwrap();
    write_all(fd, b"deep copy").unwrap();
    close(fd).unwrap();
    close(parent).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        // Leave eight slots in the process's 32-descriptor table.
        for fd in 3..24 {
            dup2(0, fd).unwrap();
        }
        let _ = execve(b"/bin/cp", &[b"cp", b"-R", b"deep-src", b"deep-dst"], &[]);
        exit(126);
    }
    if waitpid(child, 0).unwrap().1 != 0 {
        return 1;
    }
    let mut parent = openat(AT_FDCWD, b"deep-dst", flags, 0).unwrap();
    let fd = openat(parent, b"read-only", O_RDONLY | O_DIRECTORY, 0).unwrap();
    close(fd).unwrap();
    for _ in 0..DEPTH {
        let next = openat(parent, COMPONENT, flags, 0).unwrap();
        close(parent).unwrap();
        parent = next;
    }
    let fd = openat(parent, b"end", O_RDONLY, 0).unwrap();
    let mut bytes = [0; 9];
    assert_eq!(read(fd, &mut bytes), Ok(bytes.len()));
    assert_eq!(&bytes, b"deep copy");
    close(fd).unwrap();
    close(parent).unwrap();
    0
}

fn check_process_snapshot() {
    use dcpu32_user::process::{snapshot, ProcessStatus, MAX_TASKS};
    use dcpu32_user::{getpid, setegid, setgid, setsid, setuid, waitid, EOVERFLOW, EPERM, P_PID, WEXITED, WNOWAIT};

    fn status(pid: u32) -> Option<ProcessStatus> {
        let mut rows = [ProcessStatus::EMPTY; MAX_TASKS];
        let count = snapshot(&mut rows).unwrap();
        rows[..count].iter().copied().find(|row| row.pid == pid)
    }

    setgid(7).unwrap();
    setegid(8).unwrap();
    let parent = getpid().unwrap();
    let original = status(parent).unwrap();
    assert!(original.command.starts_with(b"check-cwd\0"));
    assert_eq!(snapshot(&mut []), Err(EOVERFLOW));
    let child = fork().unwrap();
    if child == 0 {
        let pid = getpid().unwrap();
        let row = status(pid).unwrap();
        assert_eq!(row.parent, parent);
        assert_eq!(row.command, original.command);
        assert_eq!((row.gid, row.egid), (7, 8));
        assert_eq!(setsid(), Ok(pid as i32));
        setuid(1000).unwrap();
        assert_eq!(setgid(777), Err(EPERM));
        assert_eq!(dcpu32_user::resource::nice(5), Ok(5));
        assert!(status(parent).is_none());
        exit(0);
    }
    let waited = waitid(P_PID, child as u32, WEXITED | WNOWAIT).unwrap().unwrap();
    assert_eq!(waited.status, 0);
    let row = status(child as u32).unwrap();
    assert_eq!((row.state, row.euid, row.nice, row.console), (b'Z', 1000, 5, false));
    assert_eq!((row.sid, row.pgid), (child as u32, child as u32));
    assert_eq!((row.gid, row.egid), (7, 8));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert!(status(child as u32).is_none());
}

fn check_renice() {
    use dcpu32_user::resource::{getpriority, nice, PRIO_PROCESS};
    use dcpu32_user::{close, getpgrp, pipe, setpgid, setuid, write};

    fn run_renice(args: &[&[u8]], unprivileged: bool) -> i32 {
        let pid = fork().unwrap();
        if pid == 0 {
            if unprivileged {
                dcpu32_user::setuid(1001).unwrap();
            }
            let _ = execve(b"/bin/renice", args, &[]);
            exit(126);
        }
        waitpid(pid, 0).unwrap().1
    }

    setpgid(0, 0).unwrap();
    let mut group_digits = [0; 20];
    let group = number(getpgrp().unwrap() as u64, &mut group_digits);
    let (ready, announce) = pipe().unwrap();
    let (hold, release) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(ready).unwrap();
        close(release).unwrap();
        setuid(1000).unwrap();
        assert_eq!(nice(8), Ok(8));
        assert_eq!(write(announce, b"x"), Ok(1));
        close(announce).unwrap();
        assert_eq!(read(hold, &mut [0]), Ok(0));
        exit(0);
    }
    close(hold).unwrap();
    close(announce).unwrap();
    assert_eq!(read(ready, &mut [0]), Ok(1));
    close(ready).unwrap();
    let mut child_digits = [0; 20];
    let child_id = number(child as u64, &mut child_digits);
    assert_eq!(getpriority(PRIO_PROCESS, child as u32), Ok(8));
    assert_eq!(run_renice(&[b"renice", b"-g", b"-n", b"3", group], false), 0);
    assert_eq!(getpriority(PRIO_PROCESS, 0), Ok(3));
    assert_eq!(getpriority(PRIO_PROCESS, child as u32), Ok(11));
    assert_eq!(run_renice(&[b"renice", b"-n", b"-2", child_id], false), 0);
    assert_eq!(getpriority(PRIO_PROCESS, child as u32), Ok(9));
    assert_eq!(run_renice(&[b"renice", b"-u", b"-n4", b"operator", b"1000"], false), 0);
    assert_eq!(getpriority(PRIO_PROCESS, child as u32), Ok(17));
    assert_eq!(run_renice(&[b"renice", b"-p", b"-n", b"1", child_id], true), 1 << 8);
    assert_eq!(getpriority(PRIO_PROCESS, child as u32), Ok(17));
    close(release).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
}

fn timeout_target<'a>(mut args: impl Iterator<Item = &'a [u8]>) {
    use core::sync::atomic::{AtomicBool, Ordering};
    use dcpu32_user::{
        close, open_mode, rename, stat, O_CREAT, O_TRUNC, O_WRONLY,
        signal::{sigaction, signal_number, SigAction, SIGTERM}, time::{nanosleep, Timespec},
    };

    static SIGNALED: AtomicBool = AtomicBool::new(false);
    extern "C" fn mark_signal(_: i32) {
        SIGNALED.store(true, Ordering::Relaxed);
    }

    let ready = args.next().unwrap();
    let release = args.next();
    let result = args.next();
    let signal = args.next().map_or(SIGTERM, |name| signal_number(name).unwrap());
    let action = if release.is_some() {
        SigAction::handler(mark_signal, 0, 0)
    } else {
        SigAction::IGNORE
    };
    sigaction(signal, Some(action)).unwrap();
    close(open_mode(ready, O_CREAT | O_WRONLY, 0o600).unwrap()).unwrap();

    let Some(release) = release else {
        nanosleep(Timespec::new(5, 0), None).unwrap();
        return;
    };
    let result = result.unwrap();
    let message: &[u8] = loop {
        if SIGNALED.load(Ordering::Relaxed) {
            break b"signal\n";
        }
        if stat(release).is_ok() {
            break b"survived\n";
        }
        let _ = nanosleep(Timespec::new(0, 50_000_000), None);
    };
    let staging = b"/tmp/timeout-result";
    let fd = open_mode(staging, O_CREAT | O_WRONLY | O_TRUNC, 0o600).unwrap();
    write_all(fd, message).unwrap();
    close(fd).unwrap();
    rename(staging, result).unwrap();
}

fn run(start: &Startup<'_>) -> i32 {
    let option = start.operands().next();
    if matches!(option, Some(b"--ignore-sigchld" | b"--check-ignored-sigchld")) {
        use dcpu32_user::{execvp_iter, signal::{sigaction, SigAction, SIGCHLD}};

        if option == Some(b"--check-ignored-sigchld") {
            return i32::from(!sigaction(SIGCHLD, None).unwrap().is_ignored());
        }
        sigaction(SIGCHLD, Some(SigAction::IGNORE)).unwrap();
        let mut arguments = start.operands().skip(1);
        let utility = arguments.next().unwrap();
        let _ = execvp_iter(utility, Some(b"/bin"), core::iter::once(utility).chain(arguments), [b"PATH=/bin".as_slice()]);
        return 126;
    }
    if option == Some(b"--catalog-get") {
        return catalog_get(start.operands().skip(1));
    }
    if option == Some(b"--ps-snapshot") {
        check_process_snapshot();
        return 0;
    }
    if option == Some(b"--ps-groups") {
        dcpu32_user::setgid(7).unwrap();
        dcpu32_user::setegid(8).unwrap();
        let id = start.operands().nth(1).unwrap();
        let _ = execve(b"/bin/ps", &[b"ps", b"-G", id, b"-o", b"gid=", b"-o", b"egid=",
                                  b"-o", b"rgroup=", b"-o", b"group="], &[]);
        return 126;
    }
    if option == Some(b"--id-live") {
        dcpu32_user::setgroups(&[0, 7, 7, 8, 999]).unwrap();
        dcpu32_user::setegid(7).unwrap();
        dcpu32_user::seteuid(1000).unwrap();
        let _ = execve(b"/bin/sh", &[b"sh", b"/id-live"], &[b"PATH=/bin"]);
        return 126;
    }
    if option == Some(b"--newgrp-user") {
        dcpu32_user::setgid(7).unwrap();
        let groups: &[u32] = if start.operands().nth(1) == Some(b"listed") { &[7, 8, 30] } else { &[8, 30] };
        dcpu32_user::setgroups(groups).unwrap();
        dcpu32_user::setuid(1000).unwrap();
        dcpu32_user::umask(0o027).unwrap();
        chdir(b"/tmp").unwrap();
        let _ = execve(b"/bin/sh", &[b"sh", b"/newgrp-main"], &[b"PATH=/bin", b"HOME=/wrong"]);
        return 126;
    }
    if option == Some(b"--newgrp-check-uid") {
        assert_eq!(dcpu32_user::getresuid(), Ok([1000; 3]));
        assert_eq!(dcpu32_user::seteuid(0), Err(dcpu32_user::EPERM));
        return 0;
    }
    if option == Some(b"--timeout-wait-status") {
        let child = fork().unwrap();
        if child == 0 {
            let args: &[&[u8]] = &[b"timeout", b"-fp", b"-s", b"uSr1", b".3s", b"sleep", b"4"];
            let _ = execve(b"/bin/timeout", args, &[b"PATH=/bin"]);
            exit(126);
        }
        assert_eq!(waitpid(child, 0), Ok((child, dcpu32_user::signal::SIGUSR1)));
        return 0;
    }
    if option == Some(b"--timeout-target") {
        timeout_target(start.operands().skip(1));
        return 0;
    }
    if option == Some(b"--nice-value") {
        use dcpu32_user::resource::{getpriority, PRIO_PROCESS};

        let value = getpriority(PRIO_PROCESS, 0).unwrap();
        if value < 0 {
            write_all(1, b"-").unwrap();
        }
        write_all(1, number(u64::from(value.unsigned_abs()), &mut [0; 20])).unwrap();
        write_all(1, b"\n").unwrap();
        return 0;
    }
    if option == Some(b"--unprivileged-nice") {
        dcpu32_user::resource::nice(4).unwrap();
        dcpu32_user::setuid(1000).unwrap();
        let _ = execve(b"/bin/nice", &[b"nice", b"-n", b"-7", b"/bin/check-cwd", b"--nice-value"], &[]);
        return 126;
    }
    if option == Some(b"--renice-check") {
        check_renice();
        return 0;
    }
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
    if option == Some(b"--file-mode") {
        let path = start.operands().nth(1).unwrap();
        let mode = dcpu32_user::stat(path).unwrap().st_mode;
        write_all(1, &[
            b'0' + ((mode >> 6) & 7) as u8,
            b'0' + ((mode >> 3) & 7) as u8,
            b'0' + (mode & 7) as u8,
            b'\n',
        ]).unwrap();
        return 0;
    }
    if option == Some(b"--file-owner") {
        let path = start.operands().nth(1).unwrap();
        let info = dcpu32_user::lstat(path).unwrap();
        write_all(1, number(info.st_uid.into(), &mut [0; 20])).unwrap();
        write_all(1, b":").unwrap();
        write_all(1, number(info.st_gid.into(), &mut [0; 20])).unwrap();
        write_all(1, b"\n").unwrap();
        return 0;
    }
    if option == Some(b"--deep-ownership") {
        check_deep_metadata(start.operands().nth(1).unwrap());
        return 0;
    }
    if option == Some(b"--chmod-fixture") {
        use dcpu32_user::{chown, close, openat, symlink, AT_FDCWD, O_CREAT, O_WRONLY};

        mkdir(b"/tmp/tree", 0o700).unwrap();
        mkdir(b"/tmp/tree/nested", 0o700).unwrap();
        for path in [b"/tmp/tree/nested/plain".as_slice(), b"/tmp/outside"] {
            close(openat(AT_FDCWD, path, O_CREAT | O_WRONLY, 0o600).unwrap()).unwrap();
        }
        for path in [b"/tmp/tree".as_slice(), b"/tmp/tree/nested", b"/tmp/tree/nested/plain"] {
            chown(path, 1000, 100).unwrap();
        }
        symlink(b"/tmp/outside", b"/tmp/tree/external").unwrap();
        symlink(b"..", b"/tmp/tree/nested/back").unwrap();
        return 0;
    }
    if option == Some(b"--unprivileged-chmod") {
        dcpu32_user::setuid(1000).unwrap();
        let mode = start.operands().nth(1).unwrap_or(b"a-rwx");
        let _ = execve(b"/bin/chmod", &[b"chmod", b"-R", mode, b"/tmp/tree/nested"], &[]);
        return 126;
    }
    if option == Some(b"--unprivileged-directories") {
        mkdir(b"/tmp/dirs", 0o700).unwrap();
        dcpu32_user::chown(b"/tmp/dirs", 1000, 100).unwrap();
        dcpu32_user::symlink(b"blocked", b"/tmp/dirs/link").unwrap();
        chdir(b"/tmp/dirs").unwrap();
        dcpu32_user::setuid(1000).unwrap();
        let _ = execve(b"/bin/sh", &[b"sh", b"/directories-work"], &[b"PATH=/bin"]);
        return 126;
    }
    if option == Some(b"--same-link-inode") {
        let mut paths = start.operands().skip(1);
        let left = dcpu32_user::lstat(paths.next().unwrap()).unwrap();
        let right = dcpu32_user::lstat(paths.next().unwrap()).unwrap();
        return i32::from((left.st_dev, left.st_ino) != (right.st_dev, right.st_ino));
    }
    if option == Some(b"--fifo-dir-entry") {
        use dcpu32_user::{close, dirent::{DirEntry, DT_FIFO}, fstatat, open, read_dir, O_DIRECTORY, O_RDONLY};

        let mut paths = start.operands().skip(1);
        let directory = open(paths.next().unwrap(), O_RDONLY | O_DIRECTORY).unwrap();
        let name = paths.next().unwrap();
        let info = fstatat(directory, name, 0).unwrap();
        let mut entry = [DirEntry::EMPTY];
        let mut matched = false;
        while read_dir(directory, &mut entry, 0).unwrap() != 0 {
            if entry[0].name() == name {
                matched = entry[0].d_type == DT_FIFO && entry[0].d_ino == info.st_ino;
                break;
            }
        }
        close(directory).unwrap();
        return i32::from(!matched);
    }
    if option == Some(b"--same-file-bytes") {
        use dcpu32_user::{close, open, O_RDONLY};

        let mut paths = start.operands().skip(1);
        let left = open(paths.next().unwrap(), O_RDONLY).unwrap();
        let right = open(paths.next().unwrap(), O_RDONLY).unwrap();
        let (mut a, mut b) = ([0; 512], [0; 512]);
        let same = loop {
            let n = read(left, &mut a).unwrap();
            let m = read(right, &mut b).unwrap();
            if a[..n] != b[..m] { break false; }
            if n == 0 { break true; }
        };
        close(left).unwrap();
        close(right).unwrap();
        return i32::from(!same);
    }
    if option == Some(b"--deep-rm") {
        use dcpu32_user::{close, dup2, mkdirat, openat, AT_FDCWD, O_DIRECTORY, O_SEARCH, PATH_MAX};

        let root = b"/tmp/deep";
        const COMPONENT: &[u8] = &[b'd'; 80];
        const DEPTH: usize = 15;
        const _: () = assert!(DEPTH * (COMPONENT.len() + 1) > PATH_MAX);
        let flags = O_DIRECTORY | O_SEARCH;
        mkdirat(AT_FDCWD, root, 0o700).unwrap();
        let mut parent = openat(AT_FDCWD, root, flags, 0).unwrap();
        for _ in 0..DEPTH {
            mkdirat(parent, COMPONENT, 0o700).unwrap();
            let child = openat(parent, COMPONENT, flags, 0).unwrap();
            close(parent).unwrap();
            parent = child;
        }
        close(parent).unwrap();
        // Leave exactly two slots in the process's 32-descriptor table.
        for fd in 3..30 {
            dup2(0, fd).unwrap();
        }
        let _ = execve(b"/bin/rm", &[b"rm", b"-r", b"/tmp/deep"], &[]);
        return 126;
    }
    if option == Some(b"--deep-cp") {
        return check_deep_copy();
    }
    if option == Some(b"--copy-socket") {
        return check_socket_copy();
    }
    if option == Some(b"--copy-symlink") {
        return check_symlink_copy();
    }
    if option == Some(b"--move-descriptor-limit") {
        return check_move_descriptor_limit();
    }
    if option == Some(b"--copy-device") {
        return check_device_copy();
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
    if option == Some(b"--exec-state") {
        use dcpu32_user::{
            fcntl, getcwd, getpid, signal::{sigaction, SIGINT, SIGTSTP, SIGTTIN, SIGTTOU},
            EBADF, F_GETFD,
        };
        let mut args = start.operands().skip(1);
        let expected: u32 = core::str::from_utf8(args.next().unwrap()).unwrap().parse().unwrap();
        assert_eq!(getpid(), Ok(expected));
        assert!(args.eq([b"two words".as_slice(), b""]));
        assert_eq!(getcwd(&mut [0; 32]), Ok(b"/tools".as_slice()));
        assert!(start.environment().any(|entry| entry == b"SENT=passed"));
        assert!(start.environment().any(|entry| entry == b"OVER=prefix"));
        assert!(!start.environment().any(|entry| entry.starts_with(b"LOCAL=")));
        assert_eq!(fcntl(3, F_GETFD, 0), Ok(0));
        assert_eq!(fcntl(10, F_GETFD, 0), Err(EBADF));
        let mut data = [0; 32];
        let count = read(3, &mut data).unwrap();
        assert_eq!(&data[..count], b"guest input\n");
        for signal in [SIGINT, SIGTSTP, SIGTTIN, SIGTTOU] {
            assert!(sigaction(signal, None).unwrap().is_default());
        }
        write_all(1, b"exec state preserved\n").unwrap();
        return 31;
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

fn catalog_get<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> i32 {
    use core::{ffi::CStr, ptr};
    use dcpu32_user::{ffi::{catclose, catgets, catopen}, PATH_MAX};

    let Some(path) = args.next().filter(|path| path.len() < PATH_MAX && !path.contains(&0)) else {
        return 1;
    };
    let mut name = [0; PATH_MAX];
    name[..path.len()].copy_from_slice(path);
    let set = core::str::from_utf8(args.next().unwrap()).unwrap().parse().unwrap();
    let message = core::str::from_utf8(args.next().unwrap()).unwrap().parse().unwrap();
    let catalog = unsafe { catopen(name.as_ptr().cast(), 0) };
    if catalog == core::ptr::without_provenance_mut(usize::MAX) {
        return 1;
    }
    let text = catgets(catalog, set, message, ptr::null());
    if text.is_null() {
        assert_eq!(catclose(catalog), 0);
        return 2;
    }
    let text = unsafe { CStr::from_ptr(text) }.to_bytes();
    write_all(1, text).unwrap();
    write_all(1, b"\n").unwrap();
    assert_eq!(catclose(catalog), 0);
    0
}

fn check_deep_metadata(operation: &[u8]) {
    use dcpu32_user::{close, fstat, fstatat, mkdirat, open, openat, O_CREAT, O_DIRECTORY, O_RDONLY, O_WRONLY};

    let name = [b'd'; 220];
    let create = operation == b"create";
    let check = |info: dcpu32_user::stat::Stat| match operation {
        b"check" => assert_eq!((info.st_uid, info.st_gid), (3000, 3100)),
        b"check-mode" => assert_eq!(info.st_mode & 0o777, 0o750),
        _ => unreachable!(),
    };
    if create {
        mkdir(b"/tmp/deep-owner", 0o755).unwrap();
    }
    let mut directory = open(b"/tmp/deep-owner", O_RDONLY | O_DIRECTORY).unwrap();
    for _ in 0..6 {
        if create {
            mkdirat(directory, &name, 0o755).unwrap();
        }
        let child = openat(directory, &name, O_RDONLY | O_DIRECTORY, 0).unwrap();
        close(directory).unwrap();
        directory = child;
        if !create {
            check(fstat(directory).unwrap());
        }
    }
    if create {
        close(openat(directory, b"leaf", O_CREAT | O_WRONLY, 0o644).unwrap()).unwrap();
    } else {
        check(fstatat(directory, b"leaf", 0).unwrap());
    }
    close(directory).unwrap();
}
