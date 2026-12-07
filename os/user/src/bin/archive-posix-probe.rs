//! Exercise the ordinary POSIX ABI with an isolated 9P archive.
#![no_std]
#![no_main]

use dcpu32_user::{
    access, close,
    dirent::{DirEntry, DT_DIR},
    dup, exit, fchdir, fork, fstat, fstatvfs, getcwd, getpid, lseek, open, openat, pipe, pread,
    read, read_dir, setuid, stat, statvfs, waitpid, write, EACCES, EBADF, ENOENT,
    O_DIRECTORY, O_RDONLY, O_WRONLY, SEEK_CUR, SEEK_SET, W_OK,
    statvfs::{ST_NOSUID, ST_RDONLY},
};

const EROFS: u32 = 30;

dcpu32_user::entry!(run);

fn run() -> i32 {
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    let shared_root = dup(root).unwrap();
    let tmp_inode = stat(b"/tmp").unwrap().st_ino;
    let dev_inode = stat(b"/dev").unwrap().st_ino;
    let sys_inode = stat(b"/sys").unwrap().st_ino;
    let proc_inode = stat(b"/proc").unwrap().st_ino;
    let mut entries = [DirEntry::EMPTY; 1];
    let mut after_proc = None;
    for name in [
        b".".as_slice(),
        b"..",
        b"bin",
        b"locked",
        b"data",
        b"alias",
        b"proc",
        b"sys",
        b"tmp",
        b"dev",
    ] {
        assert_eq!(read_dir(shared_root, &mut entries, 0), Ok(1));
        assert_eq!(entries[0].name(), name);
        match name {
            b"sys" => assert_eq!((entries[0].d_ino, entries[0].d_type), (sys_inode, DT_DIR)),
            b"tmp" => assert_eq!((entries[0].d_ino, entries[0].d_type), (tmp_inode, DT_DIR)),
            b"dev" => assert_eq!((entries[0].d_ino, entries[0].d_type), (dev_inode, DT_DIR)),
            b"proc" => {
                assert_eq!((entries[0].d_ino, entries[0].d_type), (proc_inode, DT_DIR));
                after_proc = Some(lseek(root, 0, SEEK_CUR).unwrap());
            }
            _ => (),
        }
    }
    assert_eq!(read_dir(root, &mut entries, 0), Ok(0));
    assert_eq!(lseek(root, 0, SEEK_SET), Ok(0));
    assert_eq!(read_dir(shared_root, &mut entries, 0), Ok(1));
    assert_eq!(entries[0].name(), b".");
    let after_proc = after_proc.unwrap();
    assert_eq!(lseek(root, after_proc, SEEK_SET), Ok(after_proc));
    assert_eq!(read_dir(shared_root, &mut entries, 0), Ok(1));
    assert_eq!((entries[0].name(), entries[0].d_ino), (b"sys".as_slice(), sys_inode));
    close(shared_root).unwrap();
    close(root).unwrap();

    check_device_volume();
    check_process_files();

    for _ in 0..24 {
        let fd = open(b"/alias", O_RDONLY).unwrap();
        assert_eq!(fstat(fd), stat(b"/data"));
        close(fd).unwrap();
    }

    let fd = open(b"/data", O_RDONLY).unwrap();
    let shared = dup(fd).unwrap();
    let mut byte = [0; 1];
    assert_eq!(read(fd, &mut byte), Ok(1));
    assert_eq!(byte, *b"a");
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(read(shared, &mut byte), Ok(1));
        assert_eq!(byte, *b"b");
        exit(0);
    }
    close(fd).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(read(shared, &mut byte), Ok(1));
    assert_eq!(byte, *b"c");
    close(shared).unwrap();

    let directory = open(b"/locked", O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(directory).unwrap();
    close(directory).unwrap();
    close(open(b"visible", O_RDONLY).unwrap()).unwrap();
    setuid(1000).unwrap();
    assert_eq!(open(b"visible", O_RDONLY), Err(EACCES));
    assert_eq!(open(b"/locked/visible", O_RDONLY), Err(EACCES));
    close(open(b"/alias", O_RDONLY).unwrap()).unwrap();

    let result = b"POSIX over 9P ok\n";
    i32::from(write(1, result) != Ok(result.len()))
}

fn check_device_volume() {
    let stats = statvfs(b"/dev").unwrap();
    assert_eq!(stats.f_fsid, stat(b"/dev").unwrap().st_dev);
    assert_eq!(stats.f_flag, ST_RDONLY | ST_NOSUID);
    assert_eq!((stats.f_blocks, stats.f_bfree, stats.f_ffree), (0, 0, 0));
    assert_eq!(fstatvfs(1), Ok(stats));
    assert_eq!(statvfs(b"/dev/tty"), Ok(stats));
    assert_eq!(statvfs(b"/dev/no-such-device"), Err(ENOENT));
    let tty = open(b"/dev/tty", O_RDONLY).unwrap();
    assert_eq!(fstatvfs(tty), Ok(stats));
    close(tty).unwrap();
    let null = open(b"/dev/null", O_WRONLY).unwrap();
    assert_eq!(fstatvfs(null), Ok(stats));
    assert_eq!(write(null, b"discard"), Ok(7));
    close(null).unwrap();
    assert_eq!(fstatvfs(null), Err(EBADF));

    let dir = open(b"/dev", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fstatvfs(dir), Ok(stats));
    let mut entry = [DirEntry::EMPTY; 1];
    let mut files = 1; // The root itself is included in f_files.
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        files += 1;
    }
    assert_eq!(stats.f_files, files);
    close(dir).unwrap();
}

fn check_process_files() {
    check_process_maps();
    check_minor_faults();
    check_wait_channel();
    let mut buffer = [0; 23];
    let status_path = process_file(getpid().unwrap(), &mut buffer);
    let process_path = &status_path[..status_path.len() - b"/status".len()];
    let status = open(status_path, O_RDONLY).unwrap();
    let directory = open(process_path, O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(stat(b"/proc/shadow"), Err(ENOENT));
    assert_eq!(stat(b"/proc/self/status").unwrap().st_ino, fstat(status).unwrap().st_ino);
    let stats = open(b"/proc/self/stat", O_RDONLY).unwrap();
    use dcpu32_user::signal::{signal_bit, sigaction, sigprocmask, raise, SigAction, SIGUSR1, SIGUSR2, SIG_BLOCK, SIG_SETMASK};
    extern "C" fn handled(_: i32) {}
    let usr1 = signal_bit(SIGUSR1).unwrap();
    let usr2 = signal_bit(SIGUSR2).unwrap();
    let old1 = sigaction(SIGUSR1, Some(SigAction::IGNORE)).unwrap();
    let old2 = sigaction(SIGUSR2, Some(SigAction::handler(handled, 0, 0))).unwrap();
    let old_mask = sigprocmask(SIG_BLOCK, Some(usr2)).unwrap();
    raise(SIGUSR2).unwrap();
    let (_, t0) = dcpu32_user::time::times().unwrap();
    let numbers = stat_fields(stats, "archive-posix-probe");
    let (elapsed, t1) = dcpu32_user::time::times().unwrap();
    assert_eq!(numbers[31] as u32 & usr2, usr2);
    assert_eq!(numbers[32] as u32, old_mask | usr2);
    assert_eq!(numbers[33] as u32 & usr1, usr1);
    assert_eq!(numbers[34] as u32 & usr2, usr2);
    sigprocmask(SIG_SETMASK, Some(old_mask)).unwrap();
    sigaction(SIGUSR2, Some(old2)).unwrap();
    sigaction(SIGUSR1, Some(old1)).unwrap();
    for (field, lo, hi) in [
        (14, t0.user, t1.user), (15, t0.system, t1.system),
        (16, t0.children_user, t1.children_user), (17, t0.children_system, t1.children_system),
    ] { assert!((i64::from(lo)..=i64::from(hi)).contains(&numbers[field])); }
    assert!(numbers[22] >= 0 && numbers[22] <= i64::from(elapsed));
    assert_eq!(numbers[25], i64::from(dcpu32_os_abi::RLIM_INFINITY));
    let nice = i64::from(dcpu32_user::resource::getpriority(dcpu32_os_abi::PRIO_PROCESS, 0).unwrap());
    assert_eq!((numbers[18], numbers[19]), (20 + nice, nice));
    assert_eq!((numbers[38], numbers[40], numbers[41], numbers[52]), (i64::from(dcpu32_user::signal::SIGCHLD), 0, 0, 0));
    if let Ok(group) = dcpu32_user::tcgetpgrp(0) {
        assert!(numbers[7] != 0);
        assert_eq!(numbers[8], i64::from(group));
    } else {
        assert_eq!((numbers[7], numbers[8]), (0, -1));
    }
    assert_eq!(numbers[1], i64::from(getpid().unwrap()));
    assert!(matches!(numbers[3] as u8, b'R' | b'S'));
    assert_eq!(numbers[9] & 0x40, 0);
    for field in [12, 13, 21, 29, 30, 35, 36, 37, 39, 42, 43, 44, 47] {
        assert_eq!(numbers[field], 0);
    }
    assert_eq!(numbers[4], i64::from(dcpu32_user::getppid().unwrap()));
    assert_eq!(numbers[5], i64::from(dcpu32_user::getpgid(0).unwrap()));
    assert_eq!(numbers[6], i64::from(dcpu32_user::getsid(0).unwrap()));
    assert_eq!(numbers[20], 1);
    assert!(numbers[24] > 0 && numbers[24] * 4096 <= numbers[23]);
    assert_eq!(numbers[49] - numbers[48], b"archive-posix-probe\0proc-probe\0".len() as i64);
    let function = check_process_files as *const () as usize as i64;
    assert!((numbers[26]..numbers[27]).contains(&function));
    assert!(numbers[45] >= numbers[26] && numbers[46] >= numbers[45]);
    assert!(numbers[28] > 0 && numbers[28] <= numbers[48]);
    assert_eq!(numbers[50], numbers[49]);
    assert_eq!(numbers[51] - numbers[50], b"PRIVATE=hidden\0".len() as i64);
    close(stats).unwrap();
    let cmdline = open(b"/proc/self/cmdline", O_RDONLY).unwrap();
    let mut argv = [0; 128];
    let length = read(cmdline, &mut argv).unwrap();
    assert_eq!(&argv[..length], b"archive-posix-probe\0proc-probe\0");
    assert_eq!(pread(cmdline, &mut argv[..4], 20), Ok(4));
    assert_eq!(&argv[..4], b"proc");
    close(cmdline).unwrap();
    let cpu = open(b"/proc/cpuinfo", O_RDONLY).unwrap();
    let mut info = [0; 96];
    let used = read(cpu, &mut info).unwrap();
    assert!(info[..used].windows(7).any(|s| s == b"DCPU-32"));
    close(cpu).unwrap();
    let memory = open(b"/proc/meminfo", O_RDONLY).unwrap();
    let used = read(memory, &mut info).unwrap();
    let mut lines = core::str::from_utf8(&info[..used]).unwrap().lines();
    let mut kib = |key| {
        let fields = lines.next().unwrap().strip_prefix(key).unwrap().trim();
        fields.strip_suffix(" kB").unwrap().trim().parse::<u32>().unwrap()
    };
    let total = kib("MemTotal:");
    let free = kib("MemFree:");
    assert!(free > 0 && free <= total);
    close(memory).unwrap();
    assert_ne!(fstat(status).unwrap().st_dev, stat(b"/").unwrap().st_dev);
    assert_eq!(fstatvfs(status).unwrap().f_flag & (ST_RDONLY | ST_NOSUID), ST_RDONLY | ST_NOSUID);
    assert_eq!(access(status_path, W_OK), Err(EROFS));
    let mut text = [0; 256];
    assert_eq!(pread(status, &mut text[..4], 0), Ok(4));
    assert_eq!(&text[..4], b"Name");
    let count = read(status, &mut text).unwrap();
    let field = &status_path[b"/proc/".len()..process_path.len()];
    assert!(text[..count].split(|&byte| byte == b'\n')
        .any(|line| line.strip_prefix(b"Pid:\t") == Some(field)));
    assert_eq!(read(status, &mut text), Ok(0));
    assert_eq!(lseek(status, 0, SEEK_SET), Ok(0));
    fchdir(directory).unwrap();
    let mut path = [0; 64];
    assert_eq!(getcwd(&mut path), Ok(process_path));
    dcpu32_user::chdir(b"../..").unwrap();
    assert_eq!(getcwd(&mut path), Ok(b"/".as_slice()));

    let (receive, send) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(send).unwrap();
        assert_eq!(read(receive, &mut [0; 1]), Ok(1));
        close(receive).unwrap();
        setuid(1000).unwrap();
        assert_eq!(stat(status_path), Err(ENOENT));
        assert_eq!(openat(directory, b"status", O_RDONLY, 0), Err(ENOENT));
        assert_eq!(fstat(status), Err(ENOENT));
        assert_eq!(fstatvfs(status), Err(ENOENT));
        assert_eq!(read(status, &mut text), Err(ENOENT));
        let mut entries = [DirEntry::EMPTY; 1];
        assert_eq!(read_dir(directory, &mut entries, 0), Err(ENOENT));
        let proc = open(b"/proc", O_RDONLY | O_DIRECTORY).unwrap();
        let mut buffer = [0; 23];
        let own = process_file(getpid().unwrap(), &mut buffer);
        assert_eq!(read_dir(proc, &mut entries, 0), Ok(1));
        let own_pid = &own[b"/proc/".len()..own.len() - b"/status".len()];
        assert_eq!(entries[0].name(), own_pid);
        for name in [b"self".as_slice(), b"cpuinfo", b"meminfo"] {
            assert_eq!(read_dir(proc, &mut entries, 0), Ok(1));
            assert_eq!(entries[0].name(), name);
        }
        let mut link = [0; 16];
        let n = dcpu32_user::readlink(b"/proc/self", &mut link).unwrap();
        assert_eq!(&link[..n], own_pid);
        assert_eq!(read_dir(proc, &mut entries, 0), Ok(0));
        close(proc).unwrap();
        let own = open(own, O_RDONLY).unwrap();
        let count = read(own, &mut text).unwrap();
        assert!(text[..count].split(|&byte| byte == b'\n').any(|line| line == b"Uid:\t1000\t1000"));
        close(own).unwrap();
        exit(0);
    }

    close(receive).unwrap();
    let mut buffer = [0; 23];
    let old_child_path = process_file(child as u32, &mut buffer);
    let old_child = open(old_child_path, O_RDONLY).unwrap();
    assert_eq!(write(send, b"x"), Ok(1));
    close(send).unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(read(old_child, &mut text), Err(ENOENT));

    let replacement = fork().unwrap();
    if replacement == 0 {
        exit(0);
    }
    assert_ne!(child, replacement);
    assert_eq!(dcpu32_os_abi::task_slot(child as u32), dcpu32_os_abi::task_slot(replacement as u32));
    assert_eq!(stat(old_child_path), Err(ENOENT));
    assert_eq!(fstat(old_child), Err(ENOENT));
    assert_eq!(waitpid(replacement, 0), Ok((replacement, 0)));
    close(old_child).unwrap();
    close(directory).unwrap();
    close(status).unwrap();
}

fn stat_fields(fd: i32, expected_command: &str) -> [i64; 53] {
    let mut buffer = [0; 768];
    let mut used = 0;
    while !buffer[..used].ends_with(b"\n") {
        let count = read(fd, &mut buffer[used..]).unwrap();
        assert!(count > 0);
        used += count;
    }
    let text = core::str::from_utf8(&buffer[..used]).unwrap();
    let (pid, rest) = text.split_once(" (").unwrap();
    let (command, tail) = rest.rsplit_once(") ").unwrap();
    assert_eq!(command, expected_command);
    let mut fields = tail.split_ascii_whitespace();
    let mut numbers = [0; 53];
    numbers[1] = pid.parse().unwrap();
    numbers[3] = i64::from(fields.next().unwrap().as_bytes()[0]);
    for value in &mut numbers[4..] { *value = fields.next().unwrap().parse().unwrap(); }
    assert!(fields.next().is_none());
    numbers
}

fn read_stat(path: &[u8]) -> [i64; 53] {
    let fd = open(path, O_RDONLY).unwrap();
    let result = stat_fields(fd, "archive-posix-probe");
    close(fd).unwrap();
    result
}

fn own_faults() -> [i64; 2] {
    read_stat(b"/proc/self/stat")[10..12].try_into().unwrap()
}

fn check_wait_channel() {
    use dcpu32_user::{pthread, seteuid, setresuid, signal::{kill, raise, SIGCONT, SIGSTOP}, WUNTRACED};
    unsafe extern "C" fn waiter(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
        let mut byte = [0];
        let _ = read(arg.addr() as i32, &mut byte);
        core::ptr::null_mut()
    }
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        setresuid(1000, 1001, 1001).unwrap();
        raise(SIGSTOP).unwrap();
        let thread = unsafe { pthread::create(waiter, (reader as usize) as *mut _, false) }.unwrap();
        raise(SIGSTOP).unwrap();
        assert_eq!(pthread::thread_join(thread), Ok(0));
        exit(0);
    }
    let mut buffer = [0; 23];
    let status = process_file(child as u32, &mut buffer);
    let path = &status[..status.len() - 2];
    let stopped = (SIGSTOP << 8) | 0x7f;
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, stopped)));
    let fields = read_stat(path);
    assert_eq!((fields[9] & 0x40, fields[20], fields[35]), (0x40, 1, 1));
    assert!(fields[26] > 1 && fields[27] > fields[26] && fields[28] > 1);
    seteuid(1000).unwrap();
    let hidden = read_stat(path);
    assert_eq!((hidden[26], hidden[27]), (1, 1));
    for field in [28, 35, 45, 46, 47, 48, 49, 50, 51, 52] { assert_eq!(hidden[field], 0); }
    seteuid(0).unwrap();
    kill(child, SIGCONT).unwrap();
    assert_eq!(waitpid(child, WUNTRACED), Ok((child, stopped)));
    let fields = read_stat(path);
    assert_eq!((fields[20], fields[35]), (2, 0));
    kill(child, SIGCONT).unwrap();
    write(writer, b"!").unwrap();
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(reader).unwrap();
    close(writer).unwrap();
}

fn check_minor_faults() {
    use dcpu32_user::{dup2, execve, ftruncate, memfd::memfd_create, vm::*};
    let fd = memfd_create(b"proc-stat", 0).unwrap();
    let page = PAGE_SIZE as usize;
    ftruncate(fd, page as i64).unwrap();
    let ptr = unsafe { mmap(core::ptr::null_mut(), page, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0) }.unwrap();
    let before = own_faults();
    unsafe { ptr.write_volatile(1); ptr.write_volatile(2); }
    assert_eq!(own_faults(), [before[0] + 1, before[1]]);
    msync(ptr, page, MS_SYNC).unwrap();
    let (reader, writer) = pipe().unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(own_faults(), [0, 0]);
        unsafe { ptr.write_volatile(3); }
        assert_eq!(own_faults(), [1, 0]);
        close(reader).unwrap();
        dup2(writer, 1).unwrap();
        close(writer).unwrap();
        execve(b"/bin/cat", &[b"cat", b"/proc/self/stat"], &[]).unwrap();
    }
    close(writer).unwrap();
    let fields = stat_fields(reader, "cat");
    assert_eq!((fields[9] & 0x40, fields[10], fields[11], fields[35]), (0, 1, 0, 0));
    close(reader).unwrap();
    assert_eq!(own_faults()[1], before[1]);
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(own_faults(), [before[0] + 1, before[1] + 1]);
    unsafe { munmap(ptr, page) }.unwrap();
    close(fd).unwrap();
}

fn check_process_maps() {
    use dcpu32_user::vm::*;
    let page = PAGE_SIZE as usize;
    let base = unsafe {
        mmap(core::ptr::null_mut(), 3 * page, PROT_READ | PROT_WRITE,
             MAP_PRIVATE | MAP_ANONYMOUS, -1, 0).unwrap()
    };
    unsafe { mprotect(base.add(page), page, PROT_NONE).unwrap() };
    let fd = open(b"/proc/self/maps", O_RDONLY).unwrap();
    let mut buffer = [0; 320];
    let mut used = 0;
    let mut seen = [false; 3];
    loop {
        let n = read(fd, &mut buffer[used..]).unwrap();
        if n == 0 { break; }
        used += n;
        let mut start = 0;
        while let Some(end) = buffer[start..used].iter().position(|&b| b == b'\n') {
            let line = core::str::from_utf8(&buffer[start..start + end]).unwrap();
            let mut fields = line.split_ascii_whitespace();
            let (lo, hi) = fields.next().unwrap().split_once('-').unwrap();
            let lo = u64::from_str_radix(lo, 16).unwrap();
            let hi = u64::from_str_radix(hi, 16).unwrap();
            let rights = fields.next().unwrap();
            for (i, flag) in seen.iter_mut().enumerate() {
                let addr = base as usize as u64 + (i * page) as u64;
                if lo <= addr && addr < hi {
                    assert_eq!(rights, if i == 1 { "---p" } else { "rw-p" });
                    *flag = true;
                }
            }
            start += end + 1;
        }
        buffer.copy_within(start..used, 0);
        used -= start;
        assert!(used < buffer.len());
    }
    assert_eq!(used, 0);
    assert_eq!(seen, [true; 3]);
    close(fd).unwrap();
    unsafe { munmap(base, 3 * page).unwrap() };
}

fn process_file(pid: u32, buffer: &mut [u8; 23]) -> &[u8] {
    buffer[16..].copy_from_slice(b"/status");
    let mut start = 16;
    let mut rest = pid;
    loop {
        start -= 1;
        buffer[start] = b'0' + (rest % 10) as u8;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    start -= b"/proc/".len();
    buffer[start..start + b"/proc/".len()].copy_from_slice(b"/proc/");
    &buffer[start..]
}
