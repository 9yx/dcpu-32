//! Verify a host export through the ordinary guest POSIX namespace.
#![no_std]
#![no_main]

use dcpu32_user::{
    close, dirent::DirEntry, open, read, read_dir, stat, write, O_DIRECTORY, O_RDONLY, O_WRONLY,
};

#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    dcpu32_user::exit(run())
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Error;
    impl Write for Error {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            write(2, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Error, "{info}");
    dcpu32_user::exit(127)
}

fn external_events() {
    use dcpu32_user::{linux_events::*, linux_inotify::*, O_NONBLOCK};
    let notices = inotify_init1(O_NONBLOCK).unwrap();
    let dir = inotify_add_watch(notices, b"/mnt/host", IN_CREATE | IN_MOVE | IN_DELETE).unwrap();
    let file = inotify_add_watch(notices, b"/mnt/host/hello.txt", IN_MODIFY | IN_ONESHOT).unwrap();
    let ep = epoll_create1(0).unwrap();
    epoll_ctl(
        ep,
        EPOLL_CTL_ADD,
        notices,
        Some(EpollEvent {
            events: EPOLLIN,
            data: 15,
        }),
    )
    .unwrap();
    write(1, b"host watches ready\n").unwrap();
    let expected: [(i32, u32, &[u8]); 6] = [
        (file, IN_MODIFY, b""),
        (file, IN_IGNORED, b""),
        (dir, IN_CREATE, b"first"),
        (dir, IN_MOVED_FROM, b"first"),
        (dir, IN_MOVED_TO, b"second"),
        (dir, IN_DELETE, b"second"),
    ];
    let mut index = 0;
    let mut cookie = 0;
    while index < expected.len() {
        let mut events = [EpollEvent::default()];
        assert_eq!(epoll_wait(ep, &mut events, 5000), Ok(1));
        assert_eq!(events[0].data, 15);
        let mut buffer = [0; 512];
        let n = read(notices, &mut buffer).unwrap();
        let mut records = &buffer[..n];
        while !records.is_empty() {
            let (wd, mask, name) = expected[index];
            let word = |i| u32::from_le_bytes(records[i..i + 4].try_into().unwrap());
            assert_eq!(word(0) as i32, wd);
            assert_eq!(word(4), mask);
            if mask == IN_MOVED_FROM {
                cookie = word(8);
                assert_ne!(cookie, 0);
            }
            if mask == IN_MOVED_TO {
                assert_eq!(word(8), cookie);
            }
            let len = word(12) as usize;
            assert_eq!(records[16..16 + len].split(|&c| c == 0).next(), Some(name));
            records = &records[16 + len..];
            index += 1;
        }
    }
    inotify_rm_watch(notices, dir).unwrap();
    let mut ignored = [0; 16];
    assert_eq!(read(notices, &mut ignored), Ok(16));
    assert_eq!(
        u32::from_le_bytes(ignored[4..8].try_into().unwrap()),
        IN_IGNORED
    );
    close(ep).unwrap();
    close(notices).unwrap();
}

fn run() -> i32 {
    let file = b"/mnt/host/hello.txt";
    let content = b"hello from host\n";
    assert_eq!(stat(file).unwrap().st_size, content.len() as i64);
    let fd = open(file, O_RDONLY).unwrap();
    let mut buffer = [0; 32];
    assert_eq!(read(fd, &mut buffer), Ok(content.len()));
    assert_eq!(&buffer[..content.len()], content);
    close(fd).unwrap();
    assert!(open(file, O_WRONLY).is_err());
    let dir = open(b"/mnt/host", O_RDONLY | O_DIRECTORY).unwrap();
    let mut entry = [DirEntry::EMPTY; 1];
    let mut found = false;
    while read_dir(dir, &mut entry, 0).unwrap() == 1 {
        found |= entry[0].name() == b"hello.txt";
    }
    assert!(found);
    close(dir).unwrap();
    external_events();
    let result = b"POSIX over VirtIO-9p ok\n";
    i32::from(write(1, result) != Ok(result.len()))
}
