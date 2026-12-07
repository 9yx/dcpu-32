use core::ffi::{c_char, c_int, CStr};
use dcpu32_user::{
    chdir, chmod, close, faccessat, fchdir, fchmod, fchmodat, fchownat, fstat, fstatat, getcwd,
    linkat, lstat, mkdir, mkdirat, open, open_mode, openat, readlink, readlinkat, rename, renameat,
    rmdir, seteuid, stat, symlink, symlinkat, truncate, unlinkat, utimensat,
    ffi::{__dcpu_errno_location, ftw, nftw},
    resource::{getrlimit, setrlimit, Rlimit, RLIMIT_NOFILE},
    stat::{Stat, Timespec, S_IFLNK, S_IFMT},
    walk::{walk, walk_tree, Control, Location, Visit, FTW_CHDIR, FTW_DEPTH, FTW_MOUNT, FTW_PHYS, FTW_XDEV},
    AT_REMOVEDIR, AT_SYMLINK_FOLLOW, AT_SYMLINK_NOFOLLOW, EACCES, EEXIST, EINVAL, ELOOP, ENOENT,
    O_CREAT, O_DIRECTORY, O_EXCL, O_NOFOLLOW, O_RDONLY, O_SEARCH, O_WRONLY, PATH_MAX, W_OK,
};

pub fn check() {
    mkdir(b"/tmp/nftw", 0o755).unwrap();
    mkdir(b"/tmp/nftw/dir", 0o755).unwrap();
    for path in [b"/tmp/nftw/dir/leaf".as_slice(), b"/tmp/nftw/zzz"] {
        close(open_mode(path, O_WRONLY | O_CREAT, 0o644).unwrap()).unwrap();
    }
    symlink(b"..", b"/tmp/nftw/dir/up").unwrap();
    symlink(b"missing", b"/tmp/nftw/dir/dangling").unwrap();
    symlink(b"dir", b"/tmp/nftw/alias").unwrap();

    let limit = getrlimit(RLIMIT_NOFILE).unwrap();
    setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: 4, ..limit }).unwrap();
    physical_with_cwd();
    logical();
    mount_boundary();
    callback_status();
    legacy_callback_status();
    let mut visited = 0;
    assert_eq!(walk_tree(b"/tmp/nftw", FTW_PHYS, false, |_, _, _, _| {
        visited += 1;
        Control::Stop(0)
    }), Ok(0));
    assert_eq!(visited, 1);
    setrlimit(RLIMIT_NOFILE, limit).unwrap();
    relative_metadata();

    chmod(b"/tmp/nftw/dir", 0o111).unwrap();
    symlink(b"/tmp/locked/missing", b"/tmp/nftw-mount/no-stat").unwrap();
    seteuid(44).unwrap();
    let mut denied = false;
    assert_eq!(walk(b"/tmp/nftw", FTW_PHYS | FTW_DEPTH, |path, _, visit, _| {
        if path.to_bytes() == b"/tmp/nftw/dir" {
            assert_eq!(visit, Visit::Unreadable);
            denied = true;
        }
        assert!(!path.to_bytes().starts_with(b"/tmp/nftw/dir/"));
        0
    }), Ok(0));
    assert!(denied);
    assert_eq!(walk(b"/tmp/nftw/dir", FTW_PHYS, |_, _, _, _| unreachable!()), Err(EACCES));
    let mut no_stat = false;
    assert_eq!(walk(b"/tmp/nftw-mount", FTW_XDEV, |path, _, visit, _| {
        if path.to_bytes() == b"/tmp/nftw-mount/no-stat" {
            assert_eq!(visit, Visit::NoStat);
            no_stat = true;
        }
        0
    }), Ok(0));
    assert!(no_stat);
    seteuid(0).unwrap();
    deep_relative_paths();
}

fn relative_metadata() {
    let path = b"/tmp/nftw/dir";
    let renamed = b"/tmp/nftw/moved";
    let ordinary = open(path, O_RDONLY | O_DIRECTORY).unwrap();
    let searchable = open(path, O_SEARCH | O_DIRECTORY).unwrap();
    let leaf = stat(b"/tmp/nftw/dir/leaf").unwrap();
    rename(path, renamed).unwrap();
    assert_eq!(fstatat(ordinary, b"leaf", 0), Ok(leaf));
    close(openat(ordinary, b"leaf", O_RDONLY, 0).unwrap()).unwrap();
    assert_eq!(openat(ordinary, b"dangling", O_RDONLY | O_NOFOLLOW, 0), Err(ELOOP));
    assert_eq!(openat(ordinary, b"dangling", O_CREAT | O_EXCL | O_WRONLY, 0o644), Err(EEXIST));
    let link = fstatat(ordinary, b"dangling", AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!(link.st_mode & S_IFMT, S_IFLNK);
    assert_eq!(fstatat(ordinary, b"dangling", 0), Err(ENOENT));
    assert_eq!(fstatat(ordinary, b"../zzz", 0), stat(b"/tmp/nftw/zzz"));
    chmod(renamed, 0o622).unwrap();
    seteuid(44).unwrap();
    assert_eq!(fstatat(ordinary, b"leaf", 0), Err(EACCES));
    assert_eq!(fstatat(searchable, b"leaf", 0), Ok(leaf));
    assert_eq!(openat(ordinary, b"leaf", O_RDONLY, 0), Err(EACCES));
    close(openat(searchable, b"leaf", O_RDONLY, 0).unwrap()).unwrap();
    assert_eq!(mkdirat(ordinary, b"relative", 0o700), Err(EACCES));
    mkdirat(searchable, b"relative", 0o700).unwrap();
    seteuid(0).unwrap();
    assert_eq!(stat(b"/tmp/nftw/moved/relative").unwrap().st_uid, 44);
    chmod(renamed, 0o755).unwrap();
    rename(renamed, path).unwrap();
    close(ordinary).unwrap();
    close(searchable).unwrap();
}

fn deep_relative_paths() {
    let root = b"/tmp/walk-deep";
    let name = [b'x'; 220];
    let mut directories = [0; 7];
    assert!((directories.len() - 1) * (name.len() + 1) > PATH_MAX);
    mkdir(root, 0o755).unwrap();
    directories[0] = open(root, O_RDONLY | O_DIRECTORY).unwrap();
    for depth in 1..directories.len() {
        let parent = directories[depth - 1];
        mkdirat(parent, &name, 0o755).unwrap();
        directories[depth] = openat(parent, &name, O_RDONLY | O_DIRECTORY, 0).unwrap();
    }
    let directory = directories[directories.len() - 1];
    let leaf = openat(directory, b"leaf", O_CREAT | O_EXCL | O_WRONLY, 0o640).unwrap();
    close(leaf).unwrap();
    assert_eq!(fstatat(directory, b"leaf", 0).unwrap().st_mode & 0o777, 0o640);
    fchdir(directory).unwrap();
    assert_eq!(getcwd(&mut [0; PATH_MAX]), Err(dcpu32_user::ERANGE));
    let mut buffer = [0x55; 2 * PATH_MAX];
    let path = getcwd(&mut buffer).unwrap();
    assert_eq!(path.len(), root.len() + (directories.len() - 1) * (name.len() + 1));
    assert!(path.starts_with(root));
    for component in path[root.len() + 1..].split(|&byte| byte == b'/') {
        assert_eq!(component, name);
    }
    let len = path.len();
    assert_eq!(buffer[len], 0);
    assert_eq!(fstatat(dcpu32_user::AT_FDCWD, b"leaf", 0).unwrap().st_mode & 0o777, 0o640);
    deep_chdir_walk(directory);
    chdir(b"/").unwrap();
    let parent = directories[directories.len() - 2];
    close(openat(parent, b"after", O_CREAT | O_EXCL | O_WRONLY, 0o640).unwrap()).unwrap();
    let mut seen = 0;
    assert_eq!(walk_tree(root, FTW_PHYS | FTW_DEPTH, false, |path, _, visit, location| {
        let path = path.to_bytes();
        if visit == Visit::File {
            assert!(path.len() > PATH_MAX && path.starts_with(root));
            let tail = &path[location.base as usize..];
            match seen {
                0 => assert_eq!((tail, location.level), (b"leaf".as_slice(), 7)),
                1 => assert_eq!((tail, location.level), (b"after".as_slice(), 6)),
                _ => unreachable!(),
            }
            seen += 1;
        }
        Control::Continue
    }), Ok(0));
    assert_eq!(seen, 2);
    unlinkat(directory, b"leaf", 0).unwrap();
    assert_eq!(fstatat(directory, b"leaf", 0), Err(ENOENT));
    deep_creation(directory);
    deep_links(parent, directory);
    unlinkat(parent, b"after", 0).unwrap();
    let mut relative = [b'x'; 222];
    relative[..2].copy_from_slice(b"./");
    for pair in directories.windows(2).rev() {
        unlinkat(pair[0], &relative, AT_REMOVEDIR).unwrap();
        close(pair[1]).unwrap();
    }
    close(directories[0]).unwrap();
    rmdir(root).unwrap();
}

fn deep_chdir_walk(directory: i32) {
    mkdir(b"branch", 0o755).unwrap();
    close(open_mode(b"branch/file", O_CREAT | O_EXCL | O_WRONLY, 0o640).unwrap()).unwrap();

    unsafe extern "C" fn stop_in_branch(
        path: *const c_char, info: *const Stat, visit: c_int, where_: *mut Location,
    ) -> c_int {
        let path = unsafe { CStr::from_ptr(path) }.to_bytes();
        let (expected, base, level, result) = match path {
            b"branch" => (Visit::Directory, 0, 0, 0),
            b"branch/file" => (Visit::File, 7, 1, 41),
            _ => panic!("unexpected callback pathname"),
        };
        assert_eq!(visit, expected as c_int);
        assert_eq!(unsafe { *where_ }, Location { base, level });
        assert_eq!(stat(&path[base as usize..]).unwrap().st_ino, unsafe { (*info).st_ino });
        assert_eq!(open(b".", O_SEARCH | O_DIRECTORY), Err(dcpu32_user::EMFILE));
        result
    }

    let limit = getrlimit(RLIMIT_NOFILE).unwrap();
    setrlimit(RLIMIT_NOFILE, Rlimit { rlim_cur: (directory + 3) as u32, ..limit }).unwrap();
    let result = unsafe { nftw(c"branch".as_ptr(), Some(stop_in_branch), 2, (FTW_CHDIR | FTW_PHYS) as c_int) };
    assert_eq!(result, 41, "nftw errno {}", unsafe { __dcpu_errno_location().read() });
    assert_eq!(stat(b".").unwrap().st_ino, fstat(directory).unwrap().st_ino);
    let spare = open(b".", O_SEARCH | O_DIRECTORY).unwrap();
    let other = open(b".", O_SEARCH | O_DIRECTORY).unwrap();
    assert_eq!(spare, directory + 1);
    assert_eq!(other, directory + 2);
    close(spare).unwrap();
    close(other).unwrap();
    setrlimit(RLIMIT_NOFILE, limit).unwrap();
    unlinkat(directory, b"branch/file", 0).unwrap();
    unlinkat(directory, b"branch", AT_REMOVEDIR).unwrap();
}

fn deep_creation(directory: i32) {
    mkdirat(directory, b"./new/", 0o755).unwrap();
    symlinkat(b"../../after", directory, b"./new/alias").unwrap();
    assert_eq!(fstatat(directory, b"new/alias", 0).unwrap(), fstatat(directory, b"../after", 0).unwrap());
    assert_eq!(mkdirat(directory, b"./new/alias/", 0o755), Err(EEXIST));
    assert_eq!(symlinkat(b"ignored", directory, b"./new/missing/"), Err(ENOENT));
    let mut prefix = [0; 4];
    assert_eq!(readlinkat(directory, b"./new/alias", &mut prefix), Ok(prefix.len()));
    assert_eq!(&prefix, b"../.");
    deep_metadata(directory);

    fchdir(directory).unwrap();
    chdir(b"./new").unwrap();
    let mut target = [0; 11];
    assert_eq!(readlink(b"./alias", &mut target), Ok(target.len()));
    assert_eq!(&target, b"../../after");
    chdir(b"..").unwrap();
    truncate(b"./new/alias", 3).unwrap();
    assert_eq!(fstatat(directory, b"../after", 0).unwrap().st_size, 3);
    mkdir(b"./legacy/", 0o755).unwrap();
    rmdir(b"./legacy").unwrap();
    chdir(b"/").unwrap();
    unlinkat(directory, b"./new/alias", 0).unwrap();
    unlinkat(directory, b"./new", AT_REMOVEDIR).unwrap();
}

fn deep_metadata(directory: i32) {
    let path = b"./new/alias";
    fchmodat(directory, path, 0o600, 0).unwrap();
    assert_eq!(fstatat(directory, b"../after", 0).unwrap().st_mode & 0o777, 0o600);
    faccessat(directory, path, W_OK, 0).unwrap();
    fchownat(directory, path, 45, u32::MAX, AT_SYMLINK_NOFOLLOW).unwrap();
    let fixed = Timespec::new(1_600_000_000, 0);
    utimensat(directory, path, Some([fixed; 2]), AT_SYMLINK_NOFOLLOW).unwrap();
    let link = fstatat(directory, path, AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!((link.st_uid, link.st_mtim), (45, fixed));
}

fn deep_links(parent: i32, directory: i32) {
    let after = fstatat(parent, b"after", 0).unwrap();
    let archived = stat(b"/catalog/item-00").unwrap();
    for (target, expected) in [
        (b"../after".as_slice(), after),
        (b"/catalog/item-00", archived),
        (b"../../../../../../../../catalog/item-00", archived),
    ] {
        symlinkat(target, directory, b"via").unwrap();
        assert_eq!(fstatat(directory, b"via", 0), Ok(expected));
        let fd = openat(directory, b"via", O_RDONLY, 0).unwrap();
        assert_eq!(fstat(fd), Ok(expected));
        close(fd).unwrap();
        assert_eq!(openat(directory, b"via", O_RDONLY | O_NOFOLLOW, 0), Err(ELOOP));
        unlinkat(directory, b"via", 0).unwrap();
    }
    symlinkat(b"../after", directory, b"via").unwrap();
    fchmod(parent, 0o600).unwrap();
    seteuid(44).unwrap();
    assert_eq!(fstatat(directory, b"via", 0), Err(EACCES));
    assert_eq!(openat(directory, b"via", O_RDONLY, 0), Err(EACCES));
    seteuid(0).unwrap();
    fchmod(parent, 0o755).unwrap();
    unlinkat(directory, b"via", 0).unwrap();
    symlinkat(b"via", directory, b"via").unwrap();
    assert_eq!(fstatat(directory, b"via", 0), Err(ELOOP));
    unlinkat(directory, b"via", 0).unwrap();

    symlinkat(b"../created/", directory, b"via").unwrap();
    assert_eq!(openat(directory, b"via", O_CREAT | O_WRONLY, 0o640), Err(ENOENT));
    assert_eq!(fstatat(parent, b"created", 0), Err(ENOENT));
    unlinkat(directory, b"via", 0).unwrap();
    symlinkat(b"../created", directory, b"via").unwrap();
    assert_eq!(openat(directory, b"via", O_CREAT | O_EXCL | O_WRONLY, 0o640), Err(EEXIST));
    assert_eq!(openat(directory, b"via", O_CREAT | O_NOFOLLOW | O_WRONLY, 0o640), Err(ELOOP));
    assert_eq!(fstatat(parent, b"created", 0), Err(ENOENT));
    let file = openat(directory, b"via", O_CREAT | O_WRONLY, 0o640).unwrap();
    let created = fstatat(parent, b"created", 0).unwrap();
    assert_eq!(fstat(file), Ok(created));
    assert_eq!(created.st_mode & 0o777, 0o640);
    close(file).unwrap();
    linkat(directory, b"./via", parent, b"./hard-target", AT_SYMLINK_FOLLOW).unwrap();
    let target = fstatat(parent, b"hard-target", AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!((target.st_ino, target.st_nlink), (created.st_ino, 2));
    linkat(directory, b"./via", parent, b"./hard-symlink", 0).unwrap();
    let link = fstatat(parent, b"hard-symlink", AT_SYMLINK_NOFOLLOW).unwrap();
    assert_eq!(link, fstatat(directory, b"via", AT_SYMLINK_NOFOLLOW).unwrap());
    assert_eq!((link.st_mode & S_IFMT, link.st_nlink), (S_IFLNK, 2));
    unlinkat(parent, b"hard-target", 0).unwrap();
    unlinkat(parent, b"hard-symlink", 0).unwrap();
    renameat(directory, b"./via", parent, b"./moved").unwrap();
    assert_eq!(fstatat(directory, b"via", AT_SYMLINK_NOFOLLOW), Err(ENOENT));
    assert_eq!(fstatat(parent, b"moved", AT_SYMLINK_NOFOLLOW).unwrap().st_mode & S_IFMT, S_IFLNK);
    let updated = fstatat(parent, b"created", 0).unwrap();
    assert_eq!((updated.st_ino, updated.st_nlink), (created.st_ino, 1));
    unlinkat(parent, b"./moved", 0).unwrap();
    unlinkat(parent, b"./created", 0).unwrap();
}

fn physical_with_cwd() {
    chdir(b"/tmp").unwrap();
    let mut count = 0;
    assert_eq!(walk(b"nftw", FTW_PHYS | FTW_CHDIR, |path, info, visit, where_| {
        let bytes = path.to_bytes();
        let split = bytes.iter().rposition(|&byte| byte == b'/').map_or(0, |index| index + 1);
        assert_eq!(where_.base as usize, split);
        assert_eq!(where_.level as usize, bytes.iter().filter(|&&byte| byte == b'/').count());
        assert_eq!(lstat(&bytes[split..]).unwrap().st_ino, info.st_ino);
        if info.st_mode & S_IFMT == S_IFLNK {
            assert_eq!(visit, Visit::Symlink);
        }
        count += 1;
        0
    }), Ok(0));
    assert_eq!(count, 7);
    assert_eq!(getcwd(&mut [0; PATH_MAX]).unwrap(), b"/tmp");
    chdir(b"/").unwrap();
}

fn logical() {
    let mut cycles = 0;
    assert_eq!(walk(b"/tmp/nftw", 0, |path, _, visit, _| {
        if path.to_bytes().ends_with(b"/up") {
            assert_eq!(visit, Visit::Directory);
            cycles += 1;
        }
        assert!(!path.to_bytes().windows(4).any(|part| part == b"/up/"));
        0
    }), Ok(0));
    assert_eq!(cycles, 2);

    let (mut leaves, mut dangling, mut root_done) = (0, 0, false);
    assert_eq!(walk(b"/tmp/nftw", FTW_DEPTH, |path, info, visit, where_| {
        assert!(!root_done);
        assert!(!path.to_bytes().ends_with(b"/up"));
        if path.to_bytes().ends_with(b"/leaf") {
            assert_eq!(visit, Visit::File);
            leaves += 1;
        }
        if path.to_bytes().ends_with(b"/dangling") {
            assert_eq!(visit, Visit::Dangling);
            assert_eq!(info.st_mode & S_IFMT, S_IFLNK);
            dangling += 1;
        }
        if visit == Visit::DirectoryAfter && where_.level == 0 {
            root_done = true;
        }
        0
    }), Ok(0));
    assert_eq!((leaves, dangling, root_done), (2, 2, true));
}

fn mount_boundary() {
    mkdir(b"/tmp/nftw-mount", 0o755).unwrap();
    symlink(b"/", b"/tmp/nftw-mount/tree").unwrap();
    assert_ne!(stat(b"/").unwrap().st_dev, stat(b"/tmp/nftw-mount").unwrap().st_dev);
    for (flags, expected) in [(FTW_MOUNT, 1), (FTW_XDEV, 2), (FTW_MOUNT | FTW_XDEV, 1)] {
        let mut count = 0;
        assert_eq!(walk(b"/tmp/nftw-mount", flags, |_, _, visit, where_| {
            assert_eq!(visit, Visit::Directory);
            assert!(where_.level <= 1);
            count += 1;
            0
        }), Ok(0));
        assert_eq!(count, expected);
    }
}

unsafe extern "C" fn stop(path: *const c_char, _: *const Stat, visit: c_int, where_: *mut Location) -> c_int {
    assert_eq!(unsafe { CStr::from_ptr(path) }.to_bytes(), b"/tmp/nftw");
    assert_eq!(visit, Visit::Directory as c_int);
    assert_eq!(unsafe { where_.read() }, Location { base: 5, level: 0 });
    assert_eq!(getcwd(&mut [0; PATH_MAX]).unwrap(), b"/tmp");
    unsafe { __dcpu_errno_location().write(73) };
    -37
}

unsafe extern "C" fn fail(_: *const c_char, _: *const Stat, _: c_int, _: *mut Location) -> c_int {
    -1
}

fn callback_status() {
    let flags = (FTW_PHYS | FTW_CHDIR) as c_int;
    let path = c"/tmp/nftw".as_ptr();
    let errno = __dcpu_errno_location();
    assert_eq!(unsafe { nftw(path, Some(stop), 0, flags) }, -1);
    assert_eq!(unsafe { errno.read() }, EINVAL as c_int);
    assert_eq!(unsafe { nftw(c"".as_ptr(), Some(stop), 1, flags) }, -1);
    assert_eq!(unsafe { errno.read() }, ENOENT as c_int);
    assert_eq!(unsafe { nftw(path, Some(stop), 1, flags) }, -37);
    assert_eq!(unsafe { errno.read() }, 73);
    assert_eq!(unsafe { nftw(path, Some(fail), 1, flags) }, -1);
    assert_eq!(unsafe { errno.read() }, EACCES as c_int);
    assert_eq!(getcwd(&mut [0; PATH_MAX]).unwrap(), b"/");
    let fd = open(b"/tmp", O_RDONLY).unwrap();
    assert_eq!(fd, 3);
    close(fd).unwrap();
}

unsafe extern "C" fn stop_at_dangling(path: *const c_char, info: *const Stat, visit: c_int) -> c_int {
    let path = unsafe { CStr::from_ptr(path) }.to_bytes();
    if path == b"/tmp/nftw/dir/dangling" || path == b"/tmp/nftw/alias/dangling" {
        assert_eq!(visit, Visit::Symlink as c_int);
        assert_eq!(unsafe { (*info).st_mode } & S_IFMT, S_IFLNK);
        unsafe { __dcpu_errno_location().write(73) };
        return -37;
    }
    0
}

fn legacy_callback_status() {
    let path = c"/tmp/nftw".as_ptr();
    let errno = __dcpu_errno_location();
    assert_eq!(unsafe { ftw(path, Some(stop_at_dangling), 0) }, -1);
    assert_eq!(unsafe { errno.read() }, EINVAL as c_int);
    assert_eq!(unsafe { ftw(c"/tmp/no-such-tree".as_ptr(), Some(stop_at_dangling), 1) }, -1);
    assert_eq!(unsafe { errno.read() }, ENOENT as c_int);
    assert_eq!(unsafe { ftw(path, Some(stop_at_dangling), 1) }, -37);
    assert_eq!(unsafe { errno.read() }, 73);
    let fd = open(b"/tmp", O_RDONLY).unwrap();
    assert_eq!(fd, 3);
    close(fd).unwrap();
}
