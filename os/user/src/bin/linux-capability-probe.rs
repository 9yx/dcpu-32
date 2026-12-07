#![no_std]
#![no_main]
use dcpu32_os_abi::capability::{Data, Header, SYS_TIME, VERSION_1, VERSION_3};
use dcpu32_user::{
    exit,
    ffi::{capget, capset},
    fork, getpid, time, waitpid, write, EPERM,
};

dcpu32_user::entry!(run);

fn run() -> i32 {
    let mut header = Header { version: 0, pid: 0 };
    assert_eq!(capget(&mut header, core::ptr::null_mut()), 0);
    assert_eq!(header.version, VERSION_3);
    assert_eq!(
        unsafe { dcpu32_user::ffi::syscall(172) },
        getpid().unwrap() as i32
    );
    assert_eq!(unsafe { dcpu32_user::ffi::syscall(-1) }, -1);
    let mut via_syscall = [Data::default(); 2];
    assert_eq!(
        unsafe {
            dcpu32_user::ffi::syscall(90, &mut header as *mut Header, via_syscall.as_mut_ptr())
        },
        0
    );
    let mut data = [Data::default(); 2];
    let mask = 1 << SYS_TIME;
    assert_eq!(capget(&mut header, data.as_mut_ptr()), 0);
    assert_ne!(data[0].effective & mask, 0);
    let saved = data;
    data[0].effective &= !mask;
    assert_eq!(capset(&mut header, data.as_ptr()), 0);
    let now = time::clock_gettime(time::CLOCK_REALTIME).unwrap();
    assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(EPERM));
    let child = fork().unwrap();
    if child == 0 {
        assert_eq!(capget(&mut header, data.as_mut_ptr()), 0);
        assert_eq!(data[0].effective & mask, 0);
        assert_ne!(data[0].permitted & mask, 0);
        let path = b"/tmp/file-caps";
        let fd = dcpu32_user::open_mode(path, dcpu32_user::O_CREAT | dcpu32_user::O_RDWR, 0o600).unwrap();
        dcpu32_user::fchown(fd, 1001, 1002).unwrap();
        dcpu32_user::fchmod(fd, 0).unwrap();
        dcpu32_user::close(dcpu32_user::open(path, dcpu32_user::O_RDONLY).unwrap()).unwrap();
        data[0].effective &= !(1 << dcpu32_os_abi::capability::DAC_OVERRIDE);
        assert_eq!(capset(&mut header, data.as_ptr()), 0);
        dcpu32_user::close(dcpu32_user::open(path, dcpu32_user::O_RDONLY).unwrap()).unwrap();
        assert_eq!(dcpu32_user::open(path, dcpu32_user::O_WRONLY), Err(dcpu32_user::EACCES));
        data[0].effective &= !(1 << dcpu32_os_abi::capability::MKNOD);
        assert_eq!(capset(&mut header, data.as_ptr()), 0);
        assert_eq!(dcpu32_user::mknod(b"/tmp/cap-denied-device", dcpu32_user::stat::S_IFCHR | 0o600, 0), Err(EPERM));
        data[0].effective &= !dcpu32_os_abi::capability::FILE_CAPS;
        assert_eq!(capset(&mut header, data.as_ptr()), 0);
        assert_eq!(dcpu32_user::open(path, dcpu32_user::O_RDONLY), Err(dcpu32_user::EACCES));
        assert_eq!(dcpu32_user::fchown(fd, 0, 0), Err(EPERM));
        assert_eq!(dcpu32_user::fchmod(fd, 0o600), Err(EPERM));
        dcpu32_user::close(fd).unwrap();
        data[0].effective &= !((1 << dcpu32_os_abi::capability::SETUID) | (1 << dcpu32_os_abi::capability::SETGID));
        assert_eq!(capset(&mut header, data.as_ptr()), 0);
        assert_eq!(dcpu32_user::setuid(1234), Err(EPERM));
        assert_eq!(dcpu32_user::setgid(1234), Err(EPERM));
        assert_eq!(dcpu32_user::setgroups(&[]), Err(EPERM));
        data[0].permitted &= !mask;
        assert_eq!(capset(&mut header, data.as_ptr()), 0);
        assert_eq!(capset(&mut header, saved.as_ptr()), -1);
        assert_eq!(time::clock_settime(time::CLOCK_REALTIME, now), Err(EPERM));
        exit(0);
    }
    assert_eq!(waitpid(child, 0), Ok((child, 0)));
    header.pid = getpid().unwrap() as i32;
    assert_eq!(capset(&mut header, saved.as_ptr()), 0);
    time::clock_settime(time::CLOCK_REALTIME, now).unwrap();
    header.version = VERSION_1;
    data[1].effective = 0x12345678;
    assert_eq!(capget(&mut header, data.as_mut_ptr()), 0);
    assert_eq!(data[1].effective, 0x12345678);
    write(1, b"Linux capabilities ok\n").unwrap();
    0
}
