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
    let mut buffer = [0; 23];
    let status_path = process_file(getpid().unwrap(), &mut buffer);
    let process_path = &status_path[..status_path.len() - b"/status".len()];
    let status = open(status_path, O_RDONLY).unwrap();
    let directory = open(process_path, O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(stat(b"/proc/shadow"), Err(ENOENT));
    assert_eq!(stat(b"/proc/self/status").unwrap().st_ino, fstat(status).unwrap().st_ino);
    let stats = open(b"/proc/self/stat", O_RDONLY).unwrap();
    let mut record = [0; 768];
    let size = read(stats, &mut record).unwrap();
    let stat_text = core::str::from_utf8(&record[..size]).unwrap().trim_end();
    let (pid, rest) = stat_text.split_once(" (").unwrap();
    assert_eq!(pid.parse::<u32>().unwrap(), getpid().unwrap());
    let (_, fields) = rest.rsplit_once(") ").unwrap();
    let mut values = fields.split_ascii_whitespace();
    assert!(matches!(values.next(), Some("R" | "S")));
    let mut numbers = [0i64; 53];
    for number in &mut numbers[4..] {
        *number = values.next().unwrap().parse().unwrap();
    }
    assert!(values.next().is_none());
    assert_eq!(numbers[4], i64::from(dcpu32_user::getppid().unwrap()));
    assert_eq!(numbers[5], i64::from(dcpu32_user::getpgid(0).unwrap()));
    assert_eq!(numbers[6], i64::from(dcpu32_user::getsid(0).unwrap()));
    assert_eq!(numbers[20], 1);
    assert!(numbers[24] > 0 && numbers[24] * 4096 <= numbers[23]);
    assert_eq!(numbers[49] - numbers[48], b"archive-posix-probe\0proc-probe\0".len() as i64);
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
