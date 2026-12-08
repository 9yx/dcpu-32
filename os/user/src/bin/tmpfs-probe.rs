#![no_std]
#![no_main]

use dcpu32_os_abi::{CALL_READ_BUFFER, IO_BUFFER_MAX, SERVER_PID};
use dcpu32_user::{
    chdir, close, dup, exit, fchdir, fcntl, fork, fstat, fstatat, fstatvfs, ftruncate, getcwd, link,
    linkat, lseek, mkdir, mkdirat, open, open_mode, openat, read, read_dir, rename, renameat, rmdir, stat, statvfs,
    unlink, unlinkat, waitpid, write, AT_FDCWD, AT_REMOVEDIR, AT_SYMLINK_FOLLOW,
    AT_SYMLINK_NOFOLLOW, EBADF, EBUSY, EEXIST, EFBIG, EISDIR, EMFILE, ENAMETOOLONG, ENOENT, ENOSPC,
    ENOTDIR, ENOTEMPTY, EPERM, EXDEV, F_GETFL, F_SETFL, O_APPEND,
    O_CREAT, O_DIRECTORY, O_EXCL, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY, SEEK_CUR, SEEK_END, SEEK_SET,
};
use dcpu32_user::{dirent::{DirEntry, DT_DIR}, stat::{S_IFDIR, S_IFREG}};
#[path = "probes/file_allocation.rs"]
mod file_allocation;

dcpu32_user::entry!(run);

fn check_mount() {
    assert_eq!(stat(b"/tmp/hidden"), Err(ENOENT));
    let root = open(b"/", O_RDONLY | O_DIRECTORY).unwrap();
    assert_eq!(open_mode(b"/", O_RDONLY | O_CREAT, 0o600), Err(EISDIR));
    assert_eq!(openat(root, b"tmp", O_RDONLY | O_CREAT, 0o600), Err(EISDIR));
    assert_eq!(openat(root, b"tmp", O_RDONLY | O_CREAT | O_EXCL, 0o600), Err(EEXIST));
    let mut entries = [DirEntry::EMPTY; 2];
    let mut mounts = 0;
    loop {
        let count = read_dir(root, &mut entries, 0).unwrap();
        if count == 0 {
            break;
        }
        for entry in &entries[..count] {
            if entry.name() == b"tmp" {
                assert_eq!(entry.d_type, DT_DIR);
                assert_eq!(entry.d_ino, stat(b"/tmp").unwrap().st_ino);
                assert_eq!(fstatat(root, b"tmp", 0), stat(b"/tmp"));
                mounts += 1;
            }
        }
    }
    assert_eq!(mounts, 1);
    close(root).unwrap();
}

fn check_space(dir: i32) {
    let initial = fstatvfs(dir).unwrap();
    assert_eq!(statvfs(b"/tmp"), Ok(initial));
    assert!(initial.f_frsize != 0 && initial.f_bavail != 0 && initial.f_favail != 0);
    let file = openat(dir, b"space", O_RDWR | O_CREAT | O_EXCL, 0o600).unwrap();
    let alias = dup(file).unwrap();
    let used = fstatvfs(file).unwrap();
    assert_eq!(used.f_bfree + 1, initial.f_bfree);
    assert_eq!(used.f_ffree + 1, initial.f_ffree);
    assert_eq!(used.f_bavail, used.f_bfree);
    assert_eq!(used.f_favail, used.f_ffree);
    assert_eq!(statvfs(b"/tmp/space"), Ok(used));
    unlinkat(dir, b"space", 0).unwrap();
    assert_eq!(statvfs(b"/tmp/space"), Err(ENOENT));
    close(file).unwrap();
    assert_eq!(fstatvfs(alias), Ok(used));
    assert_eq!(statvfs(b"/tmp"), Ok(used));
    close(alias).unwrap();
    assert_eq!(fstatvfs(dir), Ok(initial));

    mkdirat(dir, b"space", 0o700).unwrap();
    let used = statvfs(b"/tmp/space").unwrap();
    assert_eq!(used.f_bfree, initial.f_bfree);
    assert_eq!(used.f_ffree + 1, initial.f_ffree);
    unlinkat(dir, b"space", AT_REMOVEDIR).unwrap();
    assert_eq!(fstatvfs(dir), Ok(initial));
}

fn check_append(fd: i32) {
    let append = open(b"record", O_WRONLY | O_APPEND).unwrap();
    let other = open(b"record", O_WRONLY).unwrap();
    let alias = dup(other).unwrap();
    assert_eq!(fcntl(other, F_SETFL, O_APPEND), Ok(0));
    assert_eq!(fcntl(alias, F_GETFL, 0), Ok((O_APPEND | O_WRONLY) as i32));
    assert_eq!(lseek(append, 0, SEEK_SET), Ok(0));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(write(alias, &[b'c'; 64]), Ok(64));
        exit(0);
    }
    assert_eq!(write(append, &[b'p'; 64]), Ok(64));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(fstat(fd).unwrap().st_size, 132);
    let mut bytes = [0; 128];
    assert_eq!(lseek(fd, 4, SEEK_SET), Ok(4));
    assert_eq!(read(fd, &mut bytes), Ok(128));
    assert!(bytes.as_slice() == [[b'c'; 64], [b'p'; 64]].as_flattened()
        || bytes.as_slice() == [[b'p'; 64], [b'c'; 64]].as_flattened());
    assert_eq!(read(other, &mut bytes), Err(EBADF));
    for fd in [append, other, alias] {
        close(fd).unwrap();
    }
}

fn check_resize(fd: i32) {
    let offset = lseek(fd, 0, SEEK_CUR).unwrap();
    let before = fstat(fd).unwrap();
    assert_eq!(ftruncate(fd, -1), Err(22));
    assert_eq!(ftruncate(fd, 1 << 40), Err(EFBIG));
    assert_eq!(fstat(fd), Ok(before));

    assert_eq!(ftruncate(fd, 8), Ok(()));
    assert_eq!(fstat(fd).unwrap().st_size, 8);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(offset));
    assert_eq!(ftruncate(fd, 16), Ok(()));
    assert_eq!(stat(b"record").unwrap().st_size, 16);
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(offset));
    assert_eq!(lseek(fd, 4, SEEK_SET), Ok(4));
    let mut bytes = [0xff; 12];
    assert_eq!(read(fd, &mut bytes), Ok(12));
    assert_eq!(&bytes[..4], &[0xa5; 4]);
    assert_eq!(&bytes[4..], &[0; 8]);
}

fn check_unlink(dir: i32) {
    assert_eq!(unlink(b"/tmp"), Err(EBUSY));
    assert_eq!(unlink(b"/"), Err(EPERM));
    assert_eq!(unlink(b"record/"), Err(ENOTDIR));
    let old = open(b"record", O_RDWR).unwrap();
    let alias = dup(old).unwrap();
    let independent = open(b"record", O_RDONLY).unwrap();
    let inode = fstat(old).unwrap().st_ino;
    assert_eq!(write(old, b"old"), Ok(3));
    assert_eq!(unlink(b"record"), Ok(()));
    assert_eq!(unlink(b"record"), Err(ENOENT));
    assert_eq!(stat(b"record"), Err(ENOENT));
    assert_eq!(fstat(alias).unwrap().st_nlink, 0);
    assert_eq!(open(b"record", O_CREAT | O_EXCL | O_RDWR), Err(ENOSPC));

    assert_eq!(lseek(dir, 0, SEEK_SET), Ok(0));
    let mut entries = [DirEntry::EMPTY; 4];
    loop {
        let count = read_dir(dir, &mut entries, 0).unwrap();
        if count == 0 {
            break;
        }
        assert!(entries[..count].iter().all(|entry| entry.name() != b"record"));
    }

    assert_eq!(unlink(b"a"), Ok(()));
    let new = open(b"record", O_CREAT | O_EXCL | O_RDWR).unwrap();
    let info = fstat(new).unwrap();
    assert_eq!((info.st_nlink, info.st_size), (1, 0));
    assert_ne!(info.st_ino, inode);
    assert_eq!(write(new, b"new"), Ok(3));
    assert_eq!(ftruncate(alias, 3), Ok(()));
    close(old).unwrap();
    close(alias).unwrap();
    assert_eq!(open(b"fresh", O_CREAT | O_RDWR), Err(ENOSPC));
    let mut bytes = [0; 4];
    assert_eq!(read(independent, &mut bytes), Ok(3));
    assert_eq!(&bytes[..3], b"old");
    close(independent).unwrap();

    let fresh = open(b"fresh", O_CREAT | O_RDWR).unwrap();
    assert_eq!(fstat(fresh).unwrap().st_size, 0);
    assert_eq!(ftruncate(fresh, 4), Ok(()));
    assert_eq!(read(fresh, &mut bytes), Ok(4));
    assert_eq!(bytes, [0; 4]);
    assert_eq!(lseek(new, 0, SEEK_SET), Ok(0));
    assert_eq!(read(new, &mut bytes), Ok(3));
    assert_eq!(&bytes[..3], b"new");
    close(fresh).unwrap();
    close(new).unwrap();
}

fn check_names() {
    const RENAME_OP: u32 = 36;
    const EFAULT: u32 = 14;
    const EINVAL: u32 = 22;
    let source = open(b"source", O_CREAT | O_EXCL | O_RDWR).unwrap();
    let target = open(b"target", O_CREAT | O_EXCL | O_RDWR).unwrap();
    assert_eq!(write(source, b"src"), Ok(3));
    assert_eq!(write(target, b"old"), Ok(3));
    let old_target = fstat(target).unwrap();

    // A split that lies, an ordinary call without a grant and a range
    // crossing into an unmapped page must all leave both names intact.
    let pair = b"sourcetarget";
    for (call, split, address, errno) in [
        (CALL_READ_BUFFER, 13, pair.as_ptr() as u32, EINVAL),
        (1, 6, pair.as_ptr() as u32, EINVAL),
        (CALL_READ_BUFFER, 6, 0x7fff_fff8, EFAULT),
    ] {
        let reply = unsafe {
            dcpu32_guest::syscall(call, SERVER_PID, [RENAME_OP, split, address, pair.len() as u32])
        };
        assert_eq!(reply.words[0], errno);
        assert_eq!(stat(b"source"), fstat(source));
        assert_eq!(stat(b"target"), Ok(old_target));
    }
    assert_eq!(rename(b"absent", b"target"), Err(ENOENT));
    assert_eq!(rename(b"source", b"absent/child"), Err(ENOENT));
    assert_eq!(rename(b"source", b"missing/"), Err(ENOTDIR));
    assert_eq!(rename(b"source", b"../tmp/."), Err(EINVAL));
    assert_eq!(rename(b"source", b"bad\0name"), Err(EINVAL));
    assert_eq!(rename(b"source", b"/other"), Err(EXDEV));
    assert_eq!(link(b"source", b"/other"), Err(EXDEV));
    assert_eq!(link(b"/tmp", b"directory-link"), Err(EPERM));
    assert_eq!(link(b"source", &[b'x'; 258]), Err(ENAMETOOLONG));
    assert_eq!(stat(b"target"), Ok(old_target));

    assert_eq!(link(b"source", b"alias"), Ok(()));
    assert_eq!(link(b"source", b"alias"), Err(EEXIST));
    assert_eq!(rename(b"source", b"alias"), Ok(()));
    assert_eq!(stat(b"source"), stat(b"alias"));
    assert_eq!(stat(b"alias").unwrap().st_nlink, 2);
    assert_eq!(rename(b"./source", b"/tmp/target"), Ok(()));
    assert_eq!(stat(b"source"), Err(ENOENT));
    assert_eq!(stat(b"target"), fstat(source));
    assert_eq!(stat(b"target"), stat(b"alias"));
    assert_eq!(fstat(target).unwrap().st_nlink, 0);

    let dir = open(b".", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(4));
    assert_eq!(entries[2].name(), b"target");
    assert_eq!(entries[3].name(), b"alias");
    assert_eq!(entries[2].d_ino, entries[3].d_ino);
    assert_eq!(entries[2].d_ino, fstat(source).unwrap().st_ino);
    close(dir).unwrap();

    let mut bytes = [0; 3];
    assert_eq!(lseek(target, 0, SEEK_SET), Ok(0));
    assert_eq!(read(target, &mut bytes), Ok(3));
    assert_eq!(&bytes, b"old");
    let current = open(b"target", O_RDONLY).unwrap();
    assert_eq!(read(current, &mut bytes), Ok(3));
    assert_eq!(&bytes, b"src");
    assert_eq!(unlink(b"alias"), Ok(()));
    assert_eq!(fstat(source).unwrap().st_nlink, 1);
    assert_eq!(unlink(b"target"), Ok(()));
    assert_eq!(fstat(source).unwrap().st_nlink, 0);
    for fd in [source, target, current] {
        close(fd).unwrap();
    }
}

fn check_full_namespace() {
    use dcpu32_user::{config::{fpathconf, PC_LINK_MAX}, EMLINK};
    let name = |index: u8| [b'l', b'a' + index / 26, b'a' + index % 26];
    let fd = open(b"full", O_CREAT | O_EXCL | O_RDWR).unwrap();
    assert_eq!(fpathconf(fd, PC_LINK_MAX), Ok(Some(32)));
    for index in 0..31 {
        assert_eq!(link(b"full", &name(index)), Ok(()));
    }
    assert_eq!(link(b"full", b"extra"), Err(EMLINK));
    assert_eq!(link(b"full", &name(0)), Err(EEXIST));
    let spare = open(b"spare", O_CREAT | O_EXCL | O_RDWR).unwrap();
    for index in 31..61 {
        assert_eq!(link(b"spare", &name(index)), Ok(()));
    }
    close(open(b"filler", O_CREAT | O_EXCL | O_RDWR).unwrap()).unwrap();
    assert_eq!(fstat(spare).unwrap().st_nlink, 31);
    assert_eq!(link(b"spare", b"extra"), Err(ENOSPC));
    assert_eq!(open(b"extra", O_CREAT | O_RDWR), Err(ENOSPC));
    assert_eq!(stat(b"extra"), Err(ENOENT));
    assert_eq!(fstat(fd).unwrap().st_nlink, 32);
    assert_eq!(rename(b"full", b"renamed"), Ok(()));
    assert_eq!(rename(b"renamed", &name(0)), Ok(()));
    assert_eq!(stat(b"full"), Err(ENOENT));
    assert_eq!(stat(b"renamed"), fstat(fd));
    assert_eq!(fstat(fd).unwrap().st_nlink, 32);
    unlink(b"filler").unwrap();
    assert_eq!(link(b"spare", b"extra"), Ok(()));
    assert_eq!(fstat(spare).unwrap().st_nlink, 32);
    for index in 0..61 {
        unlink(&name(index)).unwrap();
    }
    unlink(b"spare").unwrap();
    unlink(b"extra").unwrap();
    close(spare).unwrap();
    unlink(b"renamed").unwrap();
    close(fd).unwrap();
}

fn check_directories() {
    assert_eq!(mkdir(b"missing/child", 0o755), Err(ENOENT));
    assert_eq!(mkdir(b"/tmp", 0o755), Err(EEXIST));
    mkdir(b"top/", 0o750).unwrap();
    mkdir(b"top/inner", 0o755).unwrap();
    mkdir(b"destination", 0o755).unwrap();
    assert_eq!(stat(b"top").unwrap().st_mode, S_IFDIR | 0o750);
    assert_eq!(stat(b"top").unwrap().st_nlink, 3);
    assert_eq!(rmdir(b"top"), Err(ENOTEMPTY));
    assert_eq!(unlink(b"top"), Err(EPERM));
    assert_eq!(rmdir(b"top/."), Err(22));

    let file = open(b"top/inner/file", O_CREAT | O_RDWR).unwrap();
    assert_eq!(write(file, b"abc"), Ok(3));
    close(file).unwrap();
    let inner = open(b"top/inner", O_RDONLY | O_DIRECTORY).unwrap();
    let inode = fstat(inner).unwrap().st_ino;
    fchdir(inner).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(getcwd(&mut [0; 30]).unwrap(), b"/tmp/top/inner");
        assert_eq!(rename(b"/tmp/top", b"/tmp/destination/moved///"), Ok(()));
        assert_eq!(getcwd(&mut [0; 30]).unwrap(), b"/tmp/destination/moved/inner");
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(getcwd(&mut [0; 30]).unwrap(), b"/tmp/destination/moved/inner");
    assert_eq!(stat(b"/tmp/top"), Err(ENOENT));
    assert_eq!(stat(b".").unwrap().st_ino, inode);
    assert_eq!(stat(b"file").unwrap().st_size, 3);
    assert_eq!(rmdir(b"file"), Err(ENOTDIR));
    assert_eq!(rename(b"/tmp/destination", b"loop"), Err(22));
    assert_eq!(rename(b"file", b"/tmp/destination"), Err(21));
    assert_eq!(rename(b"/tmp/destination/moved", b"file"), Err(ENOTDIR));
    mkdir(b"/tmp/empty", 0o755).unwrap();
    assert_eq!(rename(b"/tmp/empty", b"/tmp/destination/moved"), Err(ENOTEMPTY));
    mkdir(b"/tmp/victim", 0o755).unwrap();
    let replaced = open(b"/tmp/victim", O_RDONLY | O_DIRECTORY).unwrap();
    let replacement = stat(b"/tmp/empty").unwrap().st_ino;
    rename(b"/tmp/empty", b"/tmp/victim").unwrap();
    assert_eq!(stat(b"/tmp/victim").unwrap().st_ino, replacement);
    assert_eq!(fstat(replaced).unwrap().st_nlink, 0);
    close(replaced).unwrap();

    assert_eq!(link(b"file", b"/tmp/alias-in-parent"), Ok(()));
    assert_eq!(stat(b"file"), stat(b"/tmp/alias-in-parent"));
    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(inner, &mut entries, 0), Ok(3));
    assert_eq!(entries[0].d_ino, inode);
    assert_eq!(entries[1].d_ino, stat(b"..").unwrap().st_ino);
    assert_eq!(entries[2].name(), b"file");
    unlink(b"file").unwrap();
    unlink(b"/tmp/alias-in-parent").unwrap();

    let path = b"/tmp/destination/moved/inner";
    rmdir(path).unwrap();
    assert_eq!(getcwd(&mut [0; 30]), Err(ENOENT));
    assert_eq!(fstat(inner).unwrap().st_nlink, 0);
    assert_eq!(lseek(inner, 0, SEEK_SET), Ok(0));
    assert_eq!(read_dir(inner, &mut entries, 0), Ok(0));
    assert_eq!(mkdir(b"new", 0o755), Err(ENOENT));
    mkdir(path, 0o755).unwrap();
    assert_ne!(stat(path).unwrap().st_ino, inode);
    fchdir(inner).unwrap();
    assert_eq!(getcwd(&mut [0; 30]), Err(ENOENT));
    close(inner).unwrap();
    chdir(b"/tmp").unwrap();
    for path in [path.as_slice(), b"destination/moved", b"destination", b"victim"] {
        rmdir(path).unwrap();
    }
}

fn check_directory_capacity() {
    let label = |suffix: u8| [b'/', b't', b'm', b'p', b'/', suffix];
    mkdir(b"retired", 0o755).unwrap();
    chdir(b"retired").unwrap();
    rmdir(b"/tmp/retired").unwrap();
    for suffix in b'a'..=b'o' {
        mkdir(&label(suffix), 0o755).unwrap();
    }
    assert_eq!(mkdir(b"/tmp/extra", 0o755), Err(ENOSPC));
    chdir(b"/tmp").unwrap();
    mkdir(b"extra", 0o755).unwrap();
    for suffix in b'a'..=b'o' {
        rmdir(&label(suffix)).unwrap();
    }
    rmdir(b"extra").unwrap();
}

fn check_path_limit() {
    use dcpu32_user::{readlink, realpath, symlink, ERANGE, PATH_MAX};

    let mut path = [b'x'; PATH_MAX];
    path[..5].copy_from_slice(b"/tmp/");
    let parents = [260, 516, 772];
    for end in parents {
        mkdir(&path[..end], 0o755).unwrap();
        path[end] = b'/';
    }
    let longest = &path[..PATH_MAX - 1];
    mkdir(longest, 0o755).unwrap();
    let dir = open(longest, O_RDONLY | O_DIRECTORY).unwrap();
    fchdir(dir).unwrap();
    let mut output = [0xa5; PATH_MAX];
    assert_eq!(getcwd(&mut output[..PATH_MAX - 1]), Err(ERANGE));
    assert_eq!(getcwd(&mut output), Ok(longest));
    assert_eq!(output[PATH_MAX - 1], 0);
    assert_eq!(realpath(b".", &mut output), Ok(longest));
    assert_eq!(stat(&path), Err(ENAMETOOLONG));
    mkdir(b"overflow", 0o755).unwrap();
    rmdir(b"overflow").unwrap();
    check_deep_special(dir);

    symlink(longest, b"/tmp/deep-link").unwrap();
    assert_eq!(readlink(b"/tmp/deep-link", &mut output), Ok(PATH_MAX - 1));
    assert_eq!(&output[..PATH_MAX - 1], longest);
    assert_eq!(realpath(b"/tmp/deep-link", &mut output), Ok(longest));
    unlink(b"/tmp/deep-link").unwrap();

    chdir(b"/tmp").unwrap();
    mkdir(b"wide", 0o755).unwrap();
    mkdir(b"wide/descendant", 0o755).unwrap();
    let wide = open(b"wide", O_RDONLY | O_DIRECTORY).unwrap();
    rename(b"wide", longest).unwrap();
    assert_eq!(fstat(wide), stat(longest));
    assert_eq!(fstat(dir).unwrap().st_nlink, 0);
    assert!(fstatat(wide, b"descendant", 0).is_ok());
    unlinkat(wide, b"descendant", AT_REMOVEDIR).unwrap();
    close(dir).unwrap();
    let dir = wide;

    let mut renamed = path;
    renamed[PATH_MAX - 2] = b'y';
    let new = &renamed[..PATH_MAX - 1];
    rename(longest, new).unwrap();
    assert_eq!(stat(longest), Err(ENOENT));
    fchdir(dir).unwrap();
    assert_eq!(getcwd(&mut output), Ok(new));
    chdir(b"/tmp").unwrap();
    close(dir).unwrap();
    rmdir(new).unwrap();
    for end in parents.into_iter().rev() {
        rmdir(&path[..end]).unwrap();
    }
}

fn check_deep_special(dir: i32) {
    use dcpu32_user::{
        futimens, mkfifoat, readv, writev, EAGAIN, WNOHANG,
        stat::Timespec,
        time::{clock_settime, CLOCK_REALTIME},
        socket::{accept, bind, connect, listen, socket, UnixAddress, AF_UNIX, SOCK_STREAM},
        stat::{S_IFIFO, S_IFMT},
        symlinkat, EADDRINUSE, O_NONBLOCK,
    };

    let pipe = b"./channel";
    assert_eq!(mkfifoat(dir, b"./missing/", 0o640), Err(ENOENT));
    mkfifoat(dir, pipe, 0o640).unwrap();
    assert_eq!(mkfifoat(dir, pipe, 0o640), Err(EEXIST));
    assert_eq!(fstatat(dir, pipe, 0).unwrap().st_mode & S_IFMT, S_IFIFO);
    let reader = openat(dir, pipe, O_RDONLY | O_NONBLOCK, 0).unwrap();
    let writer = openat(dir, pipe, O_WRONLY | O_NONBLOCK, 0).unwrap();
    let now = 1_700_000_000;
    let old = Timespec::new(now - 100, 0);
    clock_settime(CLOCK_REALTIME, Timespec::new(now, 0)).unwrap();
    futimens(reader, Some([old; 2])).unwrap();
    let before = fstat(reader).unwrap();
    let mut byte = [0];
    assert_eq!(read(reader, &mut []), Ok(0));
    assert_eq!(read(reader, &mut byte), Err(EAGAIN));
    assert_eq!(write(writer, b""), Ok(0));
    assert_eq!(fstat(reader).unwrap(), before);

    clock_settime(CLOCK_REALTIME, Timespec::new(now + 4, 0)).unwrap();
    assert_eq!(writev(writer, &[b"p", b"q"]), Ok(2));
    let written = fstat(reader).unwrap();
    assert_eq!(written.st_atim, old);
    assert_eq!(written.st_mtim.tv_sec, now + 4);
    assert_eq!(written.st_ctim.tv_sec, now + 4);

    clock_settime(CLOCK_REALTIME, Timespec::new(now + 8, 0)).unwrap();
    let mut last = [0];
    assert_eq!(readv(reader, &mut [&mut byte, &mut last]), Ok(2));
    assert_eq!((byte, last), (*b"p", *b"q"));
    let consumed = fstat(reader).unwrap();
    assert_eq!(consumed.st_atim.tv_sec, now + 8);
    assert_eq!(consumed.st_mtim, written.st_mtim);
    assert_eq!(consumed.st_ctim, written.st_ctim);

    fcntl(reader, F_SETFL, 0).unwrap();
    let child = fork().unwrap();
    if child == 0 {
        close(writer).unwrap();
        assert_eq!(read(reader, &mut byte), Ok(1));
        assert_eq!(byte, *b"r");
        assert_eq!(fstat(reader).unwrap().st_atim.tv_sec, now + 12);
        exit(0);
    }
    for _ in 0..16 {
        assert_eq!(waitpid(child, WNOHANG), Ok((0, 0)));
    }
    assert_eq!(fstat(reader).unwrap(), consumed);
    clock_settime(CLOCK_REALTIME, Timespec::new(now + 12, 0)).unwrap();
    assert_eq!(write(writer, b"r"), Ok(1));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    let resumed = fstat(reader).unwrap();

    close(writer).unwrap();
    clock_settime(CLOCK_REALTIME, Timespec::new(now + 16, 0)).unwrap();
    assert_eq!(read(reader, &mut byte), Ok(0));
    let eof = fstat(reader).unwrap();
    assert_eq!(eof.st_atim.tv_sec, now + 16);
    assert_eq!(eof.st_ctim, resumed.st_ctim);
    close(reader).unwrap();
    unlinkat(dir, pipe, 0).unwrap();

    let original = b"./service";
    let renamed = b"./moved-socket";
    let alias = b"./socket-alias";
    let address = UnixAddress::new(original).unwrap();
    let listener = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    bind(listener, &address).unwrap();
    listen(listener, 1).unwrap();
    let client = socket(AF_UNIX, SOCK_STREAM, 0).unwrap();
    assert_eq!(bind(client, &address), Err(EADDRINUSE));
    renameat(dir, original, dir, renamed).unwrap();
    symlinkat(b"moved-socket", dir, alias).unwrap();
    connect(client, &UnixAddress::new(alias).unwrap()).unwrap();
    let (peer, _) = accept(listener).unwrap();
    assert_eq!(write(client, b"s"), Ok(1));
    assert_eq!(read(peer, &mut byte), Ok(1));
    assert_eq!(&byte, b"s");
    for fd in [peer, client, listener] {
        close(fd).unwrap();
    }
    unlinkat(dir, alias, 0).unwrap();
    unlinkat(dir, renamed, 0).unwrap();
}

fn check_at(root: i32) {
    const OPENAT_OP: u32 = 42;
    const EINVAL: u32 = 22;
    chdir(b"/").unwrap();
    mkdirat(root, b"left", 0o750).unwrap();
    mkdirat(-1, b"/tmp/right", 0o750).unwrap();
    let left = openat(-1, b"/tmp/left", O_RDONLY | O_DIRECTORY, 0).unwrap();
    let right = openat(root, b"right", O_RDONLY | O_DIRECTORY, 0).unwrap();
    mkdirat(left, b"sub", 0o755).unwrap();
    let file = openat(left, b"sub/data", O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
    write(file, b"abc").unwrap();
    assert_eq!(fstatat(-1, b"sub/data", 0), Err(EBADF));
    assert_eq!(fstatat(file, b"data", 0), Err(ENOTDIR));
    assert_eq!(fstatat(left, b"sub/data", AT_REMOVEDIR), Err(EINVAL));
    assert_eq!(fstatat(left, b"sub/data", AT_SYMLINK_NOFOLLOW), fstat(file));
    assert_eq!(fstatat(-1, b"/tmp/left/sub/data", 0), fstat(file));
    assert_eq!(openat(-1, b"", O_RDONLY, 0), Err(ENOENT));

    // Both ordinary IPC and the wrong grant direction must fail before O_CREAT.
    let input = b"B\0\0\0\0\0\0\0forged";
    for call in [1, dcpu32_os_abi::CALL_WRITE_BUFFER] {
        let reply = unsafe {
            dcpu32_guest::syscall(
                call, SERVER_PID, [OPENAT_OP, left as u32, input.as_ptr() as u32, input.len() as u32],
            )
        };
        assert_eq!(reply.words[0], EINVAL);
    }
    assert_eq!(fstatat(left, b"forged", 0), Err(ENOENT));

    renameat(root, b"left", root, b"transit/").unwrap();
    assert_eq!(fstatat(root, b"transit", 0), fstat(left));
    renameat(root, b"transit", -1, b"/tmp/moved").unwrap();
    assert_eq!(fstatat(left, b"sub/data", 0), fstat(file));
    let reopened = openat(left, b"sub/data", O_RDONLY, 0).unwrap();
    let mut bytes = [0; 3];
    assert_eq!(read(reopened, &mut bytes), Ok(3));
    assert_eq!(&bytes, b"abc");
    close(reopened).unwrap();
    assert_eq!(renameat(left, b"sub/data", -1, b"bad"), Err(EBADF));
    assert_eq!(fstatat(left, b"sub/data", 0), fstat(file));
    renameat(left, b"sub/data", right, b"renamed").unwrap();
    assert_eq!(fstatat(left, b"sub/data", 0), Err(ENOENT));
    assert_eq!(fstatat(right, b"renamed", 0), fstat(file));
    assert_eq!(linkat(right, b"renamed", left, b"alias", AT_REMOVEDIR), Err(EINVAL));
    linkat(right, b"renamed", left, b"alias", AT_SYMLINK_FOLLOW).unwrap();
    assert_eq!(fstat(file).unwrap().st_nlink, 2);
    assert_eq!(fstatat(AT_FDCWD, b"tmp/moved/alias", 0), fstat(file));
    assert_eq!(unlinkat(left, b"alias", AT_SYMLINK_NOFOLLOW), Err(EINVAL));
    unlinkat(left, b"alias", 0).unwrap();
    unlinkat(right, b"renamed", 0).unwrap();
    assert_eq!(fstat(file).unwrap().st_nlink, 0);
    close(file).unwrap();

    unlinkat(left, b"sub", AT_REMOVEDIR).unwrap();
    unlinkat(root, b"moved", AT_REMOVEDIR).unwrap();
    mkdirat(root, b"moved", 0o755).unwrap();
    assert_eq!(fstat(left).unwrap().st_nlink, 0);
    assert_eq!(openat(left, b"new", O_CREAT | O_RDWR, 0o640), Err(ENOENT));
    assert_eq!(fstatat(left, b"/tmp/moved", 0), stat(b"/tmp/moved"));
    assert_eq!(getcwd(&mut [0; 2]).unwrap(), b"/");
    close(left).unwrap();
    close(right).unwrap();
    unlinkat(root, b"moved", AT_REMOVEDIR).unwrap();
    unlinkat(root, b"right", AT_REMOVEDIR).unwrap();
    fchdir(root).unwrap();
}

fn check_symlinks(root: i32) {
    use dcpu32_user::{
        dirent::DT_LNK, lstat, readlink, readlinkat, stat::S_IFLNK, symlink, symlinkat, ELOOP, O_NOFOLLOW,
    };

    mkdir(b"links", 0o755).unwrap();
    let base = open(b"links", O_RDONLY | O_DIRECTORY).unwrap();
    mkdirat(base, b"d", 0o755).unwrap();
    symlinkat(b"d", base, b"door").unwrap();
    assert_eq!(stat(b"links/door/.."), fstat(base));
    assert_eq!(stat(b"links/door"), stat(b"links/d"));
    let door = lstat(b"links/door").unwrap();
    assert_eq!((door.st_mode, door.st_size), (S_IFLNK | 0o777, 1));
    assert_eq!(fstatat(base, b"door/", AT_SYMLINK_NOFOLLOW), stat(b"links/d"));
    assert_eq!(openat(base, b"door", O_RDONLY | O_NOFOLLOW, 0), Err(ELOOP));
    close(openat(base, b"door/", O_RDONLY | O_NOFOLLOW, 0).unwrap()).unwrap();
    chdir(b"links/door").unwrap();
    assert_eq!(getcwd(&mut [0; 20]).unwrap(), b"/tmp/links/d");
    fchdir(root).unwrap();
    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(base, &mut entries, 0), Ok(4));
    assert!(entries.iter().any(|entry| {
        entry.name() == b"door" && entry.d_type == DT_LNK && entry.d_ino == door.st_ino
    }));

    symlink(b"door/data", b"links/shortcut").unwrap();
    let mut buffer = [0xff; 6];
    assert_eq!(readlinkat(base, b"shortcut", &mut buffer[..4]), Ok(4));
    assert_eq!(&buffer, b"door\xff\xff");
    assert_eq!(stat(b"links/shortcut"), Err(ENOENT));
    assert_eq!(open(b"links/shortcut", O_CREAT | O_EXCL | O_RDWR), Err(EEXIST));
    let data = openat(base, b"shortcut", O_CREAT | O_RDWR, 0o640).unwrap();
    assert_eq!(write(data, b"via symlink"), Ok(11));
    assert_eq!(fstat(data), stat(b"links/d/data"));
    assert_eq!(readlink(b"links/shortcut/", &mut buffer), Err(ENOTDIR));
    assert_eq!(readlink(b"links/d/data", &mut buffer), Err(22));
    assert_eq!(linkat(base, b"shortcut", base, b"copy", 0), Ok(()));
    assert_eq!(lstat(b"links/shortcut"), lstat(b"links/copy"));
    assert_eq!(linkat(base, b"shortcut", base, b"peer", AT_SYMLINK_FOLLOW), Ok(()));
    assert_eq!(lstat(b"links/peer"), fstat(data));
    let key = dcpu32_user::stat::ftok(b"links/d/data", b'A' as i32).unwrap();
    assert_eq!(dcpu32_user::stat::ftok(b"links/peer", 0x141), Ok(key));
    assert_eq!(dcpu32_user::stat::ftok(b"/tmp/links/shortcut", b'A' as i32), Ok(key));
    assert_ne!(dcpu32_user::stat::ftok(b"links/peer", b'B' as i32), Ok(key));
    assert_ne!(dcpu32_user::stat::ftok(b"links/d", b'A' as i32), Ok(key));
    assert_eq!(unsafe { dcpu32_user::ffi::ftok(c"links/peer".as_ptr(), b'A' as i32) }, key);
    assert_eq!(dcpu32_user::stat::ftok(b"links/peer/", b'A' as i32), Err(ENOTDIR));
    assert_eq!(dcpu32_user::stat::ftok(b"", b'A' as i32), Err(ENOENT));
    close(data).unwrap();
    assert_eq!(renameat(base, b"door/", base, b"bad"), Err(ENOTDIR));
    assert_eq!(rmdir(b"links/door"), Err(ENOTDIR));
    renameat(base, b"shortcut", base, b"moved").unwrap();
    for path in [b"moved" as &[u8], b"copy", b"peer", b"door"] {
        unlinkat(base, path, 0).unwrap();
    }
    assert!(stat(b"links/d/data").is_ok());

    symlinkat(b"b", base, b"a").unwrap();
    symlinkat(b"a", base, b"b").unwrap();
    assert_eq!(stat(b"links/a"), Err(ELOOP));
    assert_eq!(dcpu32_user::stat::ftok(b"links/a", b'A' as i32), Err(ELOOP));
    assert_eq!(readlinkat(base, b"a", &mut buffer), Ok(1));
    assert_eq!(buffer[0], b'b');
    unlinkat(base, b"a", 0).unwrap();
    unlinkat(base, b"b", 0).unwrap();
    symlinkat(b"", base, b"empty").unwrap();
    assert_eq!(readlinkat(base, b"empty", &mut buffer), Ok(0));
    assert_eq!(stat(b"links/empty"), Err(ENOENT));
    unlinkat(base, b"empty", 0).unwrap();
    symlinkat(&[b'x'; dcpu32_user::PATH_MAX - 1], base, b"long").unwrap();
    assert_eq!(stat(b"links/long/z"), Err(ENAMETOOLONG));
    rename(b"links", b"renamed-links").unwrap();
    mkdir(b"links", 0o755).unwrap();
    symlink(b"new", b"links/long").unwrap();
    buffer.fill(0xff);
    assert_eq!(readlinkat(base, b"long", &mut buffer[..4]), Ok(4));
    assert_eq!(&buffer, b"xxxx\xff\xff");
    assert_eq!(readlink(b"links/long", &mut buffer), Ok(3));
    assert_eq!(&buffer[..3], b"new");
    unlinkat(base, b"long", 0).unwrap();
    close(base).unwrap();
    unlink(b"renamed-links/d/data").unwrap();
    rmdir(b"renamed-links/d").unwrap();
    rmdir(b"renamed-links").unwrap();
    unlink(b"links/long").unwrap();
    rmdir(b"links").unwrap();
}

fn check_saved_ids() {
    use dcpu32_user::{ffi, getresgid, getresuid, setresgid, setresuid, waitid, P_PID, WEXITED, WNOWAIT, EACCES};

    const KEEP: u32 = u32::MAX;
    assert_eq!(getresuid(), Ok([0; 3]));
    assert_eq!(getresgid(), Ok([0; 3]));
    close(open_mode(b"identity-root", O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap()).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(ffi::setresgid(42, 43, 44), 0);
        assert_eq!(ffi::setresuid(1000, 1001, 1002), 0);
        assert_eq!(getresuid(), Ok([1000, 1001, 1002]));
        assert_eq!(getresgid(), Ok([42, 43, 44]));
        assert_eq!(open(b"identity-root", O_RDONLY), Err(EACCES));

        assert_eq!(setresuid(1002, 0, KEEP), Err(EPERM));
        assert_eq!(getresuid(), Ok([1000, 1001, 1002]));
        assert_eq!(setresgid(44, KEEP, 99), Err(EPERM));
        assert_eq!(getresgid(), Ok([42, 43, 44]));
        // All fields are interpreted against the original identity.
        assert_eq!(setresuid(1002, 1000, 1001), Ok(()));
        assert_eq!(setresgid(44, 42, KEEP), Ok(()));
        assert_eq!(getresuid(), Ok([1002, 1000, 1001]));
        assert_eq!(getresgid(), Ok([44, 42, 44]));

        let [mut real, mut effective, mut saved] = [77; 3];
        unsafe {
            assert_eq!(ffi::getresuid(&mut real, &mut effective, &mut saved), 0);
            assert_eq!([real, effective, saved], [1002, 1000, 1001]);
            assert_eq!(ffi::getresgid(&mut real, &mut effective, &mut saved), 0);
            assert_eq!([real, effective, saved], [44, 42, 44]);
            assert_eq!(ffi::getresuid(&mut real, core::ptr::null_mut(), &mut saved), -1);
            assert_eq!(ffi::__dcpu_errno_location().read(), 14);
            assert_eq!([real, effective, saved], [44, 42, 44]);
        }

        let fd = open_mode(b"identity-owner", O_CREAT | O_EXCL | O_RDWR, 0o600).unwrap();
        let info = fstat(fd).unwrap();
        assert_eq!((info.st_uid, info.st_gid), (1000, 42));
        close(fd).unwrap();
        unlink(b"identity-owner").unwrap();
        dcpu32_user::exit(0);
    }
    let event = waitid(P_PID, child as u32, WEXITED | WNOWAIT).unwrap().unwrap();
    assert_eq!((event.pid, event.uid, event.status), (child, 1002, 0));
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!(getresuid(), Ok([0; 3]));
    assert_eq!(getresgid(), Ok([0; 3]));
    unlink(b"identity-root").unwrap();
}

fn check_real_effective_ids() {
    use dcpu32_user::{chown, ffi, getgroups, getresgid, getresuid, setgroups, setregid, setreuid, EACCES};

    const KEEP: u32 = u32::MAX;
    let path = b"identity-group";
    close(open_mode(path, O_CREAT | O_EXCL | O_RDWR, 0o040).unwrap()).unwrap();
    chown(path, KEEP, 50).unwrap();

    let child = fork().unwrap();
    if child == 0 {
        setgroups(&[60]).unwrap();
        assert_eq!(ffi::setregid(40, 50), 0);
        assert_eq!(ffi::setreuid(1000, 1001), 0);
        assert_eq!(setregid(50, 99), Err(EPERM));
        assert_eq!(setreuid(1001, 0), Err(EPERM));
        assert_eq!(getresgid(), Ok([40, 50, 50]));
        assert_eq!(getresuid(), Ok([1000, 1001, 1001]));
        close(open(path, O_RDONLY).unwrap()).unwrap();

        assert_eq!(setregid(KEEP, 40), Ok(()));
        assert_eq!(setreuid(KEEP, 1000), Ok(()));
        assert_eq!(getresgid(), Ok([40, 40, 50]));
        assert_eq!(getresuid(), Ok([1000, 1000, 1001]));
        assert_eq!(open(path, O_RDONLY), Err(EACCES));
        assert_eq!(setregid(KEEP, 50), Ok(()));
        assert_eq!(setreuid(KEEP, 1001), Ok(()));
        close(open(path, O_RDONLY).unwrap()).unwrap();

        assert_eq!(setregid(40, 40), Ok(()));
        assert_eq!(setreuid(1000, 1000), Ok(()));
        assert_eq!(getresgid(), Ok([40; 3]));
        assert_eq!(getresuid(), Ok([1000; 3]));
        assert_eq!(setregid(KEEP, 50), Err(EPERM));
        assert_eq!(setreuid(KEEP, 1001), Err(EPERM));
        assert_eq!(open(path, O_RDONLY), Err(EACCES));
        let mut groups = [0];
        assert_eq!(getgroups(&mut groups), Ok(1));
        assert_eq!(groups, [60]);
        dcpu32_user::exit(0);
    }

    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    unlink(path).unwrap();
}

fn check_permissions(root: i32) {
    use dcpu32_user::{
        access, chmod, chown, faccessat, fchmod, fchmodat, fchown, fchownat, getegid, geteuid,
        getgid, getgroups, getuid, lchown, lstat, setegid, seteuid, setgid, setgroups, setuid,
        symlinkat, umask, AT_EACCESS, EACCES, F_OK, O_ACCMODE, O_SEARCH, R_OK, W_OK,
    };
    const EINVAL: u32 = 22;
    const EROFS: u32 = 30;
    const KEEP: u32 = u32::MAX;
    const SUPPLEMENTARY: [u32; 2] = [40, 51];
    use dcpu32_user::stat::{S_ISGID, S_ISUID};

    assert_eq!((getuid(), geteuid(), getgid(), getegid()), (Ok(0), Ok(0), Ok(0), Ok(0)));
    assert_eq!(getgroups(&mut []), Ok(0));
    setgroups(&SUPPLEMENTARY).unwrap();
    assert_eq!(setgroups(&[44, u32::MAX]), Err(EINVAL));
    assert_eq!(getgroups(&mut [777]), Err(EINVAL));
    assert_eq!(access(b"/", W_OK), Err(EROFS));
    let private = open_mode(b"private", O_CREAT | O_RDWR, 0o600).unwrap();
    fchmod(private, S_ISUID | S_ISGID | 0o700).unwrap();
    let foreign = open_mode(b"foreign-group", O_CREAT | O_RDWR, 0o700).unwrap();
    fchown(foreign, 1234, 77).unwrap();
    close(foreign).unwrap();
    mkdir(b"team", 0o777).unwrap();
    chown(b"team", KEEP, 77).unwrap();
    chmod(b"team", S_ISGID | 0o777).unwrap();
    setegid(22).unwrap();
    close(open_mode(b"shared", O_CREAT | O_RDWR, 0o640).unwrap()).unwrap();
    setegid(0).unwrap();
    let group_file = open_mode(b"group-only", O_CREAT | O_RDWR, 0o040).unwrap();
    fchown(group_file, KEEP, 40).unwrap();
    close(group_file).unwrap();
    mkdir(b"gated", 0o755).unwrap();
    let normal = open(b"gated", O_RDONLY | O_DIRECTORY).unwrap();
    let search = open(b"gated", O_SEARCH).unwrap();
    assert_eq!(fcntl(search, F_GETFL, 0).unwrap() as u32 & O_ACCMODE, O_SEARCH);
    close(openat(normal, b"file", O_CREAT | O_RDWR, 0o644).unwrap()).unwrap();
    symlinkat(b"file", normal, b"alias").unwrap();
    lchown(b"gated/alias", 1234, 51).unwrap();
    fchownat(normal, b"alias", KEEP, 40, AT_SYMLINK_NOFOLLOW).unwrap();
    chown(b"gated/alias", KEEP, 51).unwrap();
    let alias = lstat(b"gated/alias").unwrap();
    assert_eq!((alias.st_uid, alias.st_gid), (1234, 40));
    let file = stat(b"gated/file").unwrap();
    assert_eq!((file.st_uid, file.st_gid), (0, 51));
    fchmodat(root, b"gated", 0o722, 0).unwrap();
    mkdir(b"public", 0o1777).unwrap();
    close(open_mode(b"public/member", O_CREAT | O_RDWR, 0o666).unwrap()).unwrap();
    mkdir(b"read-only", 0o555).unwrap();

    assert_eq!(umask(0o027), Ok(0));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(umask(0o027), Ok(0o027));
        setgid(22).unwrap();
        seteuid(1234).unwrap();
        assert_eq!(dcpu32_user::stat::ftok(b"gated/alias", b'A' as i32), Err(EACCES));
        assert_eq!((getuid(), geteuid(), getgid(), getegid()), (Ok(0), Ok(1234), Ok(22), Ok(22)));
        assert_eq!(access(b"gated/file", F_OK), Ok(()));
        assert_eq!(faccessat(root, b"gated/file", F_OK, AT_EACCESS), Err(EACCES));
        assert_eq!(access(b"private", R_OK), Ok(()));
        assert_eq!(faccessat(root, b"private", R_OK, AT_EACCESS), Err(EACCES));
        seteuid(0).unwrap();
        setuid(1234).unwrap();
        assert_eq!((getuid(), geteuid()), (Ok(1234), Ok(1234)));
        assert_eq!(setuid(0), Err(EPERM));
        assert_eq!(seteuid(0), Err(EPERM));
        assert_eq!(setegid(0), Err(EPERM));
        assert_eq!(setgroups(&[]), Err(EPERM));
        let mut groups = [777; 3];
        assert_eq!(getgroups(&mut groups[..1]), Err(EINVAL));
        assert_eq!(groups, [777; 3]);
        assert_eq!(getgroups(&mut groups), Ok(2));
        assert_eq!(groups, [40, 51, 777]);
        assert_eq!(open(b"private", O_RDONLY), Err(EACCES));
        assert_eq!(fchmod(private, 0o777), Err(EPERM));
        assert_eq!(fchown(private, KEEP, 40), Err(EPERM));
        assert_eq!(fstat(private).unwrap().st_mode & (S_ISUID | S_ISGID), S_ISUID | S_ISGID);
        assert_eq!(write(private, b"ok"), Ok(2));
        assert_eq!(fstat(private).unwrap().st_mode & (S_ISUID | S_ISGID), 0);
        chmod(b"foreign-group", S_ISUID | S_ISGID | 0o755).unwrap();
        assert_eq!(stat(b"foreign-group").unwrap().st_mode, S_IFREG | S_ISUID | 0o755);
        mkdir(b"team/child", 0o777).unwrap();
        let team = open_mode(b"team/child/file", O_CREAT | O_RDWR, 0o666).unwrap();
        assert_eq!(fstat(team).unwrap().st_gid, 77);
        let child_dir = stat(b"team/child").unwrap();
        assert_eq!((child_dir.st_gid, child_dir.st_mode), (77, S_IFDIR | S_ISGID | 0o750));
        close(team).unwrap();
        unlink(b"team/child/file").unwrap();
        rmdir(b"team/child").unwrap();
        close(open(b"shared", O_RDONLY).unwrap()).unwrap();
        assert_eq!(open(b"shared", O_RDWR), Err(EACCES));
        assert_eq!(access(b"group-only", R_OK), Ok(()));
        close(open(b"group-only", O_RDONLY).unwrap()).unwrap();
        assert_eq!(access(b"group-only", W_OK), Err(EACCES));

        assert_eq!(stat(b"gated/file"), Err(EACCES));
        assert_eq!(stat(b"gated/.."), Err(EACCES));
        assert_eq!(chdir(b"gated"), Err(EACCES));
        assert_eq!(open(b"gated", O_SEARCH), Err(EACCES));
        assert_eq!(open(b"shared", O_SEARCH), Err(ENOTDIR));
        assert_eq!(fchdir(normal), Err(EACCES));
        assert_eq!(fstatat(normal, b"file", 0), Err(EACCES));
        assert_eq!(faccessat(normal, b"file", R_OK, 0), Err(EACCES));
        assert_eq!(faccessat(search, b"file", R_OK, 0), Ok(()));
        assert_eq!(fstatat(search, b"alias", 0), fstatat(search, b"file", 0));
        assert!(fstatat(search, b"file", 0).is_ok());
        let flags = O_CREAT | O_EXCL | O_RDWR;
        assert_eq!(openat(normal, b"created", flags, 0o600), Err(EACCES));
        let created = openat(search, b"created", flags, 0o600).unwrap();
        renameat(search, b"created", search, b"renamed").unwrap();
        linkat(search, b"renamed", search, b"extra-link", 0).unwrap();
        unlinkat(search, b"renamed", 0).unwrap();
        unlinkat(search, b"extra-link", 0).unwrap();
        assert_eq!(fstat(created).unwrap().st_nlink, 0);
        assert_eq!(write(created, b"x"), Ok(1));
        close(created).unwrap();
        mkdirat(search, b"nested", 0o600).unwrap();
        assert_eq!(openat(search, b"nested/blocked", flags, 0o600), Err(EACCES));
        unlinkat(search, b"nested", AT_REMOVEDIR).unwrap();
        assert_eq!(read_dir(search, &mut [DirEntry::EMPTY; 1], 0), Err(EBADF));
        assert_eq!(read(search, &mut [0; 1]), Err(EBADF));
        fchdir(search).unwrap();
        assert_eq!(stat(b"file"), Err(EACCES));
        fchdir(root).unwrap();

        assert_eq!(mkdir(b"read-only/blocked", 0o777), Err(EACCES));
        assert_eq!(unlink(b"public/member"), Err(EPERM));
        assert_eq!(rename(b"public/member", b"stolen"), Err(EPERM));
        let own = open_mode(b"own", O_CREAT | O_EXCL | O_RDWR, 0o777).unwrap();
        let info = fstat(own).unwrap();
        assert_eq!((info.st_mode, info.st_uid, info.st_gid), (S_IFREG | 0o750, 1234, 22));
        fchown(own, KEEP, 51).unwrap();
        assert_eq!(fstat(own).unwrap().st_gid, 51);
        fchown(own, KEEP, 22).unwrap();
        assert_eq!(fstat(own).unwrap().st_gid, 22);
        let info = fstat(own).unwrap();
        assert_eq!(fchown(own, 1235, 22), Err(EPERM));
        assert_eq!(fchown(own, KEEP, 0), Err(EPERM));
        assert_eq!(fstat(own), Ok(info));
        assert_eq!(rename(b"own", b"read-only/moved"), Err(EACCES));
        assert_eq!(rename(b"own", b"public/member"), Err(EPERM));
        chmod(b"own", 0).unwrap();
        assert_eq!(open(b"own", O_RDONLY), Err(EACCES));
        assert_eq!(write(own, b"x"), Ok(1));
        fchmod(own, 0o600).unwrap();
        close(open(b"own", O_RDONLY).unwrap()).unwrap();
        close(own).unwrap();
        unlink(b"own").unwrap();

        mkdir(b"own-dir", 0o777).unwrap();
        let info = stat(b"own-dir").unwrap();
        assert_eq!((info.st_mode, info.st_uid, info.st_gid), (S_IFDIR | 0o750, 1234, 22));
        rmdir(b"own-dir").unwrap();
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    assert_eq!((geteuid(), getegid(), umask(0)), (Ok(0), Ok(0), Ok(0o027)));
    let mut groups = [0; 2];
    assert_eq!(getgroups(&mut groups), Ok(2));
    assert_eq!(groups, SUPPLEMENTARY);
    setgroups(&[]).unwrap();
    assert_eq!(getgroups(&mut []), Ok(0));
    lseek(private, 0, SEEK_SET).unwrap();
    let mut bytes = [0; 2];
    assert_eq!(read(private, &mut bytes), Ok(2));
    assert_eq!(&bytes, b"ok");
    for fd in [private, normal, search] {
        close(fd).unwrap();
    }
    for path in [
        b"private" as &[u8], b"foreign-group", b"shared", b"group-only",
        b"gated/file", b"gated/alias", b"public/member",
    ] {
        unlink(path).unwrap();
    }
    for path in [b"gated" as &[u8], b"public", b"read-only", b"team"] {
        rmdir(path).unwrap();
    }
}

fn check_positioned_io() {
    use dcpu32_user::{pipe, pread, pwrite};
    const EINVAL: u32 = 22;
    const ESPIPE: u32 = 29;
    let fd = open(b"positioned", O_CREAT | O_EXCL | O_RDWR | O_APPEND).unwrap();
    let alias = dup(fd).unwrap();
    assert_eq!(lseek(fd, 7, SEEK_SET), Ok(7));

    let mut data = [b'x'; 4200];
    assert_eq!(pwrite(alias, &data, 20), Ok(data.len()));
    data.fill(0);
    assert_eq!(pread(alias, &mut data, 20), Ok(data.len()));
    assert!(data.iter().all(|&byte| byte == b'x'));
    assert_eq!(pwrite(alias, b"a", 1), Ok(1));
    assert_eq!(pread(fd, &mut data[..4], 0), Ok(4));
    assert_eq!(&data[..4], b"\0a\0\0");
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(7));
    assert_eq!(fstat(fd).unwrap().st_size, 4220);

    assert_eq!(pread(fd, &mut data, -1), Err(EINVAL));
    assert_eq!(pwrite(fd, b"x", -1), Err(EINVAL));
    assert_eq!(pread(fd, &mut data, 1i64 << 32), Ok(0));
    assert_eq!(pwrite(fd, b"x", 1i64 << 32), Err(EFBIG));
    assert_eq!(pread(-1, &mut [], 0), Err(EBADF));
    assert_eq!(pwrite(-1, b"", 0), Err(EBADF));
    assert_eq!(pread(fd, &mut [], 0), Ok(0));
    assert_eq!(pwrite(fd, b"", 0), Ok(0));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(7));

    assert_eq!(write(alias, b"z"), Ok(1));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4221));
    assert_eq!(pread(fd, &mut data[..2], 4219), Ok(2));
    assert_eq!(&data[..2], b"xz");
    close(alias).unwrap();
    close(fd).unwrap();
    unlink(b"positioned").unwrap();

    let (reader, writer) = pipe().unwrap();
    assert_eq!(write(writer, b"queued"), Ok(6));
    assert_eq!(pread(reader, &mut data[..6], 0), Err(ESPIPE));
    assert_eq!(pwrite(writer, b"bad", 0), Err(ESPIPE));
    assert_eq!(read(reader, &mut data[..6]), Ok(6));
    assert_eq!(&data[..6], b"queued");
    close(reader).unwrap();
    close(writer).unwrap();
}

fn check_set_id_bits() {
    use dcpu32_user::{fchmod, fchown, stat::{S_ISGID, S_ISUID}};
    const SET_ID: u32 = S_ISUID | S_ISGID;
    let fd = open_mode(b"mode-check", O_CREAT | O_RDWR, 0o700).unwrap();
    let mode = || fstat(fd).unwrap().st_mode & SET_ID;

    fchmod(fd, SET_ID | 0o700).unwrap();
    assert_eq!(write(fd, b""), Ok(0));
    assert_eq!(ftruncate(fd, 65537), Err(EFBIG));
    assert_eq!(mode(), SET_ID);
    assert_eq!(write(fd, &[1; 16]), Ok(16));
    assert_eq!(mode(), 0);

    fchmod(fd, SET_ID | 0o700).unwrap();
    ftruncate(fd, 8).unwrap();
    assert_eq!(mode(), 0);
    fchmod(fd, SET_ID | 0o700).unwrap();
    let before = fstat(fd).unwrap();
    close(open(b"mode-check", O_RDWR | O_TRUNC).unwrap()).unwrap();
    let after = fstat(fd).unwrap();
    assert_eq!(after.st_size, 0);
    assert_eq!(after.st_mode, before.st_mode);
    assert_eq!((after.st_uid, after.st_gid), (before.st_uid, before.st_gid));
    assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(16));
    fchmod(fd, SET_ID | 0o700).unwrap();
    fchown(fd, 100, 200).unwrap();
    assert_eq!(mode(), 0);
    close(fd).unwrap();
    unlink(b"mode-check").unwrap();
}

fn check_file_times(root: i32) {
    use dcpu32_user::{
        ffi, fchmod, futimens, lstat, setuid, symlinkat, utimensat, utimes, EACCES,
        select::Timeval,
        stat::{Timespec, UTIME_NOW, UTIME_OMIT},
        time::{clock_settime, CLOCK_REALTIME},
    };
    const EINVAL: u32 = 22;
    const EROFS: u32 = 30;
    let now = Timespec::new(1_700_000_123, 456_789_000);
    clock_settime(CLOCK_REALTIME, now).unwrap();
    let file = openat(root, b"timed", O_RDWR | O_CREAT | O_EXCL, 0o666).unwrap();
    let private = openat(root, b"timed-private", O_RDWR | O_CREAT | O_EXCL, 0o600).unwrap();
    fchmod(file, 0o666).unwrap();
    let explicit = [Timespec::new(-13, 456_789_123), Timespec::new(4_400_000_123, 123)];
    let omit = Timespec::new(i64::MIN, UTIME_OMIT);
    let keep = Some([omit; 2]);
    let update_now = Timespec::new(i64::MAX, UTIME_NOW);

    assert_eq!(futimens(-1, None), Err(EBADF));
    assert_eq!(utimensat(root, b"absent", keep, 0), Err(ENOENT));
    assert_eq!(utimensat(-1, b"/", None, 0), Err(EROFS));
    assert_eq!(utimensat(-1, b"/", keep, 0), Ok(()));
    assert_eq!(utimensat(root, b"timed", None, AT_SYMLINK_FOLLOW), Err(EINVAL));
    futimens(file, Some(explicit)).unwrap();
    let before = fstat(file).unwrap();
    assert_eq!([before.st_atim, before.st_mtim, before.st_ctim], [explicit[0], explicit[1], now]);
    assert_eq!(
        futimens(file, Some([Timespec::new(4, 0), Timespec::new(2, 1_000_000_000)])), Err(EINVAL),
    );
    assert_eq!(fstat(file), Ok(before));

    symlinkat(b"timed", root, b"timed-link").unwrap();
    utimensat(root, b"timed-link", Some([explicit[0], omit]), AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!(lstat(b"timed-link").unwrap().st_atim, explicit[0]);
    assert_eq!(fstat(file), Ok(before));
    utimensat(root, b"timed-link", Some([omit, update_now]), 0).unwrap();
    assert_eq!(fstat(file).unwrap().st_mtim, now);

    let micros = [
        Timeval { tv_sec: -13, tv_usec: 456_789 },
        Timeval { tv_sec: 4_400_000_123, tv_usec: 999_999 },
    ];
    let alias = lstat(b"timed-link").unwrap();
    assert_eq!(unsafe { ffi::utimes(c"timed-link".as_ptr(), micros.as_ptr()) }, 0);
    let updated = fstat(file).unwrap();
    assert_eq!(updated.st_atim, Timespec::new(-13, 456_789_000));
    assert_eq!(updated.st_mtim, Timespec::new(4_400_000_123, 999_999_000));
    let alias_after = lstat(b"timed-link").unwrap();
    assert_eq!((alias_after.st_mtim, alias_after.st_ctim), (alias.st_mtim, alias.st_ctim));
    for invalid in [-1, 1_000_000] {
        let invalid = [Timeval { tv_sec: 8, tv_usec: 0 }, Timeval { tv_sec: 10, tv_usec: invalid }];
        assert_eq!(utimes(b"timed-link", Some(invalid)), Err(EINVAL));
        assert_eq!(fstat(file), Ok(updated));
    }
    assert_eq!(utimes(b"/", None), Err(EROFS));

    let later = Timespec::new(now.tv_sec + 1, 0);
    clock_settime(CLOCK_REALTIME, later).unwrap();
    futimens(file, keep).unwrap();
    assert_eq!(fstat(file).unwrap().st_ctim, now);
    let before_chmod = lstat(b"timed-link").unwrap();
    assert_eq!(
        unsafe { ffi::fchmodat(root, c"timed-link".as_ptr(), 0, AT_SYMLINK_NOFOLLOW as i32) },
        0,
    );
    let restricted_link = lstat(b"timed-link").unwrap();
    assert_eq!(restricted_link.st_mode, dcpu32_user::stat::S_IFLNK);
    assert_eq!(restricted_link.st_atim, before_chmod.st_atim);
    assert_eq!(restricted_link.st_mtim, before_chmod.st_mtim);
    assert_eq!(restricted_link.st_ctim, later);
    assert_eq!(stat(b"timed-link"), Ok(updated));

    let child = fork().unwrap();
    if child == 0 {
        setuid(1234).unwrap();
        assert_eq!(
            dcpu32_user::fchmodat(root, b"timed-link", 0o777, AT_SYMLINK_NOFOLLOW),
            Err(EPERM),
        );
        let link = lstat(b"timed-link").unwrap();
        assert_eq!((link.st_mode, link.st_ctim), (restricted_link.st_mode, later));
        assert_eq!(futimens(file, Some(explicit)), Err(EPERM));
        assert_eq!(futimens(file, Some([update_now, omit])), Err(EPERM));
        assert_eq!(futimens(private, None), Err(EACCES));
        assert_eq!(futimens(private, keep), Ok(()));
        assert_eq!(utimes(b"timed-link", Some(micros)), Err(EPERM));
        assert_eq!(utimes(b"timed-private", None), Err(EACCES));
        assert_eq!(unsafe { ffi::utimes(c"timed-link".as_ptr(), core::ptr::null()) }, 0);
        let info = fstat(file).unwrap();
        assert_eq!([info.st_atim, info.st_mtim, info.st_ctim], [later; 3]);
        futimens(file, None).unwrap();
        assert_eq!(fstat(file), Ok(info));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    close(private).unwrap();
    unlinkat(root, b"timed-private", 0).unwrap();
    unlinkat(root, b"timed-link", 0).unwrap();
    unlinkat(root, b"timed", 0).unwrap();
    futimens(file, Some(explicit)).unwrap();
    let info = fstat(file).unwrap();
    assert_eq!((info.st_nlink, info.st_mtim, info.st_ctim), (0, explicit[1], later));
    close(file).unwrap();
}

fn check_automatic_file_times(root: i32) {
    use dcpu32_user::{
        fchmod, lstat, pread, pwrite, readlink, symlinkat,
        stat::Timespec, time::{clock_settime, CLOCK_REALTIME},
    };
    let clock = |second: i64| {
        let now = Timespec::new(1_701_000_000 + second, 0);
        clock_settime(CLOCK_REALTIME, now).unwrap();
        now
    };
    let times = |info: dcpu32_user::stat::Stat| [info.st_atim, info.st_mtim, info.st_ctim];
    let created = clock(1);
    mkdirat(root, b"automatic", 0o755).unwrap();
    let dir = openat(root, b"automatic", O_RDONLY | O_DIRECTORY, 0).unwrap();
    assert_eq!(times(fstat(dir).unwrap()), [created; 3]);
    let file = openat(dir, b"data", O_CREAT | O_RDWR | O_EXCL, 0o640).unwrap();
    assert_eq!(times(fstat(file).unwrap()), [created; 3]);

    let written = clock(2);
    assert_eq!(pwrite(file, b"x", 0), Ok(1));
    assert_eq!(times(fstat(file).unwrap()), [created, written, written]);

    let accessed = clock(3);
    assert_eq!(pread(file, &mut [], 0), Ok(0));
    assert_eq!(write(file, b""), Ok(0));
    assert_eq!(pwrite(file, b"x", 65_536), Err(EFBIG));
    assert_eq!(times(fstat(file).unwrap()), [created, written, written]);
    assert_eq!(pread(file, &mut [0], 4), Ok(0));
    assert_eq!(times(fstat(file).unwrap()), [accessed, written, written]);

    let changed = clock(4);
    fchmod(file, 0o600).unwrap();
    assert_eq!(times(fstat(file).unwrap()), [accessed, written, changed]);
    let truncated = clock(5);
    ftruncate(file, 1).unwrap();
    assert_eq!(times(fstat(file).unwrap()), [accessed, truncated, truncated]);
    let opened = clock(6);
    close(openat(dir, b"data", O_WRONLY | O_TRUNC, 0).unwrap()).unwrap();
    assert_eq!(times(fstat(file).unwrap()), [accessed, opened, opened]);

    let linked = clock(7);
    linkat(dir, b"data", dir, b"alias", 0).unwrap();
    assert_eq!(times(fstat(dir).unwrap()), [created, linked, linked]);
    assert_eq!(times(fstat(file).unwrap()), [accessed, opened, linked]);
    let renamed = clock(8);
    renameat(dir, b"alias", root, b"automatic-alias").unwrap();
    assert_eq!(times(fstat(dir).unwrap()), [created, renamed, renamed]);
    assert_eq!(fstat(root).unwrap().st_mtim, renamed);
    let unlinked = clock(9);
    unlinkat(root, b"automatic-alias", 0).unwrap();
    assert_eq!(fstat(file).unwrap().st_ctim, unlinked);
    assert_eq!(fstat(root).unwrap().st_mtim, unlinked);

    let link_created = clock(10);
    symlinkat(b"data", dir, b"sym").unwrap();
    assert_eq!(times(lstat(b"automatic/sym").unwrap()), [link_created; 3]);
    let dir_read = clock(11);
    assert!(read_dir(dir, &mut [DirEntry::EMPTY], 0).unwrap() > 0);
    assert_eq!(times(fstat(dir).unwrap()), [dir_read, link_created, link_created]);
    assert_eq!(readlink(b"automatic/sym", &mut [0; 8]), Ok(4));
    assert_eq!(times(lstat(b"automatic/sym").unwrap()), [dir_read, link_created, link_created]);

    let target_time = fstat(file).unwrap().st_atim;
    let zero_read = clock(12);
    assert_eq!(readlink(b"automatic/sym", &mut []), Ok(0));
    assert_eq!(times(lstat(b"automatic/sym").unwrap()), [zero_read, link_created, link_created]);
    assert_eq!(fstat(file).unwrap().st_atim, target_time);

    symlinkat(b"", dir, b"empty").unwrap();
    let empty_read = clock(13);
    let mut buffer = [0xff];
    assert_eq!(dcpu32_user::readlinkat(dir, b"empty", &mut buffer), Ok(0));
    assert_eq!(buffer, [0xff]);
    assert_eq!(times(lstat(b"automatic/empty").unwrap()), [empty_read, zero_read, zero_read]);
    unlinkat(dir, b"empty", 0).unwrap();
    unlinkat(dir, b"sym", 0).unwrap();
    unlinkat(dir, b"data", 0).unwrap();
    close(file).unwrap();
    close(dir).unwrap();
    unlinkat(root, b"automatic", AT_REMOVEDIR).unwrap();
}

fn check_creat() {
    use dcpu32_user::{ffi, symlink, umask, O_ACCMODE};

    symlink(b"created", b"create-link").unwrap();
    let mask = umask(0o027).unwrap();
    let writer = unsafe { ffi::creat(c"create-link".as_ptr(), 0o666) };
    umask(mask).unwrap();
    assert!(writer >= 0);
    let created = fstat(writer).unwrap();
    assert_eq!(created, stat(b"created").unwrap());
    assert_eq!(created.st_mode, S_IFREG | 0o640);
    assert_eq!(fcntl(writer, F_GETFL, 0).unwrap() as u32 & O_ACCMODE, O_WRONLY);
    assert_eq!(read(writer, &mut [0]), Err(EBADF));
    assert_eq!(write(writer, b"old"), Ok(3));
    close(writer).unwrap();

    let reader = open(b"created", O_RDONLY).unwrap();
    let truncate = unsafe { ffi::creat(c"create-link".as_ptr(), 0o777) };
    assert!(truncate >= 0);
    let info = fstat(truncate).unwrap();
    assert_eq!((info.st_ino, info.st_mode, info.st_size), (created.st_ino, created.st_mode, 0));
    assert_eq!(read(reader, &mut [0]), Ok(0));
    close(reader).unwrap();
    close(truncate).unwrap();
    unlink(b"create-link").unwrap();
    unlink(b"created").unwrap();
}

fn run() -> i32 {
    const WRITE_FILE_BUFFER: u32 = 32;
    check_mount();
    let dir = open(b"/tmp", O_RDONLY | O_DIRECTORY).unwrap();
    check_space(dir);
    assert_eq!(fchdir(dir), Ok(()));
    assert_eq!(getcwd(&mut [0; 5]).unwrap(), b"/tmp");
    check_creat();
    file_allocation::create(b"reserve");
    let reserved = open(b"reserve", O_WRONLY).unwrap();
    assert_eq!(dcpu32_user::posix_fallocate(reserved, 65536, 1), Err(EFBIG));
    close(reserved).unwrap();
    unlink(b"reserve").unwrap();
    check_file_times(dir);
    check_automatic_file_times(dir);
    check_at(dir);
    check_symlinks(dir);
    check_permissions(dir);
    check_saved_ids();
    check_real_effective_ids();
    check_set_id_bits();
    check_positioned_io();
    check_directories();
    check_directory_capacity();
    check_path_limit();
    check_names();
    check_full_namespace();
    let fd = open_mode(b"record", O_CREAT | O_EXCL | O_RDWR, 0o640).unwrap();
    assert_eq!(open(b"record", O_CREAT | O_EXCL | O_RDWR), Err(EEXIST));
    assert_eq!(open(b"missing/child", O_CREAT | O_RDWR), Err(ENOENT));
    assert_eq!(open(b"/outside", O_CREAT | O_RDWR), Err(30));
    assert_eq!(fstat(fd).unwrap().st_mode, S_IFREG | 0o640);
    assert_eq!(write(fd, b"seed"), Ok(4));
    for (call, address, errno) in [(1, 0, 22), (CALL_READ_BUFFER, 0x7fff_fff8, 14)] {
        let reply = unsafe { dcpu32_guest::syscall(call, SERVER_PID, [WRITE_FILE_BUFFER, fd as u32, address, 16]) };
        assert_eq!(reply.words[0], errno);
        assert_eq!(lseek(fd, 0, SEEK_CUR), Ok(4));
        assert_eq!(fstat(fd).unwrap().st_size, 4);
    }
    check_append(fd);
    let read_only = open(b"record", O_RDONLY).unwrap();
    assert_eq!(write(read_only, &[7; 16]), Err(EBADF));
    assert_eq!(ftruncate(read_only, 0), Err(EBADF));
    close(read_only).unwrap();

    let mut aliases = [0; 27];
    for alias in &mut aliases {
        *alias = dup(fd).unwrap();
    }
    assert_eq!(open(b"absent", O_CREAT | O_RDWR), Err(EMFILE));
    assert_eq!(open(b"record", O_TRUNC | O_RDWR), Err(EMFILE));
    unsafe {
        use dcpu32_user::ffi;
        for path in [c"absent", c"record"] {
            assert_eq!(ffi::creat(path.as_ptr(), 0o600), -1);
            assert_eq!(ffi::__dcpu_errno_location().read(), EMFILE as i32);
        }
    }
    assert_eq!(fstat(fd).unwrap().st_size, 132);
    assert_eq!(stat(b"absent"), Err(ENOENT));
    for alias in aliases {
        close(alias).unwrap();
    }

    let truncate = open(b"record", O_TRUNC | O_WRONLY).unwrap();
    assert_eq!(lseek(fd, 0, SEEK_END), Ok(0));
    assert_eq!(lseek(truncate, 4, SEEK_SET), Ok(4));
    let pattern = &[0xa5; IO_BUFFER_MAX + 1];
    assert_eq!(write(truncate, pattern), Ok(pattern.len()));
    assert_eq!(lseek(fd, 0, SEEK_SET), Ok(0));
    let mut bytes = [0xff; 13];
    assert_eq!(read(fd, &mut bytes), Ok(13));
    assert_eq!(&bytes[..4], &[0; 4]);
    assert_eq!(&bytes[4..], &[0xa5; 9]);
    assert_eq!(lseek(truncate, 65535, SEEK_SET), Ok(65535));
    let alias = dup(truncate).unwrap();
    assert_eq!(write(alias, b"end"), Ok(1));
    assert_eq!(lseek(truncate, 0, SEEK_CUR), Ok(65536));
    assert_eq!(write(truncate, b"x"), Err(EFBIG));
    assert_eq!(lseek(alias, 0, SEEK_CUR), Ok(65536));
    close(alias).unwrap();
    assert_eq!(dcpu32_user::pread(fd, &mut bytes[..3], 65535), Ok(1));
    assert_eq!(bytes[0], b'e');
    assert_eq!(fstat(fd), stat(b"record"));
    assert_eq!(fstat(fd).unwrap().st_size, 65536);
    check_resize(fd);
    close(truncate).unwrap();
    close(fd).unwrap();

    let mut entries = [DirEntry::EMPTY; 4];
    assert_eq!(read_dir(dir, &mut entries, 0), Ok(3));
    assert_eq!(entries[2].name(), b"record");
    assert_eq!(entries[2].d_ino, stat(b"record").unwrap().st_ino);
    for suffix in b'a'..=b'o' {
        close(open(&[suffix], O_CREAT | O_WRONLY).unwrap()).unwrap();
    }
    assert_eq!(open(b"extra", O_CREAT | O_WRONLY), Err(ENOSPC));
    assert_eq!(stat(b"extra"), Err(ENOENT));
    check_unlink(dir);
    close(dir).unwrap();
    i32::from(write(1, b"tmpfs ok\n") != Ok(9))
}
