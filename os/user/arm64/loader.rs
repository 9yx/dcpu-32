//! The console owns the staging window except while the server polls USB.
use super::executable::{self, Image, BLOCK, ENTRY, LIMIT, SPLIT};
use dcpu32_user::{self as os, console_requests as request, ffi::Environment};
const STAGING: usize = 0x42400000;
const KEY: &[u8; 32] = include_bytes!(concat!(env!("ARM64_PAIR"), "/monitor.key"));
const BIN: &[u8] = b"/data/bin";
const LIB: &[u8] = b"/data/lib";
fn directory(name: &[u8]) -> &'static [u8] {
    if executable::library_name(name) {
        LIB
    } else {
        BIN
    }
}
const BACKUP: &[u8] = b"/data/previous";

fn publish(commit: bool) -> bool {
    let mut result = commit as usize;
    unsafe {
        core::arch::asm!("svc #8",inout("x0")result);
    }
    result == 1
}
pub unsafe fn receive(index: usize, data: *const u8) {
    assert!(index < LIMIT / BLOCK);
    unsafe { core::ptr::copy_nonoverlapping(data, (STAGING + index * BLOCK) as *mut u8, BLOCK) }
}
fn check(bytes: &[u8]) -> Result<Image<'_>, u32> {
    let image = executable::parse(bytes).ok_or(os::EINVAL)?;
    let (body, tag) = bytes.split_at(bytes.len() - 32);
    if !request::authentic(KEY, body, tag) {
        return Err(os::EACCES);
    }
    Ok(image)
}
fn path<'a>(dir: &[u8], name: &[u8], buf: &'a mut [u8; 40]) -> &'a [u8] {
    buf[..dir.len()].copy_from_slice(dir);
    buf[dir.len()] = b'/';
    let end = dir.len() + 1 + name.len();
    buf[dir.len() + 1..end].copy_from_slice(name);
    &buf[..end]
}
fn read<'a>(file: &[u8], name: &[u8], buf: &'a mut [u8]) -> Result<Image<'a>, u32> {
    let fd = os::open(file, os::O_RDONLY | os::O_NONBLOCK | os::O_NOFOLLOW)?;
    let result = (|| {
        let stat = os::fstat(fd)?;
        if stat.st_mode & os::stat::S_IFMT != os::stat::S_IFREG || stat.st_mode & 0o111 == 0 {
            return Err(os::EACCES);
        }
        let size = usize::try_from(stat.st_size).map_err(|_| os::EINVAL)?;
        let bytes = buf.get_mut(..size).ok_or(os::EINVAL)?;
        for part in bytes.chunks_mut(4096) {
            if request::read_block(fd, part)? != part.len() {
                return Err(os::EIO);
            }
        }
        Ok(size)
    })();
    let closed = os::close(fd);
    let size = result?;
    closed?;
    let image = check(&buf[..size])?;
    if image.name != name {
        return Err(os::EACCES);
    }
    Ok(image)
}
use executable::{Registry, Windows, CAP, TLS_BYTES};
#[repr(align(4096))]
struct Thread([u8; TLS_BYTES]);
static mut TLS: Thread = Thread([0; TLS_BYTES]);
static mut CACHE: [u8; CAP] = [0; CAP];
static mut REGISTRY: Option<Registry> = None;

// PID 1 invokes one command synchronously. During a callback only the
// unoccupied tail of RW and TLS may be borrowed, never live application data.
unsafe fn windows(registry: &Registry) -> Windows<'static> {
    let tail = |base: usize| unsafe {
        core::slice::from_raw_parts_mut(
            (base + SPLIT + registry.used) as *mut u8,
            CAP - registry.used,
        )
    };
    let start = registry.tls_used();
    Windows {
        code: tail(STAGING),
        data: tail(0x42200000),
        tls: unsafe {
            core::slice::from_raw_parts_mut(
                (&raw mut TLS.0).cast::<u8>().add(start),
                TLS_BYTES - start,
            )
        },
    }
}
unsafe extern "C" fn command_port(
    op: u32,
    arg: u32,
    src: *const u8,
    n: usize,
    dst: *mut u8,
    m: usize,
) -> i32 {
    use request::{DL_CLOSE, DL_OPEN, DL_SYM};
    if !matches!(op, DL_OPEN | DL_SYM | DL_CLOSE) {
        return unsafe { request::local_port(op, arg, src, n, dst, m) };
    }
    let Some(registry) = (unsafe { &mut *(&raw mut REGISTRY) }).as_mut() else {
        return -(os::ENOSYS as i32);
    };
    let input = unsafe { core::slice::from_raw_parts(src, n) };
    let cache = unsafe { &mut *(&raw mut CACHE) };
    let result = match op {
        DL_OPEN => {
            let name = input.strip_prefix(b"/data/lib/").unwrap_or(input);
            let previous = registry.used;
            let win = unsafe { windows(registry) };
            let handle = registry.open(cache, win, None, name, arg, fetch);
            if registry.used != previous {
                assert!(publish(true))
            }
            handle.map(|h| h as usize)
        }
        DL_SYM => registry.symbol(cache, arg, input, (&raw const TLS) as usize),
        _ => registry.close(arg).map(|()| 0),
    };
    result.map_or(-(os::EINVAL as i32), |n| n as i32)
}
fn fetch(name: &[u8], buf: &mut [u8]) -> Option<(usize, usize)> {
    Loader::load(buf, name).ok().map(|m| (m.size, m.memory))
}

pub struct Loader {
    available: bool,
}
impl Loader {
    pub fn new() -> Self {
        Self {
            available: publish(false),
        }
    }
    fn buffer(&mut self) -> Result<&mut [u8], u32> {
        if !self.available {
            return Err(os::ENOSYS);
        }
        Ok(unsafe { core::slice::from_raw_parts_mut(STAGING as *mut u8, LIMIT) })
    }
    pub fn list(&self) {
        let Ok(fd) = os::open(BIN, os::O_RDONLY | os::O_DIRECTORY) else {
            super::write(b"USB rescue");
            return;
        };
        let mut entry = os::dirent::DirEntry::EMPTY;
        while os::read_dir(fd, core::slice::from_mut(&mut entry), 0) == Ok(1) {
            if executable::valid_name(entry.name()) {
                super::write(entry.name());
                super::write(b" ");
            }
        }
        let _ = os::close(fd);
    }
    pub fn install(&mut self, blocks: usize) -> Result<(), u32> {
        if !(1..=LIMIT / BLOCK).contains(&blocks) {
            return Err(os::EINVAL);
        }
        let bytes = &self.buffer()?[..blocks * BLOCK];
        let image = check(bytes)?;
        let mut name = [0; 16];
        name[..image.name.len()].copy_from_slice(image.name);
        let name = &name[..image.name.len()];
        let version = image.generation;
        let primary = directory(name);
        for dir in [primary, BACKUP] {
            match os::mkdir(dir, 0o755) {
                Ok(()) | Err(os::EEXIST) => (),
                Err(e) => return Err(e),
            }
        }
        let mut dst = [0; 40];
        let dst = path(primary, name, &mut dst);
        let mut old = [0; 40];
        let old = path(BACKUP, name, &mut old);
        let mut tmp = [0; 40];
        let temp = path(primary, name, &mut tmp).len();
        tmp[temp..temp + 4].copy_from_slice(b".new");
        let tmp = &tmp[..temp + 4];
        let fd = os::open_mode(tmp, os::O_CREAT | os::O_EXCL | os::O_WRONLY, 0o755)?;
        let result = (|| {
            for part in bytes.chunks(4096) {
                if request::write_block(fd, part)? != part.len() {
                    return Err(os::EIO);
                }
            }
            os::fsync(fd)
        })();
        let saved = result.and(os::close(fd)).and_then(|_| {
            let buf = self.buffer()?;
            if read(tmp, name, buf)?.generation != version {
                return Err(os::EIO);
            }
            match read(dst, name, buf) {
                Ok(previous) if previous.generation >= version => return Err(os::EINVAL),
                Ok(_) => os::rename(dst, old)?,
                Err(os::ENOENT) => (),
                Err(e) => return Err(e),
            }
            os::rename(tmp, dst)
        });
        if saved.is_err() {
            let _ = os::unlink(tmp);
        }
        saved
    }
    fn load<'a>(buf: &'a mut [u8], name: &[u8]) -> Result<Image<'a>, u32> {
        if !executable::valid_name(name) && !executable::library_name(name) {
            return Err(os::EINVAL);
        }
        #[cfg(scripted_keys)]
        {
            // QEMU supplies independently signed test files instead of UFS.
            let mut fixtures =
                unsafe { core::slice::from_raw_parts((STAGING + LIMIT) as *const u8, LIMIT) };
            while fixtures.len() >= 4 {
                let n = u32::from_le_bytes(fixtures[..4].try_into().unwrap()) as usize;
                if n == 0 || n > fixtures.len() - 4 {
                    break;
                }
                let bytes = &fixtures[4..4 + n];
                if executable::parse(bytes).is_some_and(|image| image.name == name) {
                    buf.get_mut(..n).ok_or(os::EINVAL)?.copy_from_slice(bytes);
                    return check(&buf[..n]);
                }
                fixtures = &fixtures[4 + n..];
            }
            return Err(os::ENOENT);
        }
        #[cfg(not(scripted_keys))]
        {
            let mut file = [0; 40];
            let primary = directory(name);
            let dst = path(primary, name, &mut file);
            let dir = if matches!(os::lstat(dst), Err(os::ENOENT)) {
                BACKUP
            } else {
                primary
            };
            read(path(dir, name, &mut file), name, buf)
        }
    }
    pub fn version(&mut self, name: &[u8]) -> u64 {
        self.buffer()
            .and_then(|buf| Self::load(buf, name))
            .map_or(0, |image| image.generation)
    }
    pub fn run(&mut self, line: &[u8], env: &Environment) -> Option<i32> {
        let name = line
            .split(u8::is_ascii_whitespace)
            .find(|s| !s.is_empty())?;
        if !executable::valid_name(name) {
            return None;
        }
        let buf = self.buffer().ok()?;
        let image = match Self::load(buf, name) {
            Ok(image) => image,
            Err(os::ENOENT | os::ENOSYS) => return None,
            Err(_) => {
                super::write(b"Cannot load executable");
                return Some(126);
            }
        };
        let data = unsafe { core::slice::from_raw_parts_mut(0x42200000 as *mut u8, LIMIT) };
        data.fill(0);
        data[..image.data.len()].copy_from_slice(image.data);
        let text_len = image.text_len;
        let mut registry = Registry::default();
        let available = image.size <= SPLIT && image.memory <= SPLIT;
        if image.dynamic.is_some() {
            let size = image.size;
            let (app, lib) = buf.split_at_mut(SPLIT);
            let (app_data, lib_data) = data.split_at_mut(SPLIT);
            let linked = executable::parse(&app[..size]).and_then(|image| {
                let win = Windows {
                    code: lib,
                    data: lib_data,
                    tls: unsafe { &mut (&mut *(&raw mut TLS.0))[4096..] },
                };
                registry.open(
                    unsafe { &mut *(&raw mut CACHE) },
                    win,
                    Some((&image, app_data)),
                    &[],
                    0,
                    fetch,
                )
            });
            if linked.is_none() {
                super::write(b"Cannot link shared library");
                return Some(126);
            }
            app[text_len..].fill(0);
        } else {
            buf[text_len..].fill(0);
        }
        unsafe { REGISTRY = available.then_some(registry) }
        assert!(publish(true));
        type Entry =
            unsafe extern "C" fn(*const u8, usize, *const Environment, request::BufferPort) -> i32;
        let entry: Entry = unsafe { core::mem::transmute(ENTRY) };
        let old_tp: usize;
        unsafe {
            core::arch::asm!("mrs {old}, tpidr_el0","msr tpidr_el0, {tp}",old=out(reg)old_tp,tp=in(reg)&raw const TLS);
        }
        let code = unsafe { entry(line.as_ptr(), line.len(), env, command_port) };
        unsafe {
            core::arch::asm!("msr tpidr_el0, {}",in(reg)old_tp);
            REGISTRY = None;
        }
        (code != -1).then_some(code)
    }
}
