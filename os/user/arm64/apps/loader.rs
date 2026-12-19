//! The console owns the staging window except while the server polls USB.
use super::executable::{self, Image, BLOCK, ENTRY, LIMIT, SPLIT};
use dcpu32_user::{self as os, console_requests as request, ffi::Environment};
const STAGING: usize = 0x42400000;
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
    let address = bytes.as_ptr() as usize;
    let offset = if address == STAGING {
        0
    } else {
        address.checked_sub(&raw const CACHE as usize).ok_or(os::EINVAL)?
    };
    request::verify_package(offset as u32, bytes.len() as u32)?;
    Ok(image)
}

// Server only. The caller stays blocked with its bank mapped until reply.
// No address supplied by the caller is ever dereferenced.
pub(super) fn verify_package(caller: u32, offset: u32, size: u32, reserved: u32) -> Result<(), u32> {
    let (offset, size) = (offset as usize, size as usize);
    let (base, limit) = if caller == 1 {
        (STAGING as *const u8, LIMIT)
    } else {
        ((&raw const CACHE).cast::<u8>(), CAP)
    };
    if reserved != 0 || size <= 4096 || size % BLOCK != 0 || size > limit
        || offset > limit - size || offset % 4096 != 0 || (caller == 1 && offset != 0)
    {
        return Err(os::EINVAL);
    }
    authenticate(unsafe { core::slice::from_raw_parts(base.add(offset), size) })
}

fn authenticate(bytes: &[u8]) -> Result<(), u32> {
    let (body, tag) = bytes.split_at(bytes.len() - 32);
    if !request::authentic(super::service_key(), body, tag) {
        return Err(os::EACCES);
    }
    Ok(())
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
#[link_section = ".process"]
static mut TLS: Thread = Thread([0; TLS_BYTES]);

pub(super) fn tls_address() -> usize {
    &raw const TLS as usize
}

#[link_section = ".process"]
static mut CACHE: [u8; CAP] = [0; CAP];
#[link_section = ".process"]
static mut REGISTRY: Option<Registry> = None;

// Each process has its own registry and TLS. During a callback only the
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
    pub fn gpu_zap(&mut self) -> Result<[u32; 3], u32> {
        let buf = self.buffer()?;
        let image = read(b"/data/bin/adrenofw", b"adrenofw", buf)?;
        let mdt = request::adreno_object(image.text, "a610_zap.mdt").ok_or(os::EINVAL)?;
        let zap = request::adreno_object(image.text, "a610_zap.b02").ok_or(os::EINVAL)?;
        // Fixed staging layout. Handle even an ELF with the objects reversed.
        let mut segment = [0; 2096];
        segment.copy_from_slice(&image.text[zap..zap + 2096]);
        buf.copy_within(mdt..mdt + 6860, 0);
        buf[8192..8192 + 2096].copy_from_slice(&segment);
        let [step, status, reply, ..] = board_call!(Zap);
        Ok([step, status, reply])
    }

    pub fn gpu_stage(&mut self) -> Result<bool, u32> {
        let buf = self.buffer()?;
        let image = read(b"/data/bin/adrenofw", b"adrenofw", buf)?;
        let offset = request::adreno_object(image.text, "a630_sqe.fw").ok_or(os::EINVAL)? + 4;
        buf.copy_within(offset..offset + 32260, 0);
        let ready = board_call!(Stage)[0];
        Ok(ready == 1)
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
            #[cfg(worker_probe)]
            if name == b"proctest" {
                // Split the signed fixture across the free space on either side
                // of the fixed console constants. Never move the DMA or FDT windows.
                const PACKAGE: &[u8] = include_bytes!(concat!(env!("ARM64_PAIR"), "/bin/proctest"));
                const SPLIT: usize = 100 * 1024;
                #[link_section = ".worker_fixture"]
                static HEAD: [u8; SPLIT] = *PACKAGE.split_at(SPLIT).0.first_chunk().unwrap();
                static TAIL: [u8; PACKAGE.len() - SPLIT] = *PACKAGE.split_at(SPLIT).1.first_chunk().unwrap();
                let bytes = buf.get_mut(..PACKAGE.len()).ok_or(os::EINVAL)?;
                bytes[..SPLIT].copy_from_slice(&HEAD);
                bytes[SPLIT..].copy_from_slice(&TAIL);
                return check(bytes);
            }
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
    #[cfg(scripted_keys)]
    pub fn install_probe(&mut self) {
        let buf = self.buffer().unwrap();
        let size = Self::load(buf, b"execprobe").unwrap().size;
        // Exercise the real service with malformed ranges and a bad tag.
        for (offset, len) in [(0, 0), (0, u32::MAX), (1, size as u32), (u32::MAX, size as u32)] {
            assert_eq!(request::verify_package(offset, len), Err(os::EINVAL));
        }
        buf[size - 1] ^= 1;
        assert_eq!(request::verify_package(0, size as u32), Err(os::EACCES));
        buf[size - 1] ^= 1;
        request::verify_package(0, size as u32).unwrap();
        let fd = os::open_mode(
            b"/tmp/execprobe",
            os::O_WRONLY | os::O_CREAT | os::O_EXCL,
            0o755,
        )
        .unwrap();
        for part in buf[..size].chunks(4096) {
            assert_eq!(request::write_block(fd, part), Ok(part.len()));
        }
        os::close(fd).unwrap();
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
        // PID 1 has no foreground child between commands. Reclaim exited
        // orphans without waiting for any jobs still running in the background.
        loop {
            match os::waitpid(-1, os::WNOHANG) {
                Ok((pid, _)) if pid > 0 => continue,
                Err(os::EINTR) => continue,
                _ => break,
            }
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
        let size = image.size;
        let child = match os::fork() {
            Ok(pid) => pid,
            Err(_) => return Some(126),
        };
        if child != 0 {
            return match os::waitpid(child, 0) {
                Ok((_, s)) if s & 127 != 0 => Some(128 + (s & 127)),
                Ok((_, s)) if s >> 8 == 255 => None,
                Ok((_, s)) => Some(s >> 8),
                Err(_) => Some(126),
            };
        }
        let mut argv = [0u8; dcpu32_programs::tablet::COMMAND_BYTES + 1];
        let mut len = 0;
        for arg in line
            .split(u8::is_ascii_whitespace)
            .filter(|a| !a.is_empty())
        {
            if len + arg.len() >= argv.len() {
                break;
            }
            argv[len..len + arg.len()].copy_from_slice(arg);
            len += arg.len() + 1;
        }
        unsafe {
            core::arch::asm!("svc #10",in("x0")argv.as_ptr(),in("x1")len);
        }
        os::exit(Self::enter(buf, size, line, env))
    }
    fn enter(buf: &mut [u8], size: usize, line: &[u8], env: &Environment) -> i32 {
        let image = executable::parse(&buf[..size]).unwrap();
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
                return 126;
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
            core::arch::asm!("mrs {old}, tpidr_el0","msr tpidr_el0, {tp}",old=out(reg)old_tp,tp=in(reg)tls_address());
        }
        let code = unsafe { entry(line.as_ptr(), line.len(), env, command_port) };
        unsafe {
            core::arch::asm!("msr tpidr_el0, {}",in(reg)old_tp);
            REGISTRY = None;
        }
        code
    }
}

use executable::layout::{ARGS, EXEC};
pub fn stage_exec(
    size: usize,
    load: &mut dyn FnMut(&mut [u8]) -> Result<(), u32>,
) -> Result<(), u32> {
    if size > LIMIT || os::console_requests::current_caller() == 1 {
        return Err(os::ENOEXEC);
    }
    load(unsafe { core::slice::from_raw_parts_mut(EXEC as *mut u8, size) })
}

pub fn prepare_exec(pid: u32, image: &[u8], args: &[u8]) -> Result<(), u32> {
    // Already serving exec. Do not send an IPC request to ourselves.
    let parsed = executable::parse(image).ok_or(os::ENOEXEC)?;
    authenticate(image)?;
    if !executable::valid_name(parsed.name) || image.as_ptr() as usize != EXEC {
        return Err(os::ENOEXEC);
    }
    let block =
        unsafe { core::slice::from_raw_parts_mut(ARGS as *mut u8, request::EXEC_BYTES + 8) };
    block[..args.len()].copy_from_slice(args);
    block[request::EXEC_BYTES..].copy_from_slice(&args.len().to_le_bytes());
    request::exec_caller(pid, image, &block[..args.len()])
}

#[no_mangle]
unsafe extern "C" fn exec_main(size: usize) -> ! {
    let n = unsafe { core::ptr::read_unaligned((ARGS + request::EXEC_BYTES) as *const usize) };
    let args = unsafe { core::slice::from_raw_parts(ARGS as *const u8, n) };
    let buf = unsafe { core::slice::from_raw_parts_mut(STAGING as *mut u8, LIMIT) };
    unsafe {
        core::ptr::copy_nonoverlapping(EXEC as *const u8, buf.as_mut_ptr(), size);
    }
    // A leading NUL distinguishes counted exec vectors from a console line.
    let mut encoded = [0u8; request::EXEC_BYTES + 1];
    encoded[1..=n].copy_from_slice(args);
    os::exit(Loader::enter(
        buf,
        size,
        &encoded[..=n],
        &Environment::default(),
    ))
}
