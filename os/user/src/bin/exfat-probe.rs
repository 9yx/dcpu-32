#![no_std]
#![no_main]

use dcpu32_user::dirent::DirEntry;
use dcpu32_guest::{Args, StartBlock};
use dcpu32_user::stat::{Timespec, S_IFLNK, S_IFMT};
use dcpu32_user::statvfs::{ST_NOSUID, ST_RDONLY};
#[path = "probes/file_allocation.rs"]
mod file_allocation;
#[path = "probes/file_size.rs"]
mod file_size;
use dcpu32_user::{
    chmod, chown, close, dup, execve, exit, fchdir, fchmod, fdatasync, fork, fstat, fstatvfs,
    fsync, ftruncate, futimens, getcwd, geteuid, lchown, link, linkat, lseek, lstat, mkdir, open,
    open_mode, openat, pread, pwrite, read, read_dir, readlink, rename, renameat, rmdir, seteuid,
    setuid, stat, statvfs, symlink, unlink, utimensat, waitpid, write, AT_FDCWD,
    AT_SYMLINK_NOFOLLOW, CWD_MAX, EACCES, EBADF, ELOOP, ENOENT, EXDEV, O_APPEND, O_CREAT,
    O_DIRECTORY, O_DSYNC, O_EXCL, O_NOFOLLOW, O_RDONLY, O_RDWR, O_RSYNC, O_SYNC, O_TRUNC,
    O_WRONLY, SEEK_SET,
};

const EROFS: u32 = 30;

#[unsafe(no_mangle)]
extern "C" fn _start(start: *const StartBlock) -> ! {
    if let Some(start) = unsafe { start.as_ref() } {
        let args = unsafe { Args::from_start(start) }.unwrap();
        match args.get(1) {
            Some(b"--proc") => {
                check_process_mount();
                write(1, b"exFAT /proc overlay ok\n").unwrap();
                exit(0);
            }
            Some(b"--map") => {
                if stat(b"/storage/data/hello").is_ok() {
                    check_shared_mapping(b"/storage/data/map-source", b"/storage/data/map-renamed");
                } else {
                    check_shared_mapping(b"/map-source", b"/map-renamed");
                }
                write(1, b"exFAT coherent shared mappings ok\n").unwrap();
                exit(0);
            }
            Some(b"--map-write") => check_mapped_writeback(MappedSync::from_arg(args.get(2))),
            Some(b"--fifo-create" | b"--fifo-reopen") => {
                check_fifo(args.get(1) == Some(b"--fifo-create".as_slice()));
                write(1, b"exFAT FIFO ok\n").unwrap();
                exit(0);
            }
            Some(b"--socket-source" | b"--socket-link" | b"--socket-reopen") => {
                check_socket(args.get(1).unwrap());
                write(1, b"exFAT special nodes ok\n").unwrap();
                exit(0);
            }
            Some(b"--read-times" | b"--read-times-reopen") => {
                check_read_times(args.get(1) == Some(b"--read-times".as_slice()));
                write(1, b"exFAT read timestamps ok\n").unwrap();
                exit(0);
            }
            Some(b"--seek-regions") => {
                check_seek_regions();
                write(1, b"exFAT seek regions ok\n").unwrap();
                exit(0);
            }
            Some(b"--copy-source" | b"--copy-check") => {
                check_sparse_copy(args.get(1) == Some(b"--copy-source".as_slice()));
                write(1, b"exFAT sparse copy ok\n").unwrap();
                exit(0);
            }
            Some(b"--link-times") => {
                check_link_times();
                write(1, b"exFAT link timestamps ok\n").unwrap();
                exit(0);
            }
            Some(b"--dir-times") => {
                check_directory_read_times();
                write(1, b"exFAT directory timestamps ok\n").unwrap();
                exit(0);
            }
            Some(b"--map-verify") => {
                let reader = open(mapped_durable_path(), O_RDONLY).unwrap();
                check_mapped_contents(reader, MappedSync::from_arg(args.get(2)).data_only());
                write(1, b"exFAT mapped contents survived reboot\n").unwrap();
                exit(0);
            }
            Some(b"--allocate" | b"--allocate-verify") => {
                let path = if stat(b"/storage/data/hello").is_ok() {
                    b"/storage/data/reserved".as_slice()
                } else {
                    b"/reserved".as_slice()
                };
                if args.get(1) == Some(b"--allocate".as_slice()) {
                    file_allocation::create(path);
                } else {
                    file_allocation::verify(path);
                }
                write(1, b"exFAT reservation ok\n").unwrap();
                exit(0);
            }
            _ => (),
        }
    }
    exit(run())
}

fn check_process_mount() {
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    let root_stat = fstat(root).unwrap();
    assert!(root_stat.st_size > 0);
    assert_eq!(stat(b"/"), Ok(root_stat));
    assert_eq!(stat(b"/."), Ok(root_stat));

    let proc = stat(b"/proc").unwrap();
    assert_eq!(stat(b"/PrOc"), Ok(proc));
    assert_ne!(proc.st_dev, stat(b"/").unwrap().st_dev);
    assert_eq!(statvfs(b"/PrOc").unwrap().f_flag & (ST_RDONLY | ST_NOSUID), ST_RDONLY | ST_NOSUID);
    let file = open(b"/PROC/1/status", O_RDONLY).unwrap();
    let mut name = [0; 5];
    assert_eq!(read(file, &mut name), Ok(5));
    assert_eq!(&name, b"Name:");
    close(file).unwrap();

    let mut entry = [DirEntry::EMPTY; 1];
    let processes = open(b"/PROC", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(read_dir(processes, &mut entry, 0), Ok(1));
    assert_eq!(entry[0].name(), b"1");
    close(processes).unwrap();

    let mut count = 0;
    while read_dir(root, &mut entry, 0).unwrap() == 1 {
        if entry[0].name().eq_ignore_ascii_case(b"proc") {
            assert_eq!(entry[0].name(), b"proc");
            assert_eq!(entry[0].d_ino, proc.st_ino);
            count += 1;
        }
    }
    assert_eq!(count, 1);
    close(root).unwrap();

    let busy = Err(dcpu32_user::EBUSY);
    assert_eq!(rmdir(b"/pRoC"), busy);
    assert_eq!(rename(b"/PrOc", b"/proc-moved"), busy);
    mkdir(b"/proc-other", 0o755).unwrap();
    assert_eq!(rename(b"/proc-other", b"/PRoC"), busy);
    rmdir(b"/proc-other").unwrap();
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes())
                .map(|_| ())
                .map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

fn run() -> i32 {
    for (marker, root) in [
        (b"/deep-create-probe".as_slice(), b"/".as_slice()),
        (b"/storage/data/deep-create-probe", b"/storage/data"),
    ] {
        if stat(marker).is_ok() {
            return check_deep_create(root);
        }
    }
    if let Ok(metadata) = stat(b"/texfat-meta") {
        return check_texfat_metadata(metadata.st_uid);
    }
    for marker in [b"/nosuid-test".as_slice(), b"/storage/data/nosuid-test"] {
        if let Ok(fd) = open(marker, O_RDONLY) {
            close(fd).unwrap();
            return i32::from(geteuid() != Ok(1000));
        }
    }
    if let Ok(file) = open(b"/storage/data/hello", O_RDONLY) {
        close(file).unwrap();
        return check_placed_mount();
    }
    let space = statvfs(b"/").unwrap();
    let existing = open(b"/hello", O_RDONLY).unwrap();
    assert_eq!(fstatvfs(existing), Ok(space));
    close(existing).unwrap();
    assert_eq!(statvfs(b"/missing"), Err(ENOENT));
    assert_eq!(fstatvfs(-1), Err(EBADF));
    assert_eq!(space.f_bsize, space.f_frsize);
    assert!(space.f_blocks > space.f_bfree && space.f_bfree > 0);
    assert_eq!(space.f_namemax, dcpu32_user::dirent::NAME_MAX as u32);
    let name_limit = dcpu32_user::config::PC_NAME_MAX;
    assert_eq!(dcpu32_user::config::pathconf(b"/", name_limit), Ok(Some(space.f_namemax as i32)));
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(dcpu32_user::config::fpathconf(root, name_limit), Ok(Some(space.f_namemax as i32)));
    check_link_limit(b"/", root);
    {
        use dcpu32_user::config::{fpathconf, PC_2_SYMLINKS, PC_FILESIZEBITS, PC_SYMLINK_MAX, PC_TIMESTAMP_RESOLUTION};
        let bytes = space.f_blocks * u64::from(space.f_frsize);
        let width = (u64::BITS - bytes.leading_zeros() + 1) as i32;
        assert_eq!(fpathconf(root, PC_FILESIZEBITS), Ok(Some(width)));
        assert_eq!(fpathconf(root, PC_2_SYMLINKS), Ok(Some(i32::from(space.f_flag & ST_RDONLY == 0))));
        assert_eq!(fpathconf(root, PC_SYMLINK_MAX), Ok(Some(1023)));
        assert_eq!(fpathconf(root, PC_TIMESTAMP_RESOLUTION), Ok(Some(2_000_000_000)));
    }
    close(root).unwrap();
    assert_ne!(space.f_flag & ST_NOSUID, 0);
    if space.f_flag & ST_RDONLY != 0 {
        if let Ok(link) = lstat(b"/persistent-link") {
            assert_eq!(
                (link.st_mode & S_IFMT, link.st_uid, link.st_gid),
                (S_IFLNK, 1002, 112)
            );
            let owner = stat(b"/persistent-link").unwrap();
            let hardlink = stat(b"/persistent-hardlink").unwrap();
            assert_eq!(hardlink.st_ino, owner.st_ino);
            assert_eq!(hardlink.st_nlink, 2);
            assert_eq!(hardlink.st_mode & 0o7777, 0o640);
            assert_eq!(hardlink.st_mtim.tv_sec, 315_532_800);
            assert!(hardlink.st_ctim.tv_sec > hardlink.st_mtim.tv_sec);
            assert_eq!((owner.st_uid, owner.st_gid), (1000, 111));
            check_link_access(b"/persistent-link", b"/hello", b"hello", false);
            check_directory_access(b"/bin", false, false);
        }
        write(1, b"exFAT statvfs read-only ok\n").unwrap();
        return 0;
    }
    if let Ok(trigger) = open(b"/crash-test", O_RDONLY) {
        close(trigger).unwrap();
        return crash_probe();
    }
    mkdir(b"/work", 0o755).unwrap();
    mkdir(b"/destination", 0o755).unwrap();
    assert_eq!(statvfs(b"/").unwrap().f_bfree, space.f_bfree - 2);
    let work = open(b"/work", O_RDONLY | O_DIRECTORY).unwrap();
    let destination = open(b"/destination", O_RDONLY | O_DIRECTORY).unwrap();
    let old_time = Timespec::new(315_532_800, 0);
    futimens(work, Some([old_time; 2])).unwrap();
    file_size::check(b"/file-size-limit");
    let file = openat(work, b"Source", O_RDWR | O_CREAT | O_EXCL, 0o644).unwrap();
    assert!(fstat(work).unwrap().st_mtim.tv_sec > old_time.tv_sec);
    assert_eq!(fstat(file).unwrap().st_mode & 0o7777, 0o644);
    assert_eq!(write(file, b"abc"), Ok(3));
    let alias = dup(file).unwrap();
    assert_eq!(lseek(alias, 0, SEEK_SET), Ok(0));
    let child = fork().unwrap();
    if child == 0 {
        let mut byte = [0];
        assert_eq!(read(alias, &mut byte), Ok(1));
        assert_eq!(byte, [b'a']);
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let mut byte = [0];
    assert_eq!(read(file, &mut byte), Ok(1));
    assert_eq!(byte, [b'b']);
    close(alias).unwrap();
    let appended = openat(work, b"source", O_WRONLY | O_APPEND, 0).unwrap();
    assert_eq!(lseek(appended, 0, SEEK_SET), Ok(0));
    assert_eq!(write(appended, b"d"), Ok(1));
    assert_eq!(pread(file, &mut byte, 3), Ok(1));
    assert_eq!(byte, [b'd']);
    close(appended).unwrap();
    assert_eq!(pwrite(file, b"!", 513), Ok(1));
    assert_eq!(ftruncate(file, 515), Ok(()));
    assert_eq!(fsync(file), Ok(()));
    let mut tail = [0xcc; 3];
    assert_eq!(pread(file, &mut tail, 512), Ok(3));
    assert_eq!(tail, [0, b'!', 0]);
    assert_eq!(fstat(file).unwrap().st_size, 515);
    let time = Timespec::new(951_782_401, 987_654_321);
    futimens(file, Some([time, time])).unwrap();
    let metadata = fstat(file).unwrap();
    assert_eq!(metadata.st_atim, Timespec::new(time.tv_sec - 1, 0));
    assert_eq!(metadata.st_mtim, Timespec::new(time.tv_sec, 980_000_000));
    assert!(metadata.st_ctim.tv_sec > metadata.st_mtim.tv_sec);
    fchmod(file, 0o555).unwrap();
    assert_eq!(fstat(file).unwrap().st_mode & 0o777, 0o555);
    assert_eq!(pwrite(file, b"a", 0), Ok(1));
    fchmod(file, 0o755).unwrap();

    let old = open_mode(b"/destination/file", O_RDWR | O_CREAT, 0o644).unwrap();
    assert_eq!(write(old, b"old"), Ok(3));
    let inode = fstat(file).unwrap().st_ino;
    renameat(work, b"SOURCE", destination, b"File").unwrap();
    assert_eq!(fstat(old).unwrap().st_nlink, 0);
    let mut previous = [0; 3];
    assert_eq!(pread(old, &mut previous, 0), Ok(3));
    assert_eq!(&previous, b"old");
    assert_eq!(fstat(file).unwrap().st_ino, inode);
    close(old).unwrap();

    fchdir(destination).unwrap();
    rename(b"/destination", b"/moved").unwrap();
    let mut cwd = [0; CWD_MAX];
    assert_eq!(getcwd(&mut cwd), Ok(b"/moved".as_slice()));
    let reopened = openat(destination, b"FILE", O_RDONLY, 0).unwrap();
    assert_eq!(fstat(reopened).unwrap().st_ino, inode);
    close(reopened).unwrap();
    assert_eq!(rename(b"/moved/file", b"/tmp/file"), Err(EXDEV));
    seteuid(1000).unwrap();
    assert_eq!(open(b"/moved/File", O_WRONLY), Err(EACCES));
    seteuid(0).unwrap();

    link(b"/moved/file", b"/work/alias").unwrap();
    let through_alias = open(b"/work/alias", O_RDWR).unwrap();
    assert_eq!(fstat(through_alias).unwrap().st_ino, inode);
    assert_eq!(fstat(file).unwrap().st_nlink, 2);
    assert_eq!(pwrite(through_alias, b"s", 0), Ok(1));
    assert_eq!(pread(file, &mut byte, 0), Ok(1));
    assert_eq!(byte, [b's']);
    close(through_alias).unwrap();
    rename(b"/work/alias", b"/moved/file").unwrap();
    assert_eq!(stat(b"/work/alias").unwrap().st_nlink, 2);
    unlink(b"/work/alias").unwrap();
    assert_eq!(fstat(file).unwrap().st_nlink, 1);
    unlink(b"/moved/file").unwrap();
    assert_eq!(open(b"/moved/file", O_RDONLY), Err(ENOENT));
    assert_eq!(fstat(file).unwrap().st_nlink, 0);
    assert_eq!(pwrite(file, b"z", 0), Ok(1));
    assert_eq!(fdatasync(file), Ok(()));
    assert_eq!(pread(file, &mut byte, 0), Ok(1));
    assert_eq!(byte, [b'z']);
    close(file).unwrap();
    close(work).unwrap();
    close(destination).unwrap();
    dcpu32_user::chdir(b"/").unwrap();
    chown(b"/hello", 1000, 111).unwrap();
    chmod(b"/hello", 0o640).unwrap();
    let hello = open(b"/hello", O_RDONLY).unwrap();
    futimens(hello, Some([old_time; 2])).unwrap();
    close(hello).unwrap();
    link(b"/hello", b"/persistent-hardlink").unwrap();
    symlink(b"hello", b"/link-before-rename").unwrap();
    lchown(b"/link-before-rename", 1002, 112).unwrap();
    rename(b"/link-before-rename", b"/persistent-link").unwrap();
    check_link_access(b"/persistent-link", b"/hello", b"hello", true);
    assert_eq!(lstat(b"/persistent-link").unwrap().st_uid, 1002);
    assert_eq!(stat(b"/persistent-link").unwrap().st_uid, 1000);
    assert_eq!(open(b"/persistent-link", O_NOFOLLOW | O_RDONLY), Err(ELOOP));
    let target = open(b"/persistent-link", O_RDONLY).unwrap();
    assert_eq!(read(target, &mut byte), Ok(1));
    assert_eq!(byte, [b'i']);
    close(target).unwrap();
    chown(b"/work", 1000, 111).unwrap();
    chmod(b"/work", 0o2750).unwrap();
    seteuid(1000).unwrap();
    let owned = open(b"/hello", O_WRONLY).unwrap();
    close(owned).unwrap();
    let created = open_mode(b"/work/as-user", O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
    let created_stat = fstat(created).unwrap();
    assert_eq!((created_stat.st_uid, created_stat.st_gid), (1000, 111));
    close(created).unwrap();
    mkdir(b"/work/dir-as-user", 0o755).unwrap();
    let subdir = stat(b"/work/dir-as-user").unwrap();
    assert_eq!(
        (subdir.st_uid, subdir.st_gid, subdir.st_mode & 0o7777),
        (1000, 111, 0o2755)
    );
    symlink(b"as-user", b"/work/link-as-user").unwrap();
    assert_eq!(lstat(b"/work/link-as-user").unwrap().st_uid, 1000);
    unlink(b"/work/link-as-user").unwrap();
    unlink(b"/work/as-user").unwrap();
    rmdir(b"/work/dir-as-user").unwrap();
    seteuid(0).unwrap();
    check_long_names();
    rmdir(b"/work").unwrap();
    rmdir(b"/moved").unwrap();
    check_nosuid(b"/bin/exfat-probe", b"/nosuid-test", false);
    check_directory_access(b"/bin", false, true);
    let message = b"exFAT POSIX descriptors and namespace ok\n";
    assert_eq!(write(1, message), Ok(message.len()));
    0
}

fn check_shared_mapping(path: &[u8], renamed: &[u8]) {
    use core::ptr;
    use dcpu32_user::vm::{mmap, mprotect, msync, munmap, MAP_SHARED, MS_ASYNC, MS_SYNC, PROT_READ, PROT_WRITE};
    use dcpu32_user::ENOMEM;
    const PAGE: usize = dcpu32_os_abi::vm::PAGE_SIZE as usize;
    const OFFSET: i64 = PAGE as i64;

    let writer = open_mode(path, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    assert_eq!(pwrite(writer, b"Abcd", OFFSET + 1), Ok(4));
    let reader = open(path, O_RDONLY).unwrap();
    let map = |fd, length, offset| unsafe { mmap(ptr::null_mut(), length, PROT_READ, MAP_SHARED, fd, offset) };
    let first = map(reader, PAGE * 2, 0).unwrap();
    let second = map(writer, PAGE, OFFSET).unwrap();
    assert_eq!(unsafe { mprotect(first, PAGE, PROT_READ | PROT_WRITE) }, Err(EACCES));
    unsafe { mprotect(second, PAGE, PROT_READ | PROT_WRITE).unwrap() };
    assert_eq!(unsafe {
        mmap(ptr::null_mut(), PAGE, PROT_READ | PROT_WRITE, MAP_SHARED, reader, OFFSET)
    }, Err(EACCES));
    assert_eq!(unsafe { first.add(PAGE + 1).read_volatile() }, b'A');
    assert_eq!(unsafe { second.add(1).read_volatile() }, b'A');

    rename(path, renamed).unwrap();
    assert_eq!(pwrite(writer, b"Z", OFFSET + 1), Ok(1));
    assert_eq!(unsafe { first.add(PAGE + 1).read_volatile() }, b'Z');
    assert_eq!(unsafe { second.add(1).read_volatile() }, b'Z');
    let mut data = [0; 4];
    assert_eq!(pread(reader, &mut data, OFFSET + 1), Ok(4));
    assert_eq!(&data, b"Zbcd");
    assert_eq!(msync(second, PAGE, MS_SYNC), Ok(()));

    unsafe { second.add(3).write_volatile(b'!') };
    ftruncate(writer, OFFSET + 2).unwrap();
    assert_eq!(msync(second, PAGE, MS_SYNC), Ok(()));
    assert_eq!(fstat(reader).unwrap().st_size, OFFSET + 2);
    ftruncate(writer, OFFSET + 5).unwrap();
    assert_eq!(pread(reader, &mut data, OFFSET + 1), Ok(4));
    assert_eq!(&data, b"Z\0\0\0");
    assert_eq!(unsafe { second.add(2).read_volatile() }, 0);

    // Growth beyond the original RAM window takes effect on disk. A latest
    // mapping fits after the old two aliases release the window.
    let beyond_window = (2 * PAGE + 3) as i64;
    assert_eq!(pwrite(writer, b"Q", beyond_window), Ok(1));
    assert_eq!(pread(reader, &mut data[..1], beyond_window), Ok(1));
    assert_eq!(data[0], b'Q');
    assert_eq!(map(reader, PAGE, 2 * OFFSET), Err(ENOMEM));
    unsafe { second.add(1).write_volatile(b'Y') };
    assert_eq!(pread(reader, &mut data[..1], OFFSET + 1), Ok(1));
    assert_eq!(data[0], b'Y');
    assert_eq!(msync(second, PAGE, MS_ASYNC), Ok(()));
    unsafe {
        munmap(first, PAGE * 2).unwrap();
        munmap(second, PAGE).unwrap();
    }
    let latest = map(reader, PAGE, 2 * OFFSET).unwrap();
    assert_eq!(unsafe { latest.add(3).read_volatile() }, b'Q');
    assert_eq!(pread(reader, &mut data[..1], OFFSET + 1), Ok(1));
    assert_eq!(data[0], b'Y');
    close(writer).unwrap();
    close(reader).unwrap();
    unlink(renamed).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(unsafe { latest.add(3).read_volatile() }, b'Q');
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(unsafe { latest.add(3).read_volatile() }, b'Q');
    unsafe { munmap(latest, PAGE).unwrap() };
}

fn check_socket(operation: &[u8]) {
    use dcpu32_user::{
        dirent::{DT_BLK, DT_CHR, DT_SOCK},
        fstatat, mknodat, unlinkat,
        socket::{accept, bind, connect, listen, socket, UnixAddress, AF_UNIX, SOCK_STREAM},
        stat::{S_IFBLK, S_IFCHR, S_IFSOCK},
        ECONNREFUSED, ENXIO, ESPIPE,
    };

    let mounted = stat(b"/storage/data/hello").is_ok();
    let (source_dir, source, copy_dir, copy) = if mounted {
        (&b"/storage/data/socket-source"[..], &b"/storage/data/socket-source/endpoint"[..],
         &b"/storage/data/socket-copy"[..], &b"/storage/data/socket-copy/endpoint"[..])
    } else {
        (&b"/socket-source"[..], &b"/socket-source/endpoint"[..],
         &b"/socket-copy"[..], &b"/socket-copy/endpoint"[..])
    };
    let null = lstat(b"/dev/null").unwrap();
    let entropy = lstat(b"/dev/urandom").unwrap();
    let devices = [(b"char".as_slice(), S_IFCHR, null.st_rdev),
                   (b"random".as_slice(), S_IFCHR, entropy.st_rdev),
                   (b"unknown".as_slice(), S_IFCHR, 0x1234_5678),
                   (b"block".as_slice(), S_IFBLK, 0xffff_ffff)];
    let original = UnixAddress::new(source).unwrap();
    if operation == b"--socket-source" {
        mkdir(source_dir, 0o755).unwrap();
        let server = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
        bind(server, &original).unwrap();
        chmod(source, 0o760).unwrap();
        listen(server, 1).unwrap();
        let client = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
        connect(client, &original).unwrap();
        let (accepted, _) = accept(server).unwrap();
        close(accepted).unwrap();
        close(client).unwrap();
        close(server).unwrap();
        let directory = open(source_dir, O_RDONLY | O_DIRECTORY).unwrap();
        seteuid(1000).unwrap();
        assert_eq!(mknodat(directory, b"char", S_IFCHR | 0o640, devices[0].2), Err(dcpu32_user::EPERM));
        seteuid(0).unwrap();
        for (name, kind, number) in devices {
            mknodat(directory, name, kind | 0o640, number).unwrap();
        }
        close(directory).unwrap();
        return;
    }

    let directory = open(copy_dir, O_RDONLY | O_DIRECTORY).unwrap();
    if operation == b"--socket-link" {
        linkat(directory, b"endpoint", directory, b"alias", 0).unwrap();
        linkat(directory, b"block", directory, b"block-alias", 0).unwrap();
        let held = openat(directory, b"char", O_RDWR, 0).unwrap();
        renameat(directory, b"char", directory, b"char-renamed").unwrap();
        let info = fstat(held).unwrap();
        assert_eq!(fstatat(directory, b"char-renamed", 0).unwrap().st_ino, info.st_ino);
        fchmod(held, 0o600).unwrap();
        assert_eq!(fstatat(directory, b"char-renamed", 0).unwrap().st_mode, S_IFCHR | 0o600);
        fchmod(held, 0o640).unwrap();
        close(held).unwrap();

        mknodat(directory, b"held", S_IFCHR | 0o640, null.st_rdev).unwrap();
        let before = openat(directory, b"held", O_RDWR, 0).unwrap();
        let inode = fstat(before).unwrap().st_ino;
        let after = dup(before).unwrap();
        close(before).unwrap();
        unlinkat(directory, b"held", 0).unwrap();
        let replaced = openat(directory, b"held", O_WRONLY | O_CREAT | O_EXCL, 0o600).unwrap();
        assert_ne!(fstat(replaced).unwrap().st_ino, inode);
        close(replaced).unwrap();
        let removed = fstat(after).unwrap();
        assert_eq!((removed.st_ino, removed.st_nlink, removed.st_rdev), (inode, 0, null.st_rdev));
        assert_eq!(write(after, b"discard"), Ok(7));
        assert_eq!(read(after, &mut [0; 8]), Ok(0));
        close(after).unwrap();
    }
    let info = fstatat(directory, b"endpoint", 0).unwrap();
    assert_eq!(info.st_mode, S_IFSOCK | 0o760);
    assert_eq!(info.st_size, 0);
    assert_eq!(info.st_nlink, 2);
    assert_ne!(info.st_ino, lstat(source).unwrap().st_ino);
    assert_eq!(fstatat(directory, b"alias", 0).unwrap().st_ino, info.st_ino);
    assert_eq!(open(copy, O_RDONLY), Err(ENXIO));
    for (name, kind, number) in devices {
        let target = if name == b"char" { b"char-renamed".as_slice() } else { name };
        let stat = fstatat(directory, target, 0).unwrap();
        assert_eq!((stat.st_mode, stat.st_rdev, stat.st_size, stat.st_blocks), (kind | 0o640, number, 0, 0));
        match name {
            b"char" => {
                let fd = openat(directory, target, O_RDWR, 0).unwrap();
                assert_eq!(fstat(fd).unwrap().st_ino, stat.st_ino);
                assert_ne!(fstat(fd).unwrap().st_dev, null.st_dev);
                assert_eq!(lseek(fd, 0, SEEK_SET), Err(ESPIPE));
                assert_eq!(write(fd, b"discard"), Ok(7));
                assert_eq!(read(fd, &mut [0; 8]), Ok(0));
                close(fd).unwrap();
                // Exceed the capacity of either mount's open-file table.
                for _ in 0..40 {
                    close(openat(directory, target, O_RDONLY, 0).unwrap()).unwrap();
                }
            }
            b"random" => {
                assert_eq!(openat(directory, target, O_WRONLY, 0), Err(EACCES));
                let fd = openat(directory, target, O_RDONLY, 0).unwrap();
                assert_eq!(read(fd, &mut [0; 16]), Ok(16));
                close(fd).unwrap();
            }
            _ => assert_eq!(openat(directory, target, O_RDONLY, 0), Err(ENXIO)),
        }
        if kind == S_IFBLK {
            let alias = fstatat(directory, b"block-alias", 0).unwrap();
            assert_eq!((alias.st_ino, alias.st_rdev, alias.st_nlink), (stat.st_ino, number, 2));
        }
    }
    let mut entry = [DirEntry::EMPTY];
    let mut seen = 0;
    while read_dir(directory, &mut entry, 0).unwrap() == 1 {
        if matches!(entry[0].name(), b"endpoint" | b"alias") {
            assert_eq!(entry[0].d_type, DT_SOCK);
            assert_eq!(entry[0].d_ino, info.st_ino);
            seen += 1;
        } else if matches!(entry[0].name(), b"char-renamed" | b"random" | b"unknown" | b"block" | b"block-alias") {
            let kind = if matches!(entry[0].name(), b"block" | b"block-alias") { DT_BLK } else { DT_CHR };
            assert_eq!(entry[0].d_type, kind);
            seen += 1;
        }
    }
    assert_eq!(seen, 7);
    close(directory).unwrap();

    let client = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    assert_eq!(connect(client, &original), Err(ECONNREFUSED));
    assert_eq!(connect(client, &UnixAddress::new(copy).unwrap()), Err(ECONNREFUSED));
    close(client).unwrap();
}

fn check_fifo(create: bool) {
    use dcpu32_user::{
        dirent::DT_FIFO, fstatat, mkfifoat, mknodat,
        stat::S_IFIFO, unlinkat, umask, ENXIO, O_NONBLOCK,
    };
    let path: &[u8] = if stat(b"/storage/data/hello").is_ok() { b"/storage/data" } else { b"/" };
    let dir = open(path, O_RDONLY | O_DIRECTORY).unwrap();
    let name = b"channel";
    let alias = b"channel-alias";
    if create {
        let previous = umask(0o027).unwrap();
        mknodat(dir, name, S_IFIFO | 0o666, 0).unwrap();
        umask(previous).unwrap();
        assert_eq!(mkfifoat(dir, name, 0o600), Err(dcpu32_user::EEXIST));
        for _ in 0..20 {
            assert_eq!(openat(dir, name, O_WRONLY | O_NONBLOCK, 0), Err(ENXIO));
        }
        linkat(dir, name, dir, alias, 0).unwrap();
    } else {
        let path = b"read-only-fifo";
        assert_eq!(mknodat(dir, path, S_IFIFO | 0o600, 0), Err(EROFS));
        assert_eq!(fstatat(dir, path, 0), Err(ENOENT));
    }

    let inode = fstatat(dir, name, 0).unwrap();
    assert_eq!(inode.st_mode, S_IFIFO | 0o640);
    assert_eq!(inode.st_nlink, 2);
    assert_eq!(fstatat(dir, alias, 0).unwrap().st_ino, inode.st_ino);
    let mut entry = [DirEntry::EMPTY];
    let mut count = 0;
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        if entry[0].name() == name || entry[0].name() == alias {
            assert_eq!(entry[0].d_type, DT_FIFO);
            assert_eq!(entry[0].d_ino, inode.st_ino);
            count += 1;
        }
    }
    assert_eq!(count, 2);
    let reader = openat(dir, name, O_RDONLY | O_NONBLOCK, 0).unwrap();
    let writer = openat(dir, alias, O_WRONLY | O_NONBLOCK, 0).unwrap();
    if create {
        use dcpu32_user::time::{clock_settime, CLOCK_REALTIME};
        let now = 1_700_000_000;
        let old = Timespec::new(now - 100, 0);
        futimens(reader, Some([old; 2])).unwrap();
        let before = fstat(reader).unwrap();

        clock_settime(CLOCK_REALTIME, Timespec::new(now + 4, 0)).unwrap();
        assert_eq!(write(writer, b"timestamps"), Ok(10));
        let written = fstat(reader).unwrap();
        assert_eq!(written.st_atim, old);
        assert_eq!(written.st_mtim.tv_sec, now + 4);
        assert_eq!(written.st_ctim.tv_sec, now + 4);
        assert_ne!(written.st_ctim, before.st_ctim);

        clock_settime(CLOCK_REALTIME, Timespec::new(now + 8, 0)).unwrap();
        let mut bytes = [0; 10];
        assert_eq!(read(reader, &mut bytes), Ok(bytes.len()));
        assert_eq!(&bytes, b"timestamps");
        let accessed = fstatat(dir, alias, 0).unwrap();
        assert_eq!(accessed.st_atim.tv_sec, now + 8);
        assert_eq!(accessed.st_mtim, written.st_mtim);
        assert_eq!(accessed.st_ctim, written.st_ctim);

        unlinkat(dir, alias, 0).unwrap();
        unlinkat(dir, name, 0).unwrap();
        assert_eq!(fstat(reader).unwrap().st_nlink, 0);
        mkfifoat(dir, name, 0o640).unwrap();
        let replacement = openat(dir, name, O_RDONLY | O_NONBLOCK, 0).unwrap();
        assert_ne!(fstat(replacement).unwrap().st_ino, inode.st_ino);
        assert_eq!(read(replacement, &mut [0]), Ok(0));
        close(replacement).unwrap();
        linkat(dir, name, dir, alias, 0).unwrap();
    }
    assert_eq!(write(writer, b"f"), Ok(1));
    let mut byte = [0];
    assert_eq!(read(reader, &mut byte), Ok(1));
    assert_eq!(byte, *b"f");
    close(writer).unwrap();
    assert_eq!(read(reader, &mut byte), Ok(0));
    close(reader).unwrap();
    close(dir).unwrap();
}

fn check_read_times(create: bool) {
    use dcpu32_user::{
        fstatat, preadv, readv, truncate, unlinkat,
        time::{clock_settime, CLOCK_REALTIME},
    };

    let path: &[u8] = if stat(b"/storage/data/hello").is_ok() { b"/storage/data" } else { b"/" };
    let dir = open(path, O_RDONLY | O_DIRECTORY).unwrap();
    let name = b"read-times";
    let empty = b"open-empty-times";
    let now = 1_700_000_000i64;
    let at = |seconds| Timespec::new(now + seconds, 0);
    let set_clock = |seconds| clock_settime(CLOCK_REALTIME, at(seconds)).unwrap();

    if !create {
        let file = openat(dir, name, O_RDONLY, 0).unwrap();
        let before = fstat(file).unwrap();
        assert_eq!(before.st_atim, at(20));
        assert_eq!(before.st_mtim, at(28));
        assert_eq!(before.st_ctim.tv_sec, at(28).tv_sec);
        set_clock(40);
        assert_eq!(pread(file, &mut [0], 1), Ok(0));
        let mut contents = [0];
        assert_eq!(pread(file, &mut contents, 0), Ok(1));
        assert_eq!(&contents, b"x");
        assert_eq!(fstat(file).unwrap(), before);
        close(file).unwrap();
        let persisted = fstatat(dir, empty, 0).unwrap();
        assert_eq!(persisted.st_size, 0);
        assert_eq!(persisted.st_mode & 0o7777, 0o6640);
        assert_eq!(persisted.st_atim, at(36));
        assert_eq!(persisted.st_mtim, at(48));
        assert_eq!(persisted.st_ctim.tv_sec, at(48).tv_sec);
        close(dir).unwrap();
        return;
    }

    set_clock(0);
    let file = openat(dir, name, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    futimens(file, Some([Timespec::new(1_600_000_000, 0); 2])).unwrap();
    let before = fstat(file).unwrap();
    assert_eq!(read(file, &mut []), Ok(0));
    assert_eq!(fstat(file).unwrap(), before);

    let assert_times = |seconds| {
        let info = fstat(file).unwrap();
        assert_eq!(info.st_atim, at(seconds));
        assert_eq!(info.st_mtim, before.st_mtim);
        assert_eq!(info.st_ctim, before.st_ctim);
    };
    assert_eq!(read(file, &mut [0; 32]), Ok(0));
    assert_times(0);
    set_clock(1);
    assert_eq!(pread(file, &mut [0], 100), Ok(0));
    assert_times(0);

    set_clock(4);
    assert_eq!(pread(file, &mut [0], 100), Ok(0));
    assert_times(4);
    set_clock(8);
    assert_eq!(readv(file, &mut [&mut [0], &mut [0]]), Ok(0));
    assert_times(8);
    set_clock(12);
    assert_eq!(preadv(file, &mut [&mut [0], &mut [0]], 2), Ok(0));
    assert_times(12);

    assert_eq!(write(file, b"x"), Ok(1));
    let written = fstat(file).unwrap();
    set_clock(16);
    assert_eq!(lseek(file, 1, SEEK_SET), Ok(1));
    assert_eq!(read(file, &mut [0]), Ok(0));
    assert_eq!(fstat(file).unwrap().st_atim, at(16));
    set_clock(20);
    assert_eq!(pread(file, &mut [0], 0), Ok(1));
    let after = fstatat(dir, name, 0).unwrap();
    assert_eq!(after.st_atim, at(20));
    assert_eq!(after.st_mtim, written.st_mtim);
    assert_eq!(after.st_ctim, written.st_ctim);

    set_clock(24);
    ftruncate(file, 1).unwrap();
    let resized = fstat(file).unwrap();
    assert_eq!(resized.st_size, 1);
    assert_eq!(resized.st_atim, after.st_atim);
    assert_eq!(resized.st_mtim, at(24));
    assert_eq!(resized.st_ctim.tv_sec, at(24).tv_sec);
    assert_eq!(lseek(file, 0, dcpu32_user::SEEK_CUR), Ok(1));

    set_clock(28);
    let pathname: &[u8] = if path == b"/" { b"/read-times" } else { b"/storage/data/read-times" };
    truncate(pathname, 1).unwrap();
    let resized = fstat(file).unwrap();
    assert_eq!(resized.st_size, 1);
    assert_eq!(resized.st_atim, after.st_atim);
    assert_eq!(resized.st_mtim, at(28));
    assert_eq!(resized.st_ctim.tv_sec, at(28).tv_sec);
    close(file).unwrap();

    let detached = b"read-times-detached";
    let file = openat(dir, detached, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    unlinkat(dir, detached, 0).unwrap();
    let before = fstat(file).unwrap();
    assert_eq!(before.st_nlink, 0);
    set_clock(32);
    assert_eq!(read(file, &mut [0]), Ok(0));
    let after = fstat(file).unwrap();
    assert_eq!(after.st_atim, at(32));
    assert_eq!(after.st_mtim, before.st_mtim);
    assert_eq!(after.st_ctim, before.st_ctim);
    close(file).unwrap();

    set_clock(36);
    let file = openat(dir, empty, O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
    fchmod(file, 0o4640).unwrap();
    let before = fstat(file).unwrap();
    assert_eq!(before.st_mode & 0o7777, 0o4640);
    close(file).unwrap();
    set_clock(40);
    let file = openat(dir, empty, O_WRONLY | O_TRUNC, 0).unwrap();
    let after = fstat(file).unwrap();
    assert_eq!(after.st_size, 0);
    assert_eq!(after.st_atim, before.st_atim);
    assert_eq!(after.st_mtim, at(40));
    assert_eq!(after.st_ctim.tv_sec, at(40).tv_sec);
    assert_eq!((after.st_mode, after.st_uid, after.st_gid), (before.st_mode, before.st_uid, before.st_gid));

    set_clock(44);
    assert_eq!(write(file, b"x"), Ok(1));
    fchmod(file, 0o6640).unwrap();
    let before = fstat(file).unwrap();
    assert_eq!(before.st_size, 1);
    set_clock(48);
    close(openat(dir, empty, O_WRONLY | O_TRUNC, 0).unwrap()).unwrap();
    let after = fstat(file).unwrap();
    assert_eq!(after.st_size, 0);
    assert_eq!(after.st_atim, before.st_atim);
    assert_eq!(after.st_mtim, at(48));
    assert_eq!(after.st_ctim.tv_sec, at(48).tv_sec);
    assert_eq!((after.st_mode, after.st_uid, after.st_gid), (before.st_mode, before.st_uid, before.st_gid));
    assert_eq!(lseek(file, 0, dcpu32_user::SEEK_CUR), Ok(1));
    close(file).unwrap();
    close(dir).unwrap();
}

fn check_seek_regions() {
    use dcpu32_user::{
        unlinkat, ENXIO, SEEK_CUR, SEEK_DATA, SEEK_HOLE,
        vm::{mmap, munmap, MAP_SHARED, PROT_READ, PROT_WRITE},
    };

    let path: &[u8] = if stat(b"/storage/data/hello").is_ok() { b"/storage/data" } else { b"/" };
    let dir = open(path, O_RDONLY | O_DIRECTORY).unwrap();
    let name = b"seek-regions";
    let file = openat(dir, name, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    let alias = dup(file).unwrap();
    const LEN: i64 = 8192;
    ftruncate(file, LEN).unwrap();
    assert_eq!(lseek(file, 8, SEEK_HOLE), Ok(8));
    assert_eq!(lseek(alias, 0, SEEK_DATA), Err(ENXIO));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(8));

    assert_eq!(pwrite(file, b"bytes", 0), Ok(5));
    assert_eq!(lseek(file, 1, SEEK_DATA), Ok(1));
    assert_eq!(lseek(alias, 1, SEEK_HOLE), Ok(5));
    assert_eq!(lseek(file, LEN - 1, SEEK_HOLE), Ok(LEN - 1));
    assert_eq!(lseek(file, 5, SEEK_DATA), Err(ENXIO));
    assert_eq!(lseek(file, LEN, SEEK_HOLE), Err(ENXIO));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(LEN - 1));
    assert_eq!(fstat(file).unwrap().st_size, LEN);

    let reader = openat(dir, name, O_RDONLY, 0).unwrap();
    let read_only = unsafe { mmap(core::ptr::null_mut(), LEN as usize, PROT_READ, MAP_SHARED, reader, 0) }.unwrap();
    assert_eq!(lseek(alias, 0, SEEK_HOLE), Ok(5));
    unsafe { munmap(read_only, LEN as usize) }.unwrap();
    close(reader).unwrap();
    let mapped = unsafe {
        mmap(core::ptr::null_mut(), LEN as usize, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0)
    }.unwrap();
    unsafe { mapped.add(4096).write_volatile(b'x') };
    // Report the mapped range as data even before any writeback request.
    assert_eq!(lseek(alias, 4096, SEEK_DATA), Ok(4096));
    assert_eq!(lseek(alias, 0, SEEK_HOLE), Ok(LEN));
    unsafe { munmap(mapped, LEN as usize) }.unwrap();
    let mut byte = [0];
    assert_eq!(pread(alias, &mut byte, 4096), Ok(1));
    assert_eq!(byte, *b"x");

    ftruncate(file, 3).unwrap();
    ftruncate(file, LEN).unwrap();
    assert_eq!(lseek(file, 0, SEEK_HOLE), Ok(3));
    assert_eq!(lseek(file, 3, SEEK_DATA), Err(ENXIO));
    close(alias).unwrap();
    close(file).unwrap();
    unlinkat(dir, name, 0).unwrap();
    close(dir).unwrap();
}

fn check_sparse_copy(create: bool) {
    use dcpu32_user::{fstatat, ENXIO, SEEK_DATA, SEEK_HOLE};
    const LENGTH: i64 = 32_768;
    const PREFIX: &[u8] = b"bytes";
    let at = Timespec::new(1_600_000_000, 0);
    let placed = stat(b"/storage/data/hello").is_ok();
    let root: &[u8] = if placed { b"/storage/data" } else { b"/" };
    let dir = open(root, O_RDONLY | O_DIRECTORY).unwrap();
    if create {
        for (name, data) in [(b"sparse".as_slice(), PREFIX), (b"all-hole", b"")] {
            let file = openat(dir, name, O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
            assert_eq!(write(file, data), Ok(data.len()));
            ftruncate(file, LENGTH).unwrap();
            futimens(file, Some([at; 2])).unwrap();
            assert_eq!(lseek(file, 0, SEEK_HOLE), Ok(data.len() as i64));
            close(file).unwrap();
        }
    } else {
        for (name, data) in [(b"sparse-copy".as_slice(), PREFIX), (b"all-hole-copy", b"")] {
            let file = openat(dir, name, O_RDONLY, 0).unwrap();
            let info = fstat(file).unwrap();
            assert_eq!(info.st_size, LENGTH);
            let mut prefix = [0; 5];
            assert_eq!(pread(file, &mut prefix[..data.len()], 0), Ok(data.len()));
            assert_eq!(&prefix[..data.len()], data);
            let mut end = [0xff; 8];
            assert_eq!(pread(file, &mut end, LENGTH - 8), Ok(8));
            assert_eq!(end, [0; 8]);
            assert_eq!(lseek(file, 0, SEEK_HOLE), Ok(data.len() as i64));
            assert_eq!(lseek(file, data.len() as i64, SEEK_DATA), Err(ENXIO));
            close(file).unwrap();
        }
        let preserved = fstatat(dir, b"sparse-copy", 0).unwrap();
        assert_eq!(preserved.st_mtim, at);
        assert_eq!(preserved.st_mode & 0o777, 0o640);
        if !placed {
            let file = open(b"/tmp/proc-copy", O_RDONLY).unwrap();
            let mut name = [0; 5];
            assert_eq!(read(file, &mut name), Ok(5));
            assert_eq!(&name, b"Name:");
            close(file).unwrap();
        }
    }
    close(dir).unwrap();
}

fn check_link_times() {
    use dcpu32_user::{
        fstatat, readlinkat, symlinkat,
        time::{clock_settime, CLOCK_REALTIME},
    };
    let root: &[u8] = if stat(b"/storage/data/hello").is_ok() { b"/storage/data" } else { b"/" };
    let dir = open(root, O_RDONLY | O_DIRECTORY).unwrap();
    let link = b"timed-link";
    let at = |offset: i64| Timespec::new(1_700_000_000 + offset, 0);
    clock_settime(CLOCK_REALTIME, at(0)).unwrap();
    symlinkat(b"hello", dir, link).unwrap();
    let link_stat = || fstatat(dir, link, AT_SYMLINK_NOFOLLOW).unwrap();
    let existing = link_stat();
    let target = fstatat(dir, b"hello", 0).unwrap();

    clock_settime(CLOCK_REALTIME, at(4)).unwrap();
    assert_eq!(readlinkat(dir, link, &mut []), Ok(0));
    assert_eq!(link_stat().st_atim, at(4));
    clock_settime(CLOCK_REALTIME, at(8)).unwrap();
    let mut prefix = [0xff; 4];
    assert_eq!(readlinkat(dir, link, &mut prefix[..2]), Ok(2));
    assert_eq!(prefix, [b'h', b'e', 0xff, 0xff]);
    let read = link_stat();
    assert_eq!(read.st_atim, at(8));
    assert_eq!((read.st_mtim, read.st_ctim), (existing.st_mtim, existing.st_ctim));
    assert_eq!(fstatat(dir, b"hello", 0).unwrap(), target);
    close(dir).unwrap();
}

fn check_directory_read_times() {
    use dcpu32_user::{
        ffi::{closedir, fdopendir, readdir, rewinddir}, mkdirat,
        time::{clock_settime, CLOCK_REALTIME},
    };
    let root: &[u8] = if stat(b"/storage/data/hello").is_ok() { b"/storage/data" } else { b"/" };
    let dir = open(root, O_RDONLY | O_DIRECTORY).unwrap();
    let at = |offset: i64| Timespec::new(1_700_000_000 + offset, 0);
    let set = |offset| clock_settime(CLOCK_REALTIME, at(offset)).unwrap();
    set(0);
    mkdirat(dir, b"listing", 0o700).unwrap();
    mkdirat(dir, b"empty-listing", 0o700).unwrap();
    let fd = openat(dir, b"listing", O_RDONLY | O_DIRECTORY, 0).unwrap();
    for name in [b"first".as_slice(), b"second"] {
        close(openat(fd, name, O_CREAT | O_EXCL | O_WRONLY, 0o600).unwrap()).unwrap();
    }
    let before = fstat(fd).unwrap();
    let assert_times = |offset| {
        let info = fstat(fd).unwrap();
        assert_eq!(info.st_atim, at(offset));
        assert_eq!((info.st_mtim, info.st_ctim), (before.st_mtim, before.st_ctim));
    };

    let stream = fdopendir(fd);
    assert!(!stream.is_null());
    set(4);
    assert_times(0);
    assert!(!unsafe { readdir(stream) }.is_null());
    assert_times(4);
    set(8);
    assert!(!unsafe { readdir(stream) }.is_null());
    assert_times(4);

    set(12);
    unsafe { rewinddir(stream) };
    assert_times(4);
    assert!(!unsafe { readdir(stream) }.is_null());
    assert_times(12);

    // Refill past the last returned entry reads the directory's end marker.
    assert!(!unsafe { readdir(stream) }.is_null());
    set(16);
    assert!(unsafe { readdir(stream) }.is_null());
    assert_times(16);
    assert_eq!(unsafe { closedir(stream) }, 0);

    let empty = openat(dir, b"empty-listing", O_RDONLY | O_DIRECTORY, 0).unwrap();
    let before = fstat(empty).unwrap();
    set(20);
    assert_eq!(read_dir(empty, &mut [DirEntry::EMPTY], 0), Ok(0));
    let after = fstat(empty).unwrap();
    assert_eq!(after.st_atim, at(20));
    assert_eq!((after.st_mtim, after.st_ctim), (before.st_mtim, before.st_ctim));
    close(empty).unwrap();
    close(dir).unwrap();
}

const MAPPED_PAGE: usize = dcpu32_user::vm::PAGE_SIZE as usize;
const MAPPED_SIZE: usize = MAPPED_PAGE + 3;

#[derive(Clone, Copy)]
enum MappedSync {
    Msync,
    Fdatasync,
    WorkerFile,
    WorkerData,
    WorkerFilesystems,
    WorkerMapping,
    ReadData,
    ReadFile,
    Filesystems,
}

impl MappedSync {
    fn from_arg(arg: Option<&[u8]>) -> Self {
        match arg {
            None => Self::Msync,
            Some(b"fdatasync") => Self::Fdatasync,
            Some(b"worker-fsync") => Self::WorkerFile,
            Some(b"worker-fdatasync") => Self::WorkerData,
            Some(b"worker-sync") => Self::WorkerFilesystems,
            Some(b"worker-msync") => Self::WorkerMapping,
            Some(b"rsync-data") => Self::ReadData,
            Some(b"rsync-file") => Self::ReadFile,
            Some(b"sync") => Self::Filesystems,
            _ => exit(2),
        }
    }

    fn data_only(self) -> bool {
        matches!(self, Self::Fdatasync | Self::WorkerData | Self::ReadData)
    }
}

fn mapped_durable_path() -> &'static [u8] {
    if stat(b"/storage/data/hello").is_ok() {
        b"/storage/data/mapped-durable"
    } else {
        b"/mapped-durable"
    }
}

fn check_mapped_contents(reader: i32, data_only: bool) {
    let mut buffer = [0; MAPPED_SIZE + 1];
    assert_eq!(pread(reader, &mut buffer, 0), Ok(MAPPED_SIZE));
    let tail = if data_only {
        assert_eq!(&buffer[..3], b"0B\n");
        buffer[..3].fill(0);
        b"0B\n"
    } else {
        assert_eq!(buffer[511], b'A');
        buffer[511] = 0;
        b"A0\n"
    };
    assert!(buffer[..MAPPED_PAGE].iter().all(|&byte| byte == 0));
    assert_eq!(&buffer[MAPPED_PAGE..MAPPED_SIZE], tail);
    assert_eq!(fstat(reader).unwrap().st_size, MAPPED_SIZE as i64);
}

fn check_mapped_writeback(sync: MappedSync) -> ! {
    use core::ptr;
    use dcpu32_user::vm::{mmap, msync, MAP_SHARED, MS_SYNC, PROT_READ, PROT_WRITE};
    let path = mapped_durable_path();
    let data_only = sync.data_only();
    let writer = open_mode(path, O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
    assert_eq!(pwrite(writer, b"00\n", MAPPED_PAGE as i64), Ok(3));
    if data_only {
        assert_eq!(pwrite(writer, b"0B\n", 0), Ok(3));
    }
    let reader = open(path, O_RDONLY).unwrap();
    let (length, offset) = if data_only { (MAPPED_PAGE, MAPPED_PAGE as i64) } else { (MAPPED_SIZE, 0) };
    let view = unsafe {
        mmap(ptr::null_mut(), length, PROT_READ, MAP_SHARED, reader, offset)
    }.unwrap();
    let mapped = unsafe {
        mmap(ptr::null_mut(), length, PROT_READ | PROT_WRITE, MAP_SHARED, writer, offset)
    }.unwrap();
    close(writer).unwrap();
    if data_only {
        // A regular file read of this size uses the kernel's IPC copy path.
        let output = unsafe { core::slice::from_raw_parts_mut(mapped, 16) };
        assert_eq!(read(reader, output), Ok(16));
        assert_eq!(unsafe { view.add(1).read_volatile() }, b'B');
    } else {
        unsafe {
            mapped.add(511).write_volatile(b'A');
            mapped.add(MAPPED_PAGE).write_volatile(b'A');
            mapped.add(MAPPED_SIZE).write_volatile(b'!');
        }
        assert_eq!(unsafe { view.add(511).read_volatile() }, b'A');
    }
    let read_fd = match sync {
        MappedSync::ReadData | MappedSync::ReadFile => {
            let level = if data_only { O_DSYNC } else { O_SYNC };
            open(path, O_RDONLY | O_RSYNC | level).unwrap()
        }
        _ => reader,
    };
    check_mapped_contents(read_fd, data_only);
    match sync {
        MappedSync::Msync => msync(view, MAPPED_SIZE, MS_SYNC).unwrap(),
        MappedSync::Fdatasync => fdatasync(reader).unwrap(),
        MappedSync::WorkerFile | MappedSync::WorkerData | MappedSync::WorkerFilesystems | MappedSync::WorkerMapping => {
            extern "C" fn flush(arg: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
                let (mode, fd, view) = unsafe { *arg.cast::<(MappedSync, i32, *mut u8)>() };
                match mode {
                    MappedSync::WorkerFile => fsync(fd),
                    MappedSync::WorkerData => fdatasync(fd),
                    MappedSync::WorkerFilesystems => dcpu32_user::sync(),
                    MappedSync::WorkerMapping => {
                        use dcpu32_user::vm::{munmap, MAP_PRIVATE};
                        let rw = PROT_READ | PROT_WRITE;
                        unsafe {
                            assert_eq!(mmap(ptr::null_mut(), MAPPED_SIZE, rw, MAP_SHARED, fd, 0), Err(dcpu32_user::EACCES));
                            let shared = mmap(ptr::null_mut(), MAPPED_SIZE, PROT_READ, MAP_SHARED, fd, 0).unwrap();
                            let private = mmap(ptr::null_mut(), MAPPED_SIZE, rw, MAP_PRIVATE, fd, 0).unwrap();
                            assert_eq!(private.add(511).read_volatile(), b'A');
                            private.add(511).write_volatile(b'P');
                            assert_eq!(shared.add(511).read_volatile(), b'A');
                            assert_eq!(msync(view.add(1), MAPPED_SIZE, MS_SYNC), Err(dcpu32_user::EINVAL));
                            msync(view, MAPPED_SIZE, MS_SYNC).unwrap();
                            munmap(private, MAPPED_SIZE).unwrap();
                            munmap(shared, MAPPED_SIZE)
                        }
                    }
                    _ => unreachable!(),
                }.unwrap();
                ptr::null_mut()
            }

            let mut args = (sync, reader, view);
            let mut thread = 0;
            unsafe {
                assert_eq!(dcpu32_user::ffi::pthread_create(&mut thread, ptr::null(), flush, ptr::addr_of_mut!(args).cast()), 0);
                assert_eq!(dcpu32_user::ffi::pthread_join(thread, ptr::null_mut()), 0);
            }
        }
        MappedSync::ReadData | MappedSync::ReadFile => (),
        MappedSync::Filesystems => {
            close(reader).unwrap();
            dcpu32_user::sync().unwrap();
        }
    }
    unsafe { mapped.write_volatile(b'X') };
    write(1, b"exFAT mapped writes durably synchronized\n").unwrap();
    let _ = read(0, &mut [0]).unwrap();
    exit(99);
}

fn check_link_limit(path: &[u8], fd: i32) {
    use dcpu32_user::config::{fpathconf, pathconf, PC_LINK_MAX};
    assert_eq!(pathconf(path, PC_LINK_MAX), Ok(Some(i32::MAX)));
    assert_eq!(fpathconf(fd, PC_LINK_MAX), Ok(Some(i32::MAX)));
}

fn check_texfat_metadata(uid: u32) -> i32 {
    const ENOTEMPTY: u32 = 39;
    let path = b"/texfat-meta";
    let size = i64::from(statvfs(path).unwrap().f_bsize);
    let start = size - 2;
    let stable = b"/stable-owner";
    let renamed_stable = b"/stable-target";
    let stable_victim = b"/stable-victim";
    let nested = b"/bin/legacy-child";
    let nested_alias = b"/bin/legacy-alias";
    let moved_alias = b"/legacy-dir/moved-link";
    let nested_victim = b"/legacy-dir/nested-victim";
    let renamed_victim = b"/legacy-dir/renamed-victim";
    let old_time = Timespec::new(1_600_000_000, 0);
    let file = open(path, if uid == 0 { O_RDWR } else { O_RDONLY }).unwrap();
    check_link_limit(path, file);
    if uid == 0 {
        assert_eq!(dcpu32_user::posix_fallocate(file, 0, 1), Err(dcpu32_user::EOPNOTSUPP));
        chown(stable, 1001, 112).unwrap();
        chmod(stable, 0o640).unwrap();
        utimensat(AT_FDCWD, stable, Some([old_time; 2]), 0).unwrap();
        assert_eq!(stat(stable).unwrap().st_atim, old_time);
        assert_eq!(stat(stable).unwrap().st_mtim, old_time);
        let stable_file = open(stable, O_RDWR).unwrap();
        let mut data = [0];
        assert_eq!(read(stable_file, &mut data), Ok(1));
        assert_eq!(data, *b"S");
        assert_eq!(pwrite(stable_file, b"X", 1), Ok(1));
        ftruncate(stable_file, size + 1).unwrap();
        ftruncate(stable_file, 2).unwrap();
        let stable_inode = fstat(stable_file).unwrap().st_ino;
        let replaced = open(renamed_stable, O_RDONLY).unwrap();
        let free = statvfs(path).unwrap().f_bfree;
        rename(stable, renamed_stable).unwrap();
        assert_eq!(stat(renamed_stable).unwrap().st_ino, stable_inode);
        assert_eq!(stat(stable), Err(ENOENT));
        assert_eq!(fstat(replaced).unwrap().st_nlink, 0);
        assert_eq!(read(replaced, &mut data), Ok(1));
        assert_eq!(data, *b"R");
        assert_eq!(statvfs(path).unwrap().f_bfree, free);
        close(replaced).unwrap();
        assert_eq!(statvfs(path).unwrap().f_bfree, free + 1);
        close(stable_file).unwrap();
        let victim = open(stable_victim, O_RDONLY).unwrap();
        let free = statvfs(path).unwrap().f_bfree;
        unlink(stable_victim).unwrap();
        assert_eq!(fstat(victim).unwrap().st_nlink, 0);
        assert_eq!(read(victim, &mut data), Ok(1));
        assert_eq!(data, *b"V");
        assert_eq!(statvfs(path).unwrap().f_bfree, free);
        close(victim).unwrap();
        assert_eq!(statvfs(path).unwrap().f_bfree, free + 1);
        let old = open(b"/legacy-write", O_RDWR).unwrap();
        assert_eq!(write(old, b"x"), Ok(1));
        close(old).unwrap();
        let old = open(b"/legacy-resize", O_RDWR).unwrap();
        ftruncate(old, 2).unwrap();
        close(old).unwrap();
        close(open(b"/hello", O_RDWR | O_TRUNC).unwrap()).unwrap();
        chown(path, 1000, 111).unwrap();
        fchmod(file, 0o640).unwrap();
        assert_eq!(pwrite(file, b"abcd", start), Ok(4));
        assert_eq!(pwrite(file, b"Z", size), Ok(1));
        ftruncate(file, size + 1).unwrap();
        ftruncate(file, size + 4).unwrap();
        futimens(file, Some([Timespec::new(1_600_000_000, 0); 2])).unwrap();
        mkdir(b"/texfat-created", 0o755).unwrap();
        let child = open_mode(b"/texfat-created/inside", O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(child, b"created"), Ok(7));
        close(child).unwrap();
        symlink(b"inside", b"/texfat-created/alias").unwrap();
        lchown(b"/texfat-created/alias", 1002, 112).unwrap();
        link(b"/texfat-created/alias", b"/texfat-created/alias-hardlink").unwrap();
        let directory = b"/texfat-created/empty";
        let victim = b"/texfat-created/empty/victim";
        mkdir(directory, 0o755).unwrap();
        let held = open_mode(victim, O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(held, b"x"), Ok(1));
        assert_eq!(rmdir(directory), Err(ENOTEMPTY));
        unlink(victim).unwrap();
        assert_eq!(open(victim, O_RDONLY), Err(ENOENT));
        assert_eq!(fstat(held).unwrap().st_nlink, 0);
        assert_eq!(pwrite(held, b"y", 0), Ok(1));
        ftruncate(held, 2).unwrap();
        let mut held_data = [0xff; 2];
        assert_eq!(pread(held, &mut held_data, 0), Ok(2));
        assert_eq!(&held_data, b"y\0");
        let free = statvfs(directory).unwrap().f_bfree;
        close(held).unwrap();
        assert_eq!(statvfs(directory).unwrap().f_bfree, free + 1);
        rmdir(directory).unwrap();
        rename(
            b"/texfat-created/inside",
            b"/texfat-created/inside-with-longer-name",
        )
        .unwrap();
        rename(
            b"/texfat-created/inside-with-longer-name",
            b"/texfat-created/inside",
        )
        .unwrap();
        let destination = b"/texfat-created/renamed";
        let replaced = open_mode(destination, O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(replaced, b"old"), Ok(3));
        let source = open_mode(b"/move-source", O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(source, b"new"), Ok(3));
        let inode = fstat(source).unwrap().st_ino;
        rename(b"/move-source", destination).unwrap();
        assert_eq!(stat(destination).unwrap().st_ino, inode);
        assert_eq!(fstat(replaced).unwrap().st_nlink, 0);
        let mut old = [0; 3];
        assert_eq!(pread(replaced, &mut old, 0), Ok(3));
        assert_eq!(&old, b"old");
        close(replaced).unwrap();
        close(source).unwrap();
        link(destination, nested_alias).unwrap();
        assert_eq!(stat(nested_alias).unwrap().st_ino, inode);
        let child = open_mode(nested, O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(child, b"child"), Ok(5));
        close(child).unwrap();
        link(nested_alias, b"/texfat-created/third").unwrap();
        assert_eq!(stat(destination).unwrap().st_nlink, 3);
        let replacement = open_mode(b"/replace-alias", O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
        assert_eq!(write(replacement, b"rep"), Ok(3));
        close(replacement).unwrap();
        rename(b"/replace-alias", b"/texfat-created/third").unwrap();
        rename(nested_alias, moved_alias).unwrap();
        let victim = open(nested_victim, O_RDONLY).unwrap();
        rename(nested_victim, renamed_victim).unwrap();
        assert_eq!(stat(nested_victim), Err(ENOENT));
        assert_eq!(stat(renamed_victim).unwrap().st_ino, fstat(victim).unwrap().st_ino);
        unlink(renamed_victim).unwrap();
        assert_eq!(fstat(victim).unwrap().st_nlink, 0);
        let mut data = [0];
        assert_eq!(read(victim, &mut data), Ok(1));
        assert_eq!(data, *b"N");
        close(victim).unwrap();
        assert_eq!(stat(destination).unwrap().st_nlink, 2);
        mkdir(b"/texfat-created/list-empty", 0o755).unwrap();
    } else {
        assert_eq!(chown(path, 1001, 112), Err(EROFS));
        assert_eq!(open(path, O_WRONLY), Err(EROFS));
    }
    let child = open(nested, O_RDONLY).unwrap();
    let mut child_data = [0; 5];
    assert_eq!(read(child, &mut child_data), Ok(5));
    assert_eq!(child_data, *b"child");
    close(child).unwrap();
    assert_eq!(stat(stable_victim), Err(ENOENT));
    assert_eq!(stat(nested_victim), Err(ENOENT));
    assert_eq!(stat(renamed_victim), Err(ENOENT));
    let stable = stat(renamed_stable).unwrap();
    assert_eq!(
        (stable.st_uid, stable.st_gid, stable.st_mode & 0o7777),
        (1001, 112, 0o640)
    );
    assert!(stable.st_mtim.tv_sec > old_time.tv_sec);
    assert!(stable.st_atim.tv_sec > old_time.tv_sec);
    let stable_file = open(renamed_stable, O_RDONLY).unwrap();
    let mut stable_data = [0; 2];
    assert_eq!(read(stable_file, &mut stable_data), Ok(2));
    assert_eq!(&stable_data, b"SX");
    close(stable_file).unwrap();
    for (path, expected) in [
        (b"/legacy-write".as_slice(), b"x".as_slice()),
        (b"/legacy-resize".as_slice(), b"\0\0".as_slice()),
        (b"/hello".as_slice(), b"".as_slice()),
    ] {
        let file = open(path, O_RDONLY).unwrap();
        let before = fstat(file).unwrap();
        let mut data = [0xff; 3];
        assert_eq!(read(file, &mut data), Ok(expected.len()));
        assert_eq!(&data[..expected.len()], expected);
        let after = fstat(file).unwrap();
        assert_eq!(after.st_mtim, before.st_mtim);
        assert_eq!(after.st_ctim, before.st_ctim);
        assert!(after.st_atim.tv_sec >= 1_700_000_000);
        if uid != 0 {
            assert_eq!(after.st_atim, before.st_atim);
        }
        close(file).unwrap();
    }
    let by_path = stat(path).unwrap();
    let by_fid = fstat(file).unwrap();
    assert_eq!(by_path.st_ino, by_fid.st_ino);
    assert_eq!(
        (by_fid.st_uid, by_fid.st_gid, by_fid.st_mode & 0o7777),
        (1000, 111, 0o640)
    );
    assert_eq!(by_fid.st_mtim, Timespec::new(1_600_000_000, 0));
    assert!(by_fid.st_ctim.tv_sec > by_fid.st_mtim.tv_sec);
    assert_eq!(by_fid.st_size, size + 4);
    let mut content = [0xff; 8];
    assert_eq!(pread(file, &mut content, start - 2), Ok(8));
    assert_eq!(content, *b"\0\0abZ\0\0\0");
    close(file).unwrap();
    check_link_access(
        b"/texfat-created/alias",
        b"/texfat-created/inside",
        b"inside",
        uid == 0,
    );
    let symlink = lstat(b"/texfat-created/alias").unwrap();
    let hardlink = lstat(b"/texfat-created/alias-hardlink").unwrap();
    assert_eq!(hardlink.st_mode & S_IFMT, S_IFLNK);
    assert_eq!((hardlink.st_uid, hardlink.st_gid, hardlink.st_nlink), (1002, 112, 2));
    assert_eq!(hardlink.st_ino, symlink.st_ino);
    let mut link_text = [0; 6];
    assert_eq!(readlink(b"/texfat-created/alias-hardlink", &mut link_text), Ok(6));
    assert_eq!(&link_text, b"inside");
    check_directory_access(b"/texfat-created", false, uid == 0);
    check_directory_access(b"/texfat-created/list-empty", true, uid == 0);
    let child = open(b"/texfat-created/alias", O_RDONLY).unwrap();
    assert_eq!(open(b"/texfat-created/empty", O_RDONLY), Err(ENOENT));
    let mut contents = [0; 7];
    assert_eq!(read(child, &mut contents), Ok(contents.len()));
    assert_eq!(&contents, b"created");
    close(child).unwrap();
    assert_eq!(open(b"/move-source", O_RDONLY), Err(ENOENT));
    let renamed = open(b"/texfat-created/renamed", O_RDONLY).unwrap();
    let hard = stat(moved_alias).unwrap();
    assert_eq!(hard.st_nlink, 2);
    assert_eq!(hard.st_ino, fstat(renamed).unwrap().st_ino);
    let mut contents = [0; 3];
    assert_eq!(read(renamed, &mut contents), Ok(3));
    assert_eq!(&contents, b"new");
    close(renamed).unwrap();
    assert_eq!(open(b"/replace-alias", O_RDONLY), Err(ENOENT));
    let replacement = open(b"/texfat-created/third", O_RDONLY).unwrap();
    assert_eq!(read(replacement, &mut contents), Ok(3));
    assert_eq!(&contents, b"rep");
    close(replacement).unwrap();
    let message = b"TexFAT POSIX namespace, writes and metadata ok\n";
    assert_eq!(write(1, message), Ok(message.len()));
    0
}

fn check_link_access(path: &[u8], target: &[u8], value: &[u8], writable: bool) {
    let old = Timespec::new(1_600_000_000, 0);
    if writable {
        utimensat(AT_FDCWD, path, Some([old; 2]), AT_SYMLINK_NOFOLLOW).unwrap();
    }
    let before = lstat(path).unwrap();
    let target_atime = lstat(target).unwrap().st_atim;
    let mut prefix = [0; 2];
    assert_eq!(readlink(path, &mut prefix), Ok(2));
    assert_eq!(&prefix, &value[..2]);
    let after = lstat(path).unwrap();
    assert_eq!(after.st_mtim, old);
    assert_eq!(after.st_mtim, before.st_mtim);
    assert_eq!(after.st_ctim, before.st_ctim);
    assert_eq!(lstat(target).unwrap().st_atim, target_atime);
    assert!(after.st_atim.tv_sec > old.tv_sec);
    if writable {
        assert_eq!(before.st_atim, old);
    } else {
        assert_eq!(after.st_atim, before.st_atim);
    }
    let mut output = [0; 16];
    assert_eq!(readlink(path, &mut output), Ok(value.len()));
    assert_eq!(&output[..value.len()], value);
}

fn check_directory_access(path: &[u8], empty: bool, writable: bool) {
    let old = Timespec::new(1_600_000_000, 0);
    if writable {
        utimensat(AT_FDCWD, path, Some([old; 2]), 0).unwrap();
    }
    let before = lstat(path).unwrap();
    let fd = open(path, O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(fstat(fd).unwrap().st_atim, before.st_atim);
    let mut entries = [DirEntry::EMPTY];
    assert_eq!(read_dir(fd, &mut entries, 0), Ok(usize::from(!empty)));
    if !empty {
        assert!(!entries[0].name().is_empty());
    }
    let after = fstat(fd).unwrap();
    assert_eq!(after.st_mtim, old);
    assert_eq!(after.st_ctim, before.st_ctim);
    assert!(after.st_atim.tv_sec > old.tv_sec);
    if writable {
        assert_eq!(before.st_atim, old);
    } else {
        assert_eq!(after.st_atim, before.st_atim);
    }
    close(fd).unwrap();
}

fn check_nosuid(program: &[u8], marker: &[u8], descriptor: bool) {
    close(open_mode(marker, O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap()).unwrap();
    chmod(program, 0o4755).unwrap();
    assert_eq!(stat(program).unwrap().st_mode & 0o7777, 0o4755);
    let child = fork().unwrap();
    if child == 0 {
        setuid(1000).unwrap();
        let args = [b"exfat-probe".as_slice()];
        let result = if descriptor {
            let file = open(program, O_RDONLY).unwrap();
            dcpu32_user::fexecve(file, &args, &[])
        } else {
            execve(program, &args, &[])
        };
        match result {
            Ok(never) => match never {},
            Err(error) => panic!("exec: {error}"),
        }
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    unlink(marker).unwrap();
}

fn check_placed_mount() -> i32 {
    use dcpu32_user::{chdir, dirent::DirEntry, mount_points, read_dir, statvfs::MOUNT_POINTS_MAX, EBUSY};
    let mut mounts = [0; MOUNT_POINTS_MAX];
    assert_eq!(
        mount_points(&mut mounts),
        Ok(b"/\0/tmp\0/dev\0/storage/data\0/proc\0/sys/fs/cgroup\0".as_slice())
    );
    fn contains(directory: &[u8], name: &[u8]) -> bool {
        let fd = open(directory, O_RDONLY | O_DIRECTORY).unwrap();
        let mut entries = [DirEntry::EMPTY; 3];
        let present = loop {
            let count = read_dir(fd, &mut entries, 0).unwrap();
            if count == 0 {
                break false;
            }
            if entries[..count].iter().any(|entry| entry.name() == name) {
                break true;
            }
        };
        close(fd).unwrap();
        present
    }

    assert!(contains(b"/", b"storage"));
    assert!(contains(b"/", b"tmp"));
    assert_ne!(
        stat(b"/storage").unwrap().st_dev,
        stat(b"/storage/data").unwrap().st_dev
    );
    assert!(contains(b"/storage", b"data"));
    assert!(!contains(b"/storage/data", b"tmp"));
    let namespace = statvfs(b"/").unwrap();
    assert_eq!(namespace.f_flag, ST_RDONLY);
    assert_eq!((namespace.f_blocks, namespace.f_bfree, namespace.f_ffree), (0, 0, 0));
    assert_eq!(namespace.f_files, 2);
    for directory in [b"/".as_slice(), b"/storage"] {
        assert_eq!(dcpu32_user::access(directory, dcpu32_user::W_OK), Err(EROFS));
        assert_eq!(statvfs(directory), Ok(namespace));
        assert_eq!(stat(directory).unwrap().st_dev, namespace.f_fsid);
        let fd = open(directory, O_RDONLY | O_DIRECTORY).unwrap();
        assert_eq!(fstatvfs(fd), Ok(namespace));
        close(fd).unwrap();
    }
    assert_eq!(
        dcpu32_user::access(b"/storage/data", dcpu32_user::W_OK),
        Ok(())
    );
    assert_eq!(open(b"/hello", O_RDONLY), Err(ENOENT));
    let disk = statvfs(b"/storage/data").unwrap();
    let fd = open(b"/storage/data/hello", O_RDONLY).unwrap();
    check_link_limit(b"/storage/data/hello", fd);
    {
        use dcpu32_user::config::{fpathconf, pathconf, PC_ALLOC_SIZE_MIN};
        assert_eq!(pathconf(b"/storage/data/hello", PC_ALLOC_SIZE_MIN), Ok(Some(disk.f_frsize as i32)));
        assert_eq!(fpathconf(fd, PC_ALLOC_SIZE_MIN), Ok(Some(disk.f_frsize as i32)));
    }
    close(fd).unwrap();
    assert_eq!(disk.f_flag, ST_NOSUID);
    assert!(disk.f_blocks > 0);
    assert_eq!(rmdir(b"/storage/data"), Err(EBUSY));
    assert_eq!(rename(b"/storage/data", b"/storage/other"), Err(EBUSY));
    assert_eq!(link(b"/storage/data/hello", b"/tmp/foreign"), Err(EXDEV));
    assert_eq!(
        rename(b"/storage/data/hello", b"/storage/foreign"),
        Err(EXDEV)
    );

    mkdir(b"/storage/data/first", 0o755).unwrap();
    let directory = open(b"/storage/data/first", O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(directory).unwrap();
    rename(b"/storage/data/first", b"/storage/data/second").unwrap();
    let mut cwd = [0; CWD_MAX];
    assert_eq!(getcwd(&mut cwd), Ok(b"/storage/data/second".as_slice()));
    chdir(b"..").unwrap();
    assert_eq!(getcwd(&mut cwd), Ok(b"/storage/data".as_slice()));
    chdir(b"..").unwrap();
    assert_eq!(getcwd(&mut cwd), Ok(b"/storage".as_slice()));
    chdir(b"..").unwrap();
    assert_eq!(getcwd(&mut cwd), Ok(b"/".as_slice()));
    close(directory).unwrap();
    rmdir(b"/storage/data/second").unwrap();
    let file = open_mode(
        b"/storage/data/mount-write",
        O_CREAT | O_EXCL | O_RDWR,
        0o644,
    )
    .unwrap();
    assert_eq!(
        fstat(file).unwrap().st_dev,
        stat(b"/storage/data").unwrap().st_dev
    );
    assert_eq!(write(file, b"mounted exFAT write\n"), Ok(20));
    close(file).unwrap();
    check_nosuid(
        b"/storage/data/bin/exfat-probe",
        b"/storage/data/nosuid-test",
        true,
    );
    write(1, b"exFAT nested mount ok\n").unwrap();
    0
}

fn check_deep_create(root: &[u8]) -> i32 {
    use dcpu32_user::{fstatat, mkdirat, symlinkat, unlinkat, EEXIST, PATH_MAX};

    let writable = statvfs(root).unwrap().f_flag & ST_RDONLY == 0;
    let component = [b'x'; 220];
    let target = [b'y'; 220];
    let mut parent = open(root, O_RDONLY | O_DIRECTORY).unwrap();
    assert!(root.len() + 4 * (component.len() + 1) + target.len() > PATH_MAX);
    for _ in 0..4 {
        if writable {
            match mkdirat(parent, &component, 0o755) {
                Ok(()) | Err(EEXIST) => (),
                Err(error) => panic!("mkdirat failed: {error}"),
            }
        }
        let child = openat(parent, &component, O_RDONLY | O_DIRECTORY, 0).unwrap();
        close(parent).unwrap();
        parent = child;
    }
    let payload = b"deep create";
    if writable && fstatat(parent, &target, 0).is_ok() {
        check_deep_link(parent, &target);
        check_deep_rename(parent, &target);
        return check_deep_unlink(parent, &target, payload);
    }
    check_deep_names(parent, &target, writable);
    if writable {
        symlinkat(&target, parent, b"via").unwrap();
        symlinkat(&[b'z'; 220], parent, b"missing").unwrap();
        assert_eq!(openat(parent, b"via", O_CREAT | O_EXCL | O_RDWR, 0o640), Err(EEXIST));
        assert_eq!(openat(parent, b"via", O_CREAT | O_NOFOLLOW | O_RDWR, 0o640), Err(ELOOP));
        seteuid(44).unwrap();
        assert_eq!(openat(parent, b"via", O_CREAT | O_RDWR, 0o640), Err(EACCES));
        seteuid(0).unwrap();
        assert_eq!(fstatat(parent, &target, 0), Err(ENOENT));
        fchmod(parent, 0o777).unwrap();
        seteuid(44).unwrap();
        let file = openat(parent, b"via", O_CREAT | O_RDWR, 0o640).unwrap();
        assert_eq!(write(file, payload), Ok(payload.len()));
        fsync(file).unwrap();
        close(file).unwrap();
        seteuid(0).unwrap();
    } else {
        assert_eq!(openat(parent, b"missing", O_CREAT | O_RDWR, 0o640), Err(EROFS));
        assert_eq!(unlinkat(parent, &target, 0), Err(EROFS));
        assert_eq!(renameat(parent, &target, parent, b"moved"), Err(EROFS));
        assert_eq!(linkat(parent, &target, parent, b"hard", 0), Err(EROFS));
    }
    check_deep_volume(parent, writable, payload);
    check_deep_metadata(parent, &target, writable);
    check_deep_cwd(parent, &target, writable);
    check_deep_exec(root, parent, writable);
    let file = openat(parent, b"via", O_RDONLY, 0).unwrap();
    let info = fstat(file).unwrap();
    assert_eq!(info, fstatat(parent, &target, 0).unwrap());
    assert_eq!(info.st_uid, 44);
    assert_eq!(info.st_mode & 0o777, 0o640);
    let mut data = [0; 11];
    assert_eq!(read(file, &mut data), Ok(payload.len()));
    assert_eq!(&data, payload);
    close(file).unwrap();
    close(parent).unwrap();
    write(1, b"exFAT deep create ok\n").unwrap();
    0
}

fn check_deep_names(parent: i32, source: &[u8; 220], writable: bool) {
    use dcpu32_user::{fchmodat, fchownat, fstatat, mkdirat, readlinkat, symlinkat, EEXIST, EINVAL};

    let mut path = [b'n'; 226];
    path[..2].copy_from_slice(b"./");
    path[222..].copy_from_slice(b"/via");
    let directory = &path[..223];
    let mut target = [b'.'; 223];
    target[2] = b'/';
    target[3..].copy_from_slice(source);
    let fixed = Timespec::new(1_600_000_000, 0);
    if writable {
        seteuid(44).unwrap();
        assert_eq!(mkdirat(parent, directory, 0o750), Err(EACCES));
        assert_eq!(symlinkat(&target, parent, &path[..222]), Err(EACCES));
        seteuid(0).unwrap();
        fchmod(parent, 0o777).unwrap();
        seteuid(44).unwrap();
        mkdirat(parent, directory, 0o750).unwrap();
        symlinkat(&target, parent, &path).unwrap();
        assert_eq!(symlinkat(&target, parent, &path), Err(EEXIST));
        seteuid(0).unwrap();
        fchmod(parent, 0o755).unwrap();
        fchmodat(parent, &path, 0o400, AT_SYMLINK_NOFOLLOW).unwrap();
        fchownat(parent, &path, u32::MAX, 45, AT_SYMLINK_NOFOLLOW).unwrap();
        utimensat(parent, &path, Some([fixed; 2]), AT_SYMLINK_NOFOLLOW).unwrap();
    } else {
        let mut missing = path;
        missing[2] = b'm';
        assert_eq!(mkdirat(parent, &missing[..223], 0o750), Err(EROFS));
        assert_eq!(symlinkat(&target, parent, &missing[..222]), Err(EROFS));
        assert_eq!(fchmodat(parent, &path, 0o755, AT_SYMLINK_NOFOLLOW), Err(EROFS));
        assert_eq!(fstatat(parent, &path, 0).unwrap(), fstatat(parent, source, 0).unwrap());
    }
    let dir = fstatat(parent, directory, 0).unwrap();
    let link = fstatat(parent, &path, AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!((dir.st_uid, dir.st_mode & 0o777), (44, 0o750));
    assert_eq!((link.st_uid, link.st_mode, link.st_size), (44, S_IFLNK | 0o400, target.len() as i64));
    assert_eq!((link.st_gid, link.st_mtim), (45, fixed));
    let mut output = [0xa5; 224];
    assert_eq!(readlinkat(parent, &path, &mut output[..2]), Ok(2));
    assert_eq!(&output[..3], b"..\xa5");
    assert_eq!(readlinkat(parent, &path, &mut output), Ok(target.len()));
    assert_eq!(&output[..target.len()], &target);
    assert_eq!(output[target.len()], 0xa5);
    assert_eq!(readlinkat(parent, &path, &mut []), Ok(0));
    assert_eq!(readlinkat(parent, directory, &mut []), Err(EINVAL));
}

fn check_deep_volume(parent: i32, writable: bool, payload: &[u8]) {
    use dcpu32_user::config::{fpathconf, pathconf, PC_FILESIZEBITS};
    use dcpu32_user::resource::{getrlimit, setrlimit, Rlimit, RLIMIT_FSIZE};
    use dcpu32_user::signal::{sigprocmask, signal_bit, sigwait, SIGXFSZ, SIG_BLOCK, SIG_SETMASK};
    use dcpu32_user::{truncate, EFBIG};

    let cwd = open(b".", O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(parent).unwrap();
    let path = b"./via";
    let file = open(path, if writable { O_RDWR } else { O_RDONLY }).unwrap();
    assert_eq!(statvfs(path).unwrap(), fstatvfs(file).unwrap());
    let limit = fpathconf(file, PC_FILESIZEBITS).unwrap().unwrap();
    assert_eq!(pathconf(path, PC_FILESIZEBITS), Ok(Some(limit)));
    if writable {
        seteuid(45).unwrap();
        assert_eq!(truncate(path, 3), Err(EACCES));
        seteuid(0).unwrap();
        let old_limit = getrlimit(RLIMIT_FSIZE).unwrap();
        let bit = signal_bit(SIGXFSZ).unwrap();
        let old_mask = sigprocmask(SIG_BLOCK, Some(bit)).unwrap();
        setrlimit(RLIMIT_FSIZE, Rlimit { rlim_cur: 4, ..old_limit }).unwrap();
        assert_eq!(truncate(path, 5), Err(EFBIG));
        assert_eq!(sigwait(bit), Ok(SIGXFSZ));
        assert_eq!(fstat(file).unwrap().st_size, payload.len() as i64);
        truncate(path, 3).unwrap();
        assert_eq!(fstat(file).unwrap().st_size, 3);
        setrlimit(RLIMIT_FSIZE, old_limit).unwrap();
        sigprocmask(SIG_SETMASK, Some(old_mask)).unwrap();
        assert_eq!(pwrite(file, payload, 0), Ok(payload.len()));
        fsync(file).unwrap();
    } else {
        assert_eq!(truncate(path, 3), Err(EROFS));
    }
    close(file).unwrap();
    fchdir(cwd).unwrap();
    close(cwd).unwrap();
}

fn check_deep_metadata(parent: i32, name: &[u8], writable: bool) {
    use dcpu32_user::{faccessat, fchmodat, fchownat, fstatat, AT_EACCESS, EPERM, R_OK, W_OK};

    let fixed = Timespec::new(1_600_000_002, 0);
    if writable {
        fchmodat(parent, name, 0o622, 0).unwrap();
        seteuid(45).unwrap();
        assert_eq!(faccessat(parent, name, R_OK, 0), Ok(()));
        assert_eq!(faccessat(parent, name, R_OK, AT_EACCESS), Err(EACCES));
        assert_eq!(faccessat(parent, name, W_OK, AT_EACCESS), Ok(()));
        assert_eq!(fchmodat(parent, name, 0o644, 0), Err(EPERM));
        assert_eq!(fchownat(parent, name, 44, 45, 0), Err(EPERM));
        assert_eq!(utimensat(parent, name, Some([fixed; 2]), 0), Err(EPERM));
        seteuid(0).unwrap();
        faccessat(parent, name, W_OK, 0).unwrap();
        fchownat(parent, name, 44, 45, 0).unwrap();
        utimensat(parent, name, Some([fixed; 2]), 0).unwrap();
        fchmodat(parent, name, 0o640, 0).unwrap();
    } else {
        assert_eq!(faccessat(parent, name, W_OK, 0), Err(EROFS));
        assert_eq!(fchmodat(parent, name, 0o644, 0), Err(EROFS));
        assert_eq!(fchownat(parent, name, 44, 46, 0), Err(EROFS));
        assert_eq!(utimensat(parent, name, Some([fixed; 2]), 0), Err(EROFS));
    }
    let stat = fstatat(parent, name, 0).unwrap();
    assert_eq!((stat.st_uid, stat.st_gid, stat.st_mode & 0o777, stat.st_mtim), (44, 45, 0o640, fixed));
}

fn check_deep_cwd(parent: i32, source: &[u8], writable: bool) {
    use dcpu32_user::{chdir, fchmodat, fstatat, ERANGE};

    let saved = open(b".", O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(parent).unwrap();
    let mut parent_path = [0; CWD_MAX];
    let parent_path = getcwd(&mut parent_path).unwrap();
    let name = [b'n'; 220];
    if writable {
        fchmodat(parent, &name, 0o700, 0).unwrap();
        seteuid(45).unwrap();
        assert_eq!(chdir(&name), Err(EACCES));
        seteuid(0).unwrap();
        fchmodat(parent, &name, 0o711, 0).unwrap();
        seteuid(45).unwrap();
    }
    chdir(&name).unwrap();
    if writable {
        seteuid(0).unwrap();
    }
    assert_eq!(getcwd(&mut [0; CWD_MAX]), Err(ERANGE));
    let mut path = [0; CWD_MAX + 221];
    let current = getcwd(&mut path).unwrap();
    assert_eq!(current.strip_prefix(parent_path).and_then(|tail| tail.strip_prefix(b"/")),
               Some(name.as_slice()));
    let inode = fstatat(parent, source, 0).unwrap().st_ino;
    assert_eq!(stat(b"./via").unwrap().st_ino, inode);
    let renamed = [b'm'; 220];
    if writable {
        renameat(parent, &name, parent, &renamed).unwrap();
        assert_eq!(stat(b"./via").unwrap().st_ino, inode);
        let current = getcwd(&mut path).unwrap();
        assert_eq!(current.strip_prefix(parent_path).and_then(|tail| tail.strip_prefix(b"/")),
                   Some(renamed.as_slice()));
    }
    chdir(b"..").unwrap();
    assert_eq!(stat(b".").unwrap().st_ino, fstat(parent).unwrap().st_ino);
    if writable {
        renameat(parent, &renamed, parent, &name).unwrap();
        fchmodat(parent, &name, 0o750, 0).unwrap();
    }
    fchdir(saved).unwrap();
    close(saved).unwrap();
}

fn check_deep_exec(root: &[u8], parent: i32, writable: bool) {
    let directory = openat(parent, &[b'n'; 220], O_RDONLY | O_DIRECTORY, 0).unwrap();
    if writable {
        let path = if root == b"/" { b"/bin/cat".as_slice() } else { b"/storage/data/bin/cat" };
        let source = open(path, O_RDONLY).unwrap();
        let target = openat(directory, b"native", O_CREAT | O_EXCL | O_WRONLY, 0o111).unwrap();
        let mut buffer = [0; 1024];
        loop {
            let count = read(source, &mut buffer).unwrap();
            if count == 0 { break; }
            assert_eq!(write(target, &buffer[..count]), Ok(count));
        }
        fsync(target).unwrap();
        close(target).unwrap();
        close(source).unwrap();
    }
    let child = fork().unwrap();
    if child == 0 {
        fchdir(directory).unwrap();
        setuid(45).unwrap();
        assert_eq!(open(b"./native", O_RDONLY), Err(EACCES));
        match execve(b"./native", &[b"cat", b"/dev/null"], &[]) {
            Ok(never) => match never {},
            Err(error) => panic!("deep execve: {error}"),
        }
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(directory).unwrap();
}

fn check_deep_link(parent: i32, source: &[u8]) {
    use dcpu32_user::{fstatat, mkdirat, unlinkat, AT_REMOVEDIR, AT_SYMLINK_FOLLOW, EEXIST};

    mkdirat(parent, b"links", 0o755).unwrap();
    let dest = openat(parent, b"links", O_RDONLY | O_DIRECTORY, 0).unwrap();
    let alias = [b'h'; 220];
    let tmp = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(linkat(parent, source, tmp, b"cross-device", 0), Err(EXDEV));
    close(tmp).unwrap();
    seteuid(44).unwrap();
    assert_eq!(linkat(parent, source, dest, &alias, 0), Err(EACCES));
    seteuid(0).unwrap();
    linkat(parent, b"./via", dest, &alias, AT_SYMLINK_FOLLOW).unwrap();
    let info = fstatat(dest, &alias, 0).unwrap();
    assert_eq!(info, fstatat(parent, source, 0).unwrap());
    assert_eq!(info.st_nlink, 2);
    assert_eq!(linkat(parent, source, dest, &alias, 0), Err(EEXIST));
    unlinkat(dest, &alias, 0).unwrap();
    linkat(parent, b"./via", dest, &alias, 0).unwrap();
    let link = fstatat(dest, &alias, AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!(link, fstatat(parent, b"via", AT_SYMLINK_NOFOLLOW).unwrap());
    assert_eq!((link.st_mode & S_IFMT, link.st_nlink), (S_IFLNK, 2));
    unlinkat(dest, &alias, 0).unwrap();
    close(dest).unwrap();
    unlinkat(parent, b"links", AT_REMOVEDIR).unwrap();
}

fn check_deep_rename(parent: i32, source: &[u8]) {
    use dcpu32_user::{fstatat, mkdirat, unlinkat, AT_REMOVEDIR, EPERM};

    mkdirat(parent, b"destination", 0o777).unwrap();
    let dest = openat(parent, b"destination", O_RDONLY | O_DIRECTORY, 0).unwrap();
    fchmod(dest, 0o777).unwrap();
    let target = [b'z'; 220];
    let replaced = openat(dest, &target, O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
    assert_eq!(write(replaced, b"r"), Ok(1));
    let inode = fstatat(parent, source, 0).unwrap().st_ino;

    let tmp = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(renameat(parent, source, tmp, b"cross-device"), Err(EXDEV));
    close(tmp).unwrap();
    fchmod(parent, 0o1777).unwrap();
    seteuid(45).unwrap();
    assert_eq!(renameat(parent, source, dest, &target), Err(EPERM));
    seteuid(0).unwrap();
    fchmod(dest, 0o1777).unwrap();
    seteuid(44).unwrap();
    assert_eq!(renameat(parent, source, dest, &target), Err(EPERM));
    seteuid(0).unwrap();
    fchmod(dest, 0o777).unwrap();
    seteuid(44).unwrap();
    renameat(parent, source, dest, &target).unwrap();
    seteuid(0).unwrap();
    assert_eq!(fstatat(parent, source, 0), Err(ENOENT));
    assert_eq!(fstatat(dest, &target, 0).unwrap().st_ino, inode);
    assert_eq!(fstat(replaced).unwrap().st_nlink, 0);
    let mut data = [0];
    assert_eq!(pread(replaced, &mut data, 0), Ok(1));
    assert_eq!(&data, b"r");
    close(replaced).unwrap();
    renameat(dest, &target, parent, b"moved").unwrap();
    renameat(parent, b"moved", parent, source).unwrap();
    close(dest).unwrap();
    unlinkat(parent, b"destination", AT_REMOVEDIR).unwrap();
}

fn check_deep_unlink(parent: i32, target: &[u8], payload: &[u8]) -> i32 {
    use dcpu32_user::{fstatat, unlinkat, AT_REMOVEDIR, ENOTDIR, EPERM};

    let file = openat(parent, b"via", O_RDONLY, 0).unwrap();
    assert_eq!(unlinkat(parent, target, AT_REMOVEDIR), Err(ENOTDIR));
    fchmod(parent, 0o1777).unwrap();
    let free_blocks = fstatvfs(parent).unwrap().f_bfree;
    seteuid(45).unwrap();
    assert_eq!(unlinkat(parent, target, 0), Err(EPERM));
    seteuid(0).unwrap();
    seteuid(44).unwrap();
    unlinkat(parent, target, 0).unwrap();
    seteuid(0).unwrap();
    assert_eq!(fstatat(parent, target, 0), Err(ENOENT));
    assert_eq!(fstatat(parent, b"via", 0), Err(ENOENT));
    assert_eq!(fstatat(parent, b"via", AT_SYMLINK_NOFOLLOW).unwrap().st_mode & S_IFMT, S_IFLNK);
    assert_eq!(fstat(file).unwrap().st_nlink, 0);
    assert_eq!(fstatvfs(parent).unwrap().f_bfree, free_blocks);
    let mut data = [0; 11];
    assert_eq!(read(file, &mut data), Ok(payload.len()));
    assert_eq!(&data, payload);
    close(file).unwrap();
    assert_eq!(fstatvfs(parent).unwrap().f_bfree, free_blocks + 1);
    close(parent).unwrap();
    write(1, b"exFAT deep unlink ok\n").unwrap();
    0
}

fn check_long_names() {
    use dcpu32_os_abi::{CALL_WRITE_BUFFER, SERVER_PID};
    use dcpu32_user::{
        chdir,
        dirent::{DirEntry, NAME_MAX},
        read_dir, ENAMETOOLONG, EOVERFLOW,
    };
    const LEGACY_GETDENTS: u32 = 27;
    let mut name = [0; NAME_MAX];
    for character in name.chunks_exact_mut(3) {
        character.copy_from_slice("界".as_bytes());
    }
    let work = open(b"/work", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(
        openat(work, &[b'x'; 256], O_CREAT | O_EXCL | O_RDWR, 0o644),
        Err(ENAMETOOLONG)
    );
    let file = openat(work, &name, O_CREAT | O_EXCL | O_RDWR, 0o644).unwrap();
    assert_eq!(write(file, b"x"), Ok(1));
    close(file).unwrap();
    let mut old = [0; 272];
    let mut overflow = false;
    for _ in 0..3 {
        let reply = unsafe {
            dcpu32_guest::syscall(
                CALL_WRITE_BUFFER,
                SERVER_PID,
                [
                    LEGACY_GETDENTS,
                    work as u32,
                    old.as_mut_ptr() as u32,
                    old.len() as u32,
                ],
            )
        };
        if reply.words[0] == EOVERFLOW {
            overflow = true;
            break;
        }
        assert_eq!(reply.words[..2], [0, old.len() as u32]);
        assert_eq!(u16::from_le_bytes([old[8], old[9]]), 272);
        assert!(old[16..].starts_with(b"."));
    }
    assert!(overflow);
    let mut entry = [DirEntry::EMPTY];
    assert_eq!(read_dir(work, &mut entry, 0), Ok(1));
    assert_eq!(entry[0].name(), name);
    renameat(work, &name, work, b"short").unwrap();
    unlink(b"/work/short").unwrap();
    close(work).unwrap();

    let mut path = [0; NAME_MAX + 1];
    path[0] = b'/';
    path[1..].copy_from_slice(&name);
    mkdir(&path, 0o755).unwrap();
    chdir(&path).unwrap();
    let mut cwd = [0; CWD_MAX];
    assert_eq!(getcwd(&mut cwd), Ok(path.as_slice()));
    chdir(b"/").unwrap();
    rmdir(&path).unwrap();
}

fn crash_probe() -> i32 {
    let file = open_mode(b"/durable", O_CREAT | O_EXCL | O_RDWR | O_DSYNC, 0o644).unwrap();
    assert_eq!(write(file, b"durable before crash\n"), Ok(21));
    fdatasync(file).unwrap();
    write(1, b"exFAT durable with fd open\n").unwrap();
    assert_eq!(read(0, &mut [0; 1]), Ok(1));
    pwrite(file, b"x", 8 << 20).unwrap();
    write(1, b"exFAT allocation finished\n").unwrap();
    read(0, &mut [0; 2]).unwrap();
    close(file).unwrap();
    0
}
