#![no_std]
#![no_main]
use dcpu32_user::{self as os, O_CREAT, O_DIRECTORY, O_RDONLY, O_RDWR};

#[unsafe(no_mangle)]
pub unsafe extern "C" fn _start(block: *const dcpu32_guest::StartBlock) -> ! {
    let args = unsafe { block.as_ref().and_then(|block| dcpu32_guest::Args::from_start(block)) };
    if let Some(mode @ (b"mapped" | b"locked")) = args.as_ref().and_then(|args| args.get(0)) {
        let (uid, gid) = if mode == b"mapped" { (1234, 2345) } else { (1000, 1000) };
        assert_eq!(os::getresuid(), Ok([1000, uid, uid]));
        assert_eq!(os::getresgid(), Ok([1000, gid, gid]));
        os::exit(0);
    }
    os::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    if let Some(location) = info.location() {
        let n = location.line();
        let _ = os::write(2, b"linux-proc-probe failed on line ");
        let _ = os::write(2, &[b'0' + (n / 100 % 10) as u8, b'0' + (n / 10 % 10) as u8,
            b'0' + (n % 10) as u8, b'\n']);
    }
    os::exit(127)
}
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
fn file_mapping_identity() {
    use os::vm::{mmap, mprotect, munmap, MAP_PRIVATE, MAP_SHARED, PROT_READ, PROT_WRITE, PAGE_SIZE};
    let size = PAGE_SIZE as usize;
    let fd = os::open_mode(b"/tmp/proc-mapped", O_CREAT | O_RDWR, 0o600).unwrap();
    os::ftruncate(fd, (3 * size) as i64).unwrap();
    let file = os::fstat(fd).unwrap();
    let private = unsafe {
        mmap(core::ptr::null_mut(), 2 * size, PROT_READ | PROT_WRITE, MAP_PRIVATE, fd, size as i64).unwrap()
    };
    let shared = unsafe { mmap(core::ptr::null_mut(), size, PROT_READ, MAP_SHARED, fd, size as i64).unwrap() };
    let high_offset = (1u64 << 32) + size as u64;
    let past_end = unsafe { mmap(core::ptr::null_mut(), 2 * size, PROT_READ, MAP_SHARED, fd, high_offset as i64).unwrap() };
    unsafe { mprotect(past_end.add(size), size, os::vm::PROT_NONE).unwrap(); }
    unsafe { mprotect(private.add(size), size, PROT_READ).unwrap(); }
    os::close(fd).unwrap();
    os::rename(b"/tmp/proc-mapped", b"/tmp/proc-mapped\nfile").unwrap();
    os::unlink(b"/tmp/proc-mapped\nfile").unwrap();
    let child = os::fork().unwrap();
    if child != 0 {
        assert_eq!(os::waitpid(child, 0), Ok((child, 0)));
        unsafe { munmap(private, 2 * size).unwrap(); munmap(shared, size).unwrap(); munmap(past_end, 2 * size).unwrap(); }
        return;
    }
    let maps = os::open(b"/proc/self/maps", O_RDONLY).unwrap();
    let mut buffer = [0; 512];
    let mut used = 0;
    let mut seen = [false; 5];
    loop {
        let n = os::read(maps, &mut buffer[used..]).unwrap();
        if n == 0 { break; }
        used += n;
        let mut start = 0;
        while let Some(end) = buffer[start..used].iter().position(|&b| b == b'\n') {
            let line = core::str::from_utf8(&buffer[start..start + end]).unwrap();
            let mut fields = line.split_ascii_whitespace();
            let (lo, hi) = fields.next().unwrap().split_once('-').unwrap();
            let lo = usize::from_str_radix(lo, 16).unwrap();
            let hi = usize::from_str_radix(hi, 16).unwrap();
            let permissions = fields.next().unwrap();
            let offset = u64::from_str_radix(fields.next().unwrap(), 16).unwrap();
            let device = fields.next().unwrap();
            let inode = fields.next().unwrap().parse::<u64>().unwrap();
            for (i, (address, rights, position)) in [
                (private as usize, "rw-p", size as u64), (private as usize + size, "r--p", (size * 2) as u64),
                (shared as usize, "r--s", size as u64),
                (past_end as usize, "r--s", high_offset), (past_end as usize + size, "---s", high_offset + size as u64),
            ].into_iter().enumerate() {
                if (lo..hi).contains(&address) {
                    assert_eq!(permissions, rights);
                    if offset + (address - lo) as u64 != position {
                        os::write(2, line.as_bytes()).unwrap();
                        os::write(2, b"\n").unwrap();
                        panic!("incorrect file offset");
                    }
                    assert_eq!(inode, file.st_ino);
                    let (major, minor) = device.split_once(':').unwrap();
                    assert_eq!(u32::from_str_radix(major, 16).unwrap(), (file.st_dev >> 8) & 0xfff);
                    assert_eq!(u32::from_str_radix(minor, 16).unwrap(), (file.st_dev & 0xff) | ((file.st_dev >> 12) & 0xfff00));
                    assert!(line.ends_with(r" /tmp/proc-mapped\012file (deleted)"));
                    seen[i] = true;
                }
            }
            start += end + 1;
        }
        buffer.copy_within(start..used, 0);
        used -= start;
        assert!(used < buffer.len());
    }
    assert_eq!(seen, [true; 5]);
    os::close(maps).unwrap();
    os::exit(0);
}

fn run() -> i32 {
    for path in [b"/proc/self/uid_map", b"/proc/self/gid_map"] {
        let fd = os::open(path, O_RDONLY).unwrap();
        let mut bytes = [0; 33];
        assert_eq!(os::read(fd, &mut bytes[..11]), Ok(11));
        assert_eq!(os::read(fd, &mut bytes[11..]), Ok(22));
        assert_eq!(&bytes, b"         0          0 4294967295\n");
        assert_eq!(os::read(fd, &mut bytes), Ok(0));
        os::close(fd).unwrap();
    }
    let uid_map = os::open(b"/proc/self/uid_map", os::O_WRONLY).unwrap();
    assert_eq!(os::write(uid_map, b"0 0 1\n"), Err(os::EPERM));
    os::close(uid_map).unwrap();
    let groups = os::open(b"/proc/self/setgroups", O_RDONLY).unwrap();
    let mut policy = [0; 6];
    assert_eq!(os::read(groups, &mut policy), Ok(6));
    assert_eq!(&policy, b"allow\n");
    os::close(groups).unwrap();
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
    for mode in [b"mapped", b"locked"] {
        let child = os::fork().unwrap();
        if child == 0 {
            os::setgid(1000).unwrap();
            os::setuid(1000).unwrap();
            if mode == b"locked" {
                os::process::control(dcpu32_os_abi::process_control::SET_NO_NEW_PRIVS, [1, 0, 0, 0]).unwrap();
            }
            os::execve(b"/setid-probe", &[mode], &[]).unwrap();
            os::exit(126);
        }
        assert_eq!(os::waitpid(child, 0), Ok((child, 0)));
    }
    file_mapping_identity();
    let file = os::open_mode(b"/tmp/proc-live", O_CREAT | O_RDWR, 0o600).unwrap();
    os::fchown(file, 1200, 1300).unwrap();
    os::chown(b"/tmp/proc-live", u32::MAX, 1400).unwrap();
    let owner = os::fstat(file).unwrap();
    assert_eq!((owner.st_uid, owner.st_gid), (1200, 1400));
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
    os::execve(SELF, &[SELF], &[]).unwrap()
}
