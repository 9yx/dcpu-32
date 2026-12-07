#![no_std]
#![no_main]
use dcpu32_user::{
    close, exit, linux_events::*, linux_inotify::*, mkdir, open, read, rename, unlink, write,
    EAGAIN, EINVAL, O_CREAT, O_EXCL, O_NONBLOCK, O_RDWR,
};
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    exit(run())
}
#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    use core::fmt::{self, Write};
    struct Errout;
    impl Write for Errout {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            write(2, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Errout, "linux-inotify: {info}");
    exit(127)
}
fn take(stream: &mut &[u8], wd: i32, mask: u32, name: &[u8]) -> u32 {
    assert!(stream.len() >= 16);
    let word = |i| u32::from_le_bytes(stream[i..i + 4].try_into().unwrap());
    assert_eq!(word(0) as i32, wd);
    assert_eq!(word(4), mask);
    let cookie = word(8);
    let len = word(12) as usize;
    assert_eq!(stream[16..16 + len].split(|&b| b == 0).next(), Some(name));
    *stream = &stream[16 + len..];
    cookie
}
fn growing_queues(dir: &[u8]) {
    let mut source = [b'a'; 159];
    source[..dir.len()].copy_from_slice(dir);
    source[dir.len()] = b'/';
    let mut dest = source;
    dest[158] = b'b';
    close(open(&source, O_CREAT | O_EXCL | O_RDWR).unwrap()).unwrap();
    let mut fds = [0; 6];
    let mut watches = [0; 6];
    for (fd, watch) in fds.iter_mut().zip(&mut watches) {
        *fd = inotify_init1(O_NONBLOCK).unwrap();
        *watch = inotify_add_watch(*fd, dir, IN_MOVE).unwrap();
    }
    for _ in 0..8 {
        rename(&source, &dest).unwrap();
        rename(&dest, &source).unwrap();
    }
    for (fd, wd) in fds.into_iter().zip(watches) {
        let mut buf = [0; 192];
        for _ in 0..8 {
            for (from, to) in [(&source, &dest), (&dest, &source)] {
                let n = read(fd, &mut buf).unwrap();
                let cookie = take(&mut &buf[..n], wd, IN_MOVED_FROM, &from[dir.len() + 1..]);
                let n = read(fd, &mut buf).unwrap();
                assert_eq!(take(&mut &buf[..n], wd, IN_MOVED_TO, &to[dir.len() + 1..]), cookie);
            }
        }
        assert_eq!(read(fd, &mut buf), Err(EAGAIN));
        close(fd).unwrap();
    }
    unlink(&source).unwrap();
}

fn run() -> i32 {
    let dir = b"/tmp/watch-probe";
    let first = b"/tmp/watch-probe/first";
    let next = b"/tmp/watch-probe/next";
    mkdir(dir, 0o700).unwrap();
    let fd = inotify_init1(O_NONBLOCK).unwrap();
    let parent = inotify_add_watch(
        fd,
        dir,
        IN_ONLYDIR | IN_CREATE | IN_MODIFY | IN_CLOSE_WRITE | IN_MOVE | IN_DELETE,
    )
    .unwrap();
    let ep = epoll_create1(0).unwrap();
    epoll_ctl(
        ep,
        EPOLL_CTL_ADD,
        fd,
        Some(EpollEvent {
            events: EPOLLIN | EPOLLET,
            data: 111,
        }),
    )
    .unwrap();
    let mut ev = [EpollEvent::default()];
    assert_eq!(epoll_wait(ep, &mut ev, 0), Ok(0));
    let file = open(first, O_CREAT | O_EXCL | O_RDWR).unwrap();
    let one = inotify_add_watch(fd, first, IN_MODIFY | IN_ONESHOT).unwrap();
    write(file, b"abc").unwrap();
    close(file).unwrap();
    rename(first, next).unwrap();
    unlink(next).unwrap();
    assert_eq!(epoll_wait(ep, &mut ev, 50), Ok(1));
    assert_eq!(ev[0].data, 111);
    let mut buf = [0; 512];
    assert_eq!(read(fd, &mut buf[..16]), Err(EINVAL));
    let n = read(fd, &mut buf).unwrap();
    let mut stream = &buf[..n];
    take(&mut stream, parent, IN_CREATE, b"first");
    take(&mut stream, one, IN_MODIFY, b"");
    take(&mut stream, one, IN_IGNORED, b"");
    take(&mut stream, parent, IN_MODIFY, b"first");
    take(&mut stream, parent, IN_CLOSE_WRITE, b"first");
    let cookie = take(&mut stream, parent, IN_MOVED_FROM, b"first");
    assert_ne!(cookie, 0);
    assert_eq!(take(&mut stream, parent, IN_MOVED_TO, b"next"), cookie);
    take(&mut stream, parent, IN_DELETE, b"next");
    assert!(stream.is_empty());
    assert_eq!(read(fd, &mut buf), Err(EAGAIN));
    assert_eq!(epoll_wait(ep, &mut ev, 0), Ok(0));
    let other_dir = b"/tmp/other-watch";
    let alias = b"/tmp/other-watch/alias";
    let renamed = b"/tmp/other-watch/renamed";
    mkdir(other_dir, 0o700).unwrap();
    let first_fd = open(first, O_CREAT | O_EXCL | O_RDWR).unwrap();
    dcpu32_user::link(first, alias).unwrap();
    let next_fd = open(alias, O_RDWR).unwrap();
    let other = inotify_add_watch(fd, other_dir, IN_MODIFY | IN_CLOSE_WRITE).unwrap();
    rename(alias, renamed).unwrap();
    let duplicate = dcpu32_user::dup(first_fd).unwrap();
    close(first_fd).unwrap();
    write(duplicate, b"a").unwrap();
    write(next_fd, b"b").unwrap();
    close(next_fd).unwrap();
    close(duplicate).unwrap();
    let n = read(fd, &mut buf).unwrap();
    let mut stream = &buf[..n];
    take(&mut stream, parent, IN_CREATE, b"first");
    take(&mut stream, parent, IN_MODIFY, b"first");
    take(&mut stream, other, IN_MODIFY, b"renamed");
    take(&mut stream, other, IN_CLOSE_WRITE, b"renamed");
    take(&mut stream, parent, IN_CLOSE_WRITE, b"first");
    assert!(stream.is_empty());
    inotify_rm_watch(fd, parent).unwrap();
    let n = read(fd, &mut buf).unwrap();
    take(&mut &buf[..n], parent, IN_IGNORED, b"");
    close(ep).unwrap();
    close(fd).unwrap();
    growing_queues(dir);
    write(1, b"Linux inotify ok\n").unwrap();
    0
}
