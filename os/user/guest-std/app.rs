//! Built with the private libstd. The tablet POSIX client has its own compiler.
mod span;
use span::Span;
use std::{
    alloc::Layout,
    ffi::{CString, OsString},
    io::SeekFrom,
    slice,
    sync::OnceLock,
    time::Duration,
};

struct Inputs {
    args: Vec<OsString>,
    env: Vec<(OsString, OsString)>,
}

static INPUTS: OnceLock<Inputs> = OnceLock::new();

extern "C" {
    #[link_name = "main"]
    fn rust_main(argc: i32, argv: *const *const u8) -> i32;
    fn app_alloc(size: usize, align: usize) -> *mut u8;
    fn app_free(p: *mut u8, size: usize, align: usize);
    fn app_open(path: Span, bits: u8) -> i64;
    fn app_read(fd: i32, p: *mut u8, n: usize) -> i64;
    fn app_write(fd: i32, b: Span) -> i64;
    fn app_close(fd: i32);
    fn app_dup(fd: i32) -> i64;
    fn app_seek(fd: i32, offset: i64, origin: u32) -> i64;
    fn app_unlink(p: Span) -> i64;
    fn app_mkdir(p: Span) -> i64;
    fn app_rmdir(p: Span) -> i64;
    fn app_rename(p: Span, q: Span) -> i64;
    fn app_now(real: bool) -> i64;
    fn app_sleep(seconds: i64, nanos: i32) -> i64;
    fn app_pid() -> i64;
    fn app_exit(code: i32) -> !;
    fn app_spawn(args: *const Span, argc: usize, env: *const Span, envc: usize) -> i64;
    fn app_wait(pid: i32, poll: bool) -> i64;
    fn app_kill(pid: i32) -> i64;
}

fn string(bytes: &[u8]) -> OsString {
    // The private target uses sys/os_str/bytes, including non-UTF8 names.
    unsafe { OsString::from_encoded_bytes_unchecked(bytes.to_vec()) }
}

#[no_mangle]
unsafe extern "C" fn std_start(
    args: *const Span,
    argc: usize,
    env: *const Span,
    envc: usize,
) -> i32 {
    let args: Vec<_> = slice::from_raw_parts(args, argc)
        .iter()
        .map(|s| string(s.bytes()))
        .collect();
    let env = slice::from_raw_parts(env, envc)
        .iter()
        .filter_map(|s| {
            let entry = s.bytes();
            let n = entry.iter().position(|&b| b == b'=')?;
            Some((string(&entry[..n]), string(&entry[n + 1..])))
        })
        .collect();
    let strings: Vec<_> = args
        .iter()
        .map(|s| CString::new(s.as_encoded_bytes()).unwrap())
        .collect();
    let mut argv: Vec<_> = strings.iter().map(|s| s.as_ptr().cast::<u8>()).collect();
    argv.push(std::ptr::null());
    if INPUTS.set(Inputs { args, env }).is_err() {
        return 126;
    }
    rust_main(strings.len() as i32, argv.as_ptr())
}

fn result(n: i64) -> Result<u64, u32> {
    if n < 0 {
        Err(n.unsigned_abs() as u32)
    } else {
        Ok(n as u64)
    }
}
#[no_mangle]
unsafe fn guest_alloc(layout: Layout) -> *mut u8 {
    app_alloc(layout.size(), layout.align())
}
#[no_mangle]
unsafe fn guest_dealloc(p: *mut u8, layout: Layout) {
    app_free(p, layout.size(), layout.align())
}
#[no_mangle]
fn guest_args() -> Vec<OsString> {
    INPUTS.get().unwrap().args.clone()
}
#[no_mangle]
fn guest_env() -> Vec<(OsString, OsString)> {
    INPUTS.get().unwrap().env.clone()
}
#[no_mangle]
fn guest_open(path: &[u8], options: [bool; 6]) -> Result<i32, u32> {
    let bits = options
        .iter()
        .enumerate()
        .fold(0, |mask, (i, &yes)| mask | (u8::from(yes) << i));
    result(unsafe { app_open(Span::new(path), bits) }).map(|n| n as i32)
}
#[no_mangle]
fn guest_read(fd: i32, b: &mut [u8]) -> Result<usize, u32> {
    result(unsafe { app_read(fd, b.as_mut_ptr(), b.len()) }).map(|n| n as usize)
}
#[no_mangle]
fn guest_write(fd: i32, b: &[u8]) -> Result<usize, u32> {
    result(unsafe { app_write(fd, Span::new(b)) }).map(|n| n as usize)
}
#[no_mangle]
fn guest_close(fd: i32) {
    unsafe { app_close(fd) }
}
#[no_mangle]
fn guest_dup(fd: i32) -> Result<i32, u32> {
    result(unsafe { app_dup(fd) }).map(|n| n as i32)
}
#[no_mangle]
fn guest_seek(fd: i32, pos: SeekFrom) -> Result<u64, u32> {
    let (offset, origin) = match pos {
        SeekFrom::Start(n) => (i64::try_from(n).map_err(|_| 22u32)?, 0),
        SeekFrom::Current(n) => (n, 1),
        SeekFrom::End(n) => (n, 2),
    };
    result(unsafe { app_seek(fd, offset, origin) })
}
#[no_mangle]
fn guest_unlink(path: &[u8]) -> Result<(), u32> {
    result(unsafe { app_unlink(Span::new(path)) }).map(|_| ())
}
#[no_mangle]
fn guest_mkdir(path: &[u8]) -> Result<(), u32> {
    result(unsafe { app_mkdir(Span::new(path)) }).map(|_| ())
}
#[no_mangle]
fn guest_rmdir(path: &[u8]) -> Result<(), u32> {
    result(unsafe { app_rmdir(Span::new(path)) }).map(|_| ())
}
#[no_mangle]
fn guest_rename(p: &[u8], q: &[u8]) -> Result<(), u32> {
    result(unsafe { app_rename(Span::new(p), Span::new(q)) }).map(|_| ())
}
#[no_mangle]
fn guest_now(real: bool) -> Duration {
    Duration::from_nanos(result(unsafe { app_now(real) }).unwrap())
}
#[no_mangle]
fn guest_sleep(d: Duration) {
    result(unsafe { app_sleep(d.as_secs().try_into().unwrap(), d.subsec_nanos() as i32) }).unwrap();
}
#[no_mangle]
fn guest_pid() -> u32 {
    result(unsafe { app_pid() }).unwrap() as u32
}
#[no_mangle]
fn guest_exit(code: i32) -> ! {
    unsafe { app_exit(code) }
}
#[no_mangle]
fn guest_spawn(argv: &[OsString], env: &[OsString]) -> Result<i32, u32> {
    let span = |s: &OsString| Span::new(s.as_encoded_bytes());
    let args: Vec<_> = argv.iter().map(span).collect();
    let env: Vec<_> = env.iter().map(span).collect();
    result(unsafe { app_spawn(args.as_ptr(), args.len(), env.as_ptr(), env.len()) })
        .map(|n| n as i32)
}
#[no_mangle]
fn guest_wait(pid: i32, poll: bool) -> Result<Option<i32>, u32> {
    result(unsafe { app_wait(pid, poll) }).map(|n| n.checked_sub(1).map(|s| s as i32))
}
#[no_mangle]
fn guest_kill(pid: i32) -> Result<(), u32> {
    result(unsafe { app_kill(pid) }).map(|_| ())
}
