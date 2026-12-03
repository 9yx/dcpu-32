#![no_std]
#![no_main]

#[path = "directory-probe/walk.rs"]
mod walk;

use core::{ffi::{c_int, CStr}, ptr, slice};
use dcpu32_user::{
    dirent::{DirEntry, DT_REG},
    exit, fcntl,
    ffi::{self, __dcpu_errno_location, alphasort, closedir, dirfd, fdopendir, free, opendir,
          readdir, readdir_r, rewinddir, scandir, seekdir, telldir},
    chdir, close, fstat, futimens, getcwd, mkdir, open, open_mode, read_dir, realpath, seteuid, stat, symlink,
    stat::{Timespec, UTIME_OMIT},
    write, EACCES, EBADF, EINVAL, ELOOP, ENAMETOOLONG, ENOENT, ENOTDIR, ERANGE, FD_CLOEXEC, F_GETFD,
    PATH_MAX,
    O_CLOEXEC, O_CREAT, O_DIRECTORY, O_RDONLY, O_WRONLY,
};

#[no_mangle]
extern "C" fn _start() -> ! {
    unsafe { streams() };
    unsafe { scan() };
    canonical_paths();
    walk::check();
    let message = b"directory ok\n";
    exit(i32::from(write(1, message) != Ok(message.len())));
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::Write;
    struct Diagnostic;
    impl Write for Diagnostic {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            write(2, text.as_bytes()).map(|_| ()).map_err(|_| core::fmt::Error)
        }
    }
    let _ = writeln!(Diagnostic, "{info}");
    exit(127)
}

unsafe fn streams() {
    let dir = opendir(c"/catalog".as_ptr());
    assert!(!dir.is_null());
    let fd = dirfd(dir);
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    let start = telldir(dir);
    assert!(start >= 0);
    let first = readdir(dir).read();
    assert_eq!(first.name(), b".");
    let after_dot = telldir(dir);
    assert_ne!(start, after_dot);
    let mut second = DirEntry::EMPTY;
    let mut result = ptr::null_mut();
    assert_eq!(readdir_r(dir, &mut second, &mut result), 0);
    assert_eq!(result, ptr::addr_of_mut!(second));
    assert_eq!(second.name(), b"..");
    let after_parent = telldir(dir);
    let entry = readdir(dir).read();
    assert_eq!(entry.d_type, DT_REG);

    let another = opendir(c"/catalog".as_ptr());
    assert!(!another.is_null());
    let own = readdir(another);
    for _ in 0..18 {
        assert!(!readdir(dir).is_null());
    }
    assert_eq!((*own).name(), b".");
    assert_eq!(closedir(another), 0);
    seekdir(dir, after_parent);
    assert_eq!(telldir(dir), after_parent);
    assert_eq!(readdir(dir).read().name(), entry.name());
    seekdir(dir, after_dot);
    assert_eq!(readdir(dir).read().name(), b"..");
    seekdir(dir, start);
    assert_eq!(readdir(dir).read().name(), first.name());
    let mut count = 1;
    __dcpu_errno_location().write(73);
    while !readdir(dir).is_null() {
        count += 1;
    }
    assert_eq!(count, 26);
    assert_eq!(__dcpu_errno_location().read(), 73);
    assert_eq!(closedir(dir), 0);
    assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));

    let fd = open(b"/catalog", O_DIRECTORY | O_RDONLY | O_CLOEXEC).unwrap();
    assert_eq!(read_dir(fd, slice::from_mut(&mut second), 0), Ok(1));
    assert_eq!(second.name(), b".");
    let dir = fdopendir(fd);
    assert!(!dir.is_null());
    assert_eq!(dirfd(dir), fd);
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(FD_CLOEXEC as i32));
    assert_eq!(readdir(dir).read().name(), b"..");
    assert_eq!(closedir(dir), 0);
    assert_eq!(fcntl(fd, F_GETFD, 0), Err(EBADF));

    let fd = open(b"/catalog/item-00", O_RDONLY).unwrap();
    assert!(fdopendir(fd).is_null());
    assert_eq!(__dcpu_errno_location().read(), ENOTDIR as i32);
    assert_eq!(fcntl(fd, F_GETFD, 0), Ok(0));
    close(fd).unwrap();
    assert!(fdopendir(-1).is_null());
    assert_eq!(__dcpu_errno_location().read(), EBADF as i32);

    mkdir(b"/tmp/stream", 0o700).unwrap();
    let dir = opendir(c"/tmp/stream".as_ptr());
    assert!(!dir.is_null());
    assert!(!readdir(dir).is_null());
    close(open(b"/tmp/stream/new", O_WRONLY | O_CREAT).unwrap()).unwrap();
    rewinddir(dir);
    assert_eq!(readdir(dir).read().name(), b".");
    let fd = dirfd(dir);
    let atime = Timespec::new(12345, 600);
    let mtime = fstat(fd).unwrap().st_mtim;
    futimens(fd, Some([atime, Timespec::new(0, UTIME_OMIT)])).unwrap();
    assert_eq!(readdir(dir).read().name(), b"..");
    assert_eq!(readdir(dir).read().name(), b"new");
    assert_eq!(fstat(fd).unwrap().st_atim, atime, "buffered directory entries");
    __dcpu_errno_location().write(73);
    assert!(readdir(dir).is_null());
    assert_eq!(__dcpu_errno_location().read(), 73);
    let info = fstat(fd).unwrap();
    assert_ne!(info.st_atim, atime, "actual directory read at EOF");
    assert_eq!(info.st_mtim, mtime);
    assert_eq!(closedir(dir), 0);
}

unsafe extern "C" fn select(entry: *const DirEntry) -> c_int {
    c_int::from(unsafe { (*entry).name().starts_with(b"item-") })
}

unsafe extern "C" fn reject(_: *const DirEntry) -> c_int {
    0
}

unsafe fn scan() {
    let mut list = ptr::null_mut();
    assert_eq!(scandir(c"/catalog".as_ptr(), &mut list, Some(select), Some(alphasort)), 24);
    let entries = slice::from_raw_parts(list, 24);
    for (index, &item) in entries.iter().enumerate() {
        let mut name = *b"item-00";
        name[5] += (index / 10) as u8;
        name[6] += (index % 10) as u8;
        assert_eq!((*item).name(), name);
        if index == 0 {
            assert_eq!(stat(b"/catalog/item-00").unwrap().st_ino, (*item).d_ino);
        }
        free(item.cast());
    }
    free(list.cast());
    assert_eq!(scandir(c"/catalog".as_ptr(), &mut list, Some(reject), None), 0);
    free(list.cast());
}

fn canonical_paths() {
    symlink(b"../catalog", b"/tmp/relative").unwrap();
    symlink(b"/catalog", b"/tmp/absolute").unwrap();
    symlink(b"loop", b"/tmp/loop").unwrap();
    symlink(b"missing", b"/tmp/broken").unwrap();
    let mut output = [0; PATH_MAX];
    chdir(b"/tmp").unwrap();
    assert_eq!(
        realpath(b"relative//./item-00", &mut output),
        Ok(b"/catalog/item-00".as_slice()),
    );
    assert_eq!(realpath(b"absolute/..", &mut output), Ok(b"/".as_slice()));
    assert_eq!(realpath(b"/catalog-link", &mut output), Ok(b"/tmp/stream/new".as_slice()));
    assert_eq!(realpath(b"/catalog/item-00/", &mut output), Err(ENOTDIR));
    assert_eq!(realpath(b"/catalog/item-00/..", &mut output), Err(ENOTDIR));
    assert_eq!(realpath(b"loop", &mut output), Err(ELOOP));
    assert_eq!(realpath(b"broken", &mut output), Err(ENOENT));
    assert_eq!(realpath(b"", &mut output), Err(ENOENT));
    assert_eq!(realpath(&[b'x'; PATH_MAX], &mut output), Err(ENAMETOOLONG));
    let mut short = [0xa5];
    assert_eq!(realpath(b"/", &mut short), Err(ERANGE));
    assert_eq!(short, [0xa5]);
    assert_eq!(getcwd(&mut output), Ok(b"/tmp".as_slice()));

    mkdir(b"/tmp/locked", 0o700).unwrap();
    close(open_mode(b"/tmp/unreadable", O_WRONLY | O_CREAT, 0).unwrap()).unwrap();
    seteuid(1234).unwrap();
    assert_eq!(realpath(b"locked/../unreadable", &mut output), Err(EACCES));
    assert_eq!(realpath(b"unreadable", &mut output), Ok(b"/tmp/unreadable".as_slice()));
    assert_eq!(open(b"unreadable", O_RDONLY), Err(EACCES));
    seteuid(0).unwrap();

    unsafe {
        let dest = output.as_mut_ptr().cast();
        let c_path = ffi::realpath(c"absolute//.".as_ptr(), dest);
        assert_eq!(c_path, dest);
        assert_eq!(CStr::from_ptr(c_path).to_bytes(), b"/catalog");
        let allocated = ffi::realpath(c"relative/item-00".as_ptr(), ptr::null_mut());
        assert!(!allocated.is_null());
        assert_eq!(CStr::from_ptr(allocated).to_bytes(), b"/catalog/item-00");
        free(allocated.cast());
        assert!(ffi::realpath(ptr::null(), dest).is_null());
        assert_eq!(__dcpu_errno_location().read(), EINVAL as c_int);
    }
    chdir(b"/").unwrap();
}
