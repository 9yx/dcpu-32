#![no_std]
#![no_main]
use dcpu32_user::{self as os, O_CREAT, O_DIRECTORY, O_RDONLY, O_RDWR};

os::entry!(run);
const SELF: &[u8] = b"/linux-proc-probe";
const LINK: &[u8] = b"/proc/self/fd/20";
fn target(path: &[u8], expected: &[u8]) {
    let mut name = [0; 80];
    let len = os::readlink(path, &mut name).unwrap();
    assert_eq!(&name[..len], expected);
}
unsafe extern "C" fn private(_: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    os::linux_file::close_range(20, 20, os::linux_file::CLOSE_RANGE_UNSHARE).unwrap();
    assert_eq!(os::open(LINK, O_RDONLY), Err(os::ENOENT));
    core::ptr::null_mut()
}
fn run() -> i32 {
    if os::fstat(20).is_ok() {
        target(b"/proc/self/exe", SELF);
        let exe = os::open(b"/proc/self/exe", O_RDONLY).unwrap();
        let mut header = [0; 4];
        assert_eq!(os::read(exe, &mut header), Ok(4));
        assert_eq!(&header, b"\x7fELF");
        os::close(exe).unwrap();
        os::close(20).unwrap();
        assert_eq!(os::open(LINK, O_RDONLY), Err(os::ENOENT));
        os::write(1, b"Linux proc fd and exe ok\n").unwrap();
        return 0;
    }
    let file = os::open_mode(b"/tmp/proc-live", O_CREAT | O_RDWR, 0o600).unwrap();
    os::dup2(file, 20).unwrap();
    os::close(file).unwrap();
    os::write(20, b"held").unwrap();
    target(LINK, b"/tmp/proc-live");
    os::rename(b"/tmp/proc-live", b"/tmp/proc-moved").unwrap();
    target(LINK, b"/tmp/proc-moved");
    os::unlink(b"/tmp/proc-moved").unwrap();
    target(LINK, b"/tmp/proc-moved (deleted)");
    let dir = os::open(b"/proc/self/fd", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entries = [os::dirent::DirEntry::EMPTY; 6];
    let mut found = false;
    loop {
        let count = os::read_dir(dir, &mut entries, 0).unwrap();
        if count == 0 {
            break;
        }
        found |= entries[..count].iter().any(|e| e.name() == b"20");
    }
    assert!(found);
    os::close(dir).unwrap();
    let second = os::open(LINK, O_RDONLY).unwrap();
    let mut b = [0; 4];
    assert_eq!(os::read(second, &mut b), Ok(4));
    assert_eq!(&b, b"held");
    assert_eq!(os::read(20, &mut b), Ok(0));
    os::close(second).unwrap();
    let worker = unsafe { os::pthread::create(private, core::ptr::null_mut(), false) }.unwrap();
    assert_eq!(os::pthread::thread_join(worker), Ok(0));
    target(LINK, b"/tmp/proc-moved (deleted)");
    let (reader, writer) = os::pipe().unwrap();
    os::dup2(reader, 21).unwrap();
    os::close(reader).unwrap();
    let other = os::open(b"/proc/self/fd/21", O_RDONLY | os::O_NONBLOCK).unwrap();
    os::close(21).unwrap();
    os::write(writer, b"pipe").unwrap();
    assert_eq!(os::read(other, &mut b), Ok(4));
    assert_eq!(&b, b"pipe");
    os::close(other).unwrap();
    os::close(writer).unwrap();
    let child = os::fork().unwrap();
    if child == 0 {
        assert_eq!(os::read(os::open(LINK, O_RDONLY).unwrap(), &mut b), Ok(4));
        os::setuid(1000).unwrap();
        assert_eq!(os::open(LINK, O_RDONLY), Err(os::EACCES));
        os::exit(0);
    }
    assert_eq!(os::waitpid(child, 0), Ok((child, 0)));
    let _ = os::execve(SELF, &[SELF], &[]).unwrap();
    0
}
