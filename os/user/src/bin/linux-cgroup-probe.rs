#![no_std]
#![no_main]
use core::{
    fmt::{self, Write},
    ptr,
};
use dcpu32_user::{
    close, exit, fork, getpid, mkdir, open, pipe, read, rmdir,
    time::{self, CLOCK_MONOTONIC, CLOCK_PROCESS_CPUTIME_ID},
    vm, waitpid, write, ENOMEM, O_RDONLY, O_WRONLY,
};
const ROOT: &[u8] = b"/sys/fs/cgroup";
const FAMILY: &[u8] = b"/sys/fs/cgroup/family";
const A: &[u8] = b"/sys/fs/cgroup/family/a";
const B: &[u8] = b"/sys/fs/cgroup/family/b";
struct Text {
    b: [u8; 256],
    n: usize,
}
impl Text {
    fn new() -> Self {
        Self { b: [0; 256], n: 0 }
    }
    fn bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
}
impl Write for Text {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.b[self.n..self.n + s.len()].copy_from_slice(s.as_bytes());
        self.n += s.len();
        Ok(())
    }
}
fn path(dir: &[u8], name: &[u8]) -> Text {
    let mut p = Text::new();
    for a in [dir, b"/", name] {
        p.b[p.n..p.n + a.len()].copy_from_slice(a);
        p.n += a.len()
    }
    p
}
fn set(dir: &[u8], name: &[u8], v: &[u8]) {
    let p = path(dir, name);
    let fd = open(p.bytes(), O_WRONLY).unwrap();
    assert_eq!(write(fd, v), Ok(v.len()));
    close(fd).unwrap()
}
fn read_file(dir: &[u8], name: &[u8]) -> Text {
    let p = path(dir, name);
    let fd = open(p.bytes(), O_RDONLY).unwrap();
    let mut t = Text::new();
    t.n = read(fd, &mut t.b).unwrap();
    close(fd).unwrap();
    t
}
fn number(input: &[u8]) -> u64 {
    core::str::from_utf8(input.trim_ascii())
        .unwrap()
        .parse()
        .unwrap()
}
fn page_count(dir: &[u8]) -> u64 {
    number(read_file(dir, b"memory.current").bytes()) / 4096
}
fn send(fd: i32) {
    assert_eq!(write(fd, b"x"), Ok(1))
}
fn recv(fd: i32) {
    assert_eq!(read(fd, &mut [0]), Ok(1))
}
fn map(n: usize, flags: u32) -> Result<*mut u8, u32> {
    unsafe {
        vm::mmap(
            ptr::null_mut(),
            4096 * n,
            vm::PROT_READ | vm::PROT_WRITE,
            flags | vm::MAP_ANONYMOUS,
            -1,
            0,
        )
    }
}
fn clock(id: i32) -> i64 {
    let t = time::clock_gettime(id).unwrap();
    t.tv_sec * 1_000_000 + i64::from(t.tv_nsec) / 1000
}
fn burn() {
    let start = clock(CLOCK_PROCESS_CPUTIME_ID);
    while clock(CLOCK_PROCESS_CPUTIME_ID) - start < 5000 {
        for i in 0..250 {
            core::hint::black_box(i * i);
        }
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn _start() -> ! {
    run();
    write(1, b"Linux cgroups ok\n").unwrap();
    exit(0)
}
#[panic_handler]
fn panic(i: &core::panic::PanicInfo) -> ! {
    struct Errout;
    impl Write for Errout {
        fn write_str(&mut self, s: &str) -> fmt::Result {
            write(2, s.as_bytes()).map(|_| ()).map_err(|_| fmt::Error)
        }
    }
    let _ = writeln!(Errout, "linux-cgroup: {i}");
    exit(127)
}
fn sibling_path(index: usize) -> Text {
    let mut name = Text::new();
    write!(name, "sibling{index}").unwrap();
    path(ROOT, name.bytes())
}
fn run() {
    let mut mounts=[0;dcpu32_user::statvfs::MOUNT_POINTS_MAX];
    assert!(dcpu32_user::mount_points(&mut mounts).unwrap().split(|&c|c==0).any(|p|p==ROOT));
    assert!(read_file(ROOT, b"cgroup.controllers")
        .bytes()
        .starts_with(b"cpu memory"));
    set(ROOT, b"cgroup.subtree_control", b"+cpu +memory");
    // Keep siblings live so that FAMILY's CPU and page charges use a slot
    // above both the former 16-group limit and the first bitmap word.
    for index in 0..34 {
        mkdir(sibling_path(index).bytes(), 0o755).unwrap();
    }
    mkdir(FAMILY, 0o755).unwrap();
    set(FAMILY, b"cgroup.subtree_control", b"+cpu +memory");
    mkdir(A, 0o755).unwrap();
    mkdir(B, 0o755).unwrap();
    set(A, b"cgroup.procs", b"0");
    let shared = map(1, vm::MAP_SHARED).unwrap();
    unsafe { shared.write_volatile(19) };
    let (pr, pw) = pipe().unwrap();
    let (cr, cw) = pipe().unwrap();
    let pid = fork().unwrap();
    if pid == 0 {
        close(pr).unwrap();
        close(cw).unwrap();
        assert!(read_file(A, b"cgroup.procs")
            .bytes()
            .split(|&b| b == b'\n')
            .any(|s| !s.is_empty() && number(s) == getpid().unwrap() as u64));
        assert_eq!(unsafe { shared.read_volatile() }, 19);
        unsafe { shared.write_volatile(33) };
        set(B, b"cgroup.procs", b"0");
        send(pw);
        recv(cr);
        assert_eq!(map(8, vm::MAP_PRIVATE), Err(ENOMEM));
        send(pw);
        recv(cr);
        let x = map(8, vm::MAP_PRIVATE).unwrap();
        unsafe { vm::munmap(x, 32768).unwrap() };
        send(pw);
        recv(cr);
        burn();
        exit(0)
    }
    close(pw).unwrap();
    close(cr).unwrap();
    recv(pr);
    assert_eq!(unsafe { shared.read_volatile() }, 33);
    let baseline = page_count(FAMILY);
    let mut limit = Text::new();
    write!(limit, "{}", (baseline + 12) * 4096).unwrap();
    set(FAMILY, b"memory.max", limit.bytes());
    let x = map(8, vm::MAP_PRIVATE).unwrap();
    assert!(page_count(FAMILY) >= baseline + 8);
    send(cw);
    recv(pr);
    unsafe { vm::munmap(x, 32768).unwrap() };
    send(cw);
    recv(pr);
    set(FAMILY, b"cpu.max", b"1000 20000");
    let start = clock(CLOCK_MONOTONIC);
    send(cw);
    burn();
    assert_eq!(waitpid(pid, 0), Ok((pid, 0)));
    assert!(clock(CLOCK_MONOTONIC) - start >= 20000);
    let stats = read_file(FAMILY, b"cpu.stat");
    let count = stats
        .bytes()
        .split(|&b| b == b'\n')
        .find_map(|s| s.strip_prefix(b"nr_throttled "))
        .unwrap();
    assert!(number(count) > 0);
    set(ROOT, b"cgroup.procs", b"0");
    unsafe { vm::munmap(shared, 4096).unwrap() };
    close(cw).unwrap();
    close(pr).unwrap();
    rmdir(A).unwrap();
    rmdir(B).unwrap();
    rmdir(FAMILY).unwrap();
    for index in 0..34 {
        rmdir(sibling_path(index).bytes()).unwrap();
    }
}
