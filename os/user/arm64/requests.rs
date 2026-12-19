//! Register IPC and bounded per-process staging for the tablet.
pub(crate) use crate::posix_ipc::invoke;
pub use dcpu32_os_abi::{EVENT_DEADLINE, EVENT_REALTIME_DEADLINE, EVENT_THREAD_EXIT, signal::EVENT_INTERRUPT};

pub fn cancel_deferred(caller: u32) -> bool {
    invoke(dcpu32_os_abi::signal::CANCEL_DEFERRED, caller, [0; 4]).status == 0
}

pub fn defer(caller: u32) -> bool {
    let ok = invoke(dcpu32_os_abi::DEFER_REPLY, caller, [0; 4]).status == 0;
    if ok { unsafe { CALLER = 0; } }
    ok
}
pub(crate) use crate::posix_ipc::{call, call_words};
use crate::{
    protocol::{Message, READ},
};
pub const READ_KEY: Message = [READ | 8 << 16, 0, 0, 0];

// Board-local request, handled before decoding ordinary POSIX operations.
pub const VERIFY_PACKAGE: u32 = 0x1fff;
pub fn verify_package(offset: u32, size: u32) -> Result<(), u32> {
    call_words([VERIFY_PACKAGE, offset, size, 0]).map(|_| ())
}

pub fn no_echo() -> Result<(), u32> {
    use crate::termios::{Termios, ECHO, TCSANOW};
    let mut term = Termios::INITIAL;
    term.c_lflag &= !ECHO;
    crate::tcsetattr(0, TCSANOW, &term)
}

pub fn ipc(op: u32, peer: u32, words: Message) -> (u32, Message) {
    let reply = crate::posix_ipc::invoke(op, peer, words);
    assert_eq!(reply.status, 0);
    if op == 3 { unsafe { CALLER = 0; } }
    (reply.endpoint, reply.words)
}

/// Truncated HMAC for a single USB console challenge.
pub fn proof(key: &[u8; 32], challenge: &[u8; 16]) -> [u8; 16] {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
    mac.update(b"DC32-USB-v2");
    mac.update(challenge);
    mac.finalize().into_bytes()[..16].try_into().unwrap()
}

use crate::{sysmem, EINVAL, EIO, O_RDWR};
use dcpu32_os_abi::vm::{SharedMapRequest, SharedMapping, PROT_READ, PROT_WRITE};

// The kernel selects the synchronous caller’s pages. The server sees a bounded copy,
// never the caller's address. Discard old lengths before every request.
use dcpu32_os_abi::IO_BUFFER_MAX;
#[link_section = ".process"]
static mut INPUT: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
#[link_section = ".process"]
static mut OUTPUT: [u8; IO_BUFFER_MAX] = [0; IO_BUFFER_MAX];
#[link_section = ".process"]
static mut INPUT_LEN: usize = 0;
#[link_section = ".process"]
static mut OUTPUT_LEN: usize = 0;

pub fn copy_input(pid: u32, dst: &mut [u8]) -> Result<(), u32> {
    if pid != unsafe { CALLER } || dst.len() > unsafe { INPUT_LEN } {
        return Err(EINVAL);
    }
    unsafe { dst.copy_from_slice(&(&*(&raw const INPUT))[..dst.len()]) };
    Ok(())
}

pub fn copy_output(pid: u32, src: &[u8]) -> Result<(), u32> {
    if pid == 0 || src.len() > IO_BUFFER_MAX {
        return Err(EINVAL);
    }
    // A deferred epoll or buffered read only selects a client once data is
    // ready. Never copy or consume an event if the scheduler denies ownership.
    match unsafe { CALLER } {
        0 if !select_deferred(pid) => return Err(crate::EAGAIN),
        0 => (),
        active if active != pid => return Err(EINVAL),
        _ => (),
    }
    unsafe {
        (&mut *(&raw mut OUTPUT))[..src.len()].copy_from_slice(src);
        OUTPUT_LEN = src.len();
    }
    Ok(())
}

static mut CALLER: u32 = 0;
pub fn current_caller() -> u32 {
    unsafe { CALLER }
}
/// The endpoint owns the staging pages. The process owns POSIX resources.
pub fn receive() -> (u32, u32, Message) {
    receive_until(None, false, None)
}

pub fn receive_until(
    deadline: Option<u64>, deadline_first: bool, realtime: Option<u64>,
) -> (u32, u32, Message) {
    let (endpoint, args) = crate::posix_ipc::receive_deadlines(0, deadline, deadline_first, realtime);
    let reply = invoke(dcpu32_os_abi::process::RECEIVE_PROCESS_EVENT, endpoint, args);
    assert!(reply.status >= 0);
    unsafe { CALLER = reply.endpoint; }
    (reply.endpoint, reply.status as u32, reply.words)
}
pub fn select_deferred(caller: u32) -> bool {
    use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU};
    let reply = invoke(SCHEDULING_INFO, SCHED_DEFERRED_CPU, [caller, 0, 0, 0]);
    if reply.status != 0 || reply.words[0] != 1 {
        return false;
    }
    unsafe { CALLER = caller; }
    true
}

pub fn fork_caller(caller: u32, launch: Message) -> Result<u32, u32> {
    if launch != [0; 4] {
        return Err(EINVAL);
    }
    let r = crate::posix_ipc::invoke(dcpu32_os_abi::FORK_CALLER, caller, launch);
    if r.status == 0 {
        Ok(r.words[0])
    } else {
        Err(r.words[0])
    }
}
pub const EXEC_BYTES: usize = dcpu32_os_abi::EXEC_ARG_MAX;
pub fn exec_caller(caller: u32, image: &[u8], args: &[u8]) -> Result<(), u32> {
    if caller == 1 {
        return Err(crate::EPERM);
    }
    let r = crate::posix_ipc::invoke(
        dcpu32_os_abi::EXEC_CALLER,
        caller,
        [
            image.as_ptr() as u32,
            image.len() as u32,
            args.as_ptr() as u32,
            args.len() as u32,
        ],
    );
    if r.status == 0 {
        Ok(())
    } else {
        Err(r.words[0])
    }
}
#[path = "../src/process_calls.rs"]
mod process_calls;
pub use process_calls::*;

pub fn fork() -> Result<i32, u32> {
    crate::posix_ipc::call([crate::protocol::FORK, 0, 0, 0]).map(|pid| pid as i32)
}
pub fn waitpid(pid: i32, options: u32) -> Result<(i32, i32), u32> {
    let r = crate::posix_ipc::invoke(dcpu32_os_abi::WAITPID, pid as u32, [options, 0, 0, 0]);
    if r.status == 0 {
        Ok((r.words[0] as i32, r.words[1] as i32))
    } else {
        Err(r.words[0])
    }
}
pub fn exit(status: i32) -> ! {
    crate::posix_ipc::invoke(0, status as u32, [0; 4]);
    loop {
        core::hint::spin_loop()
    }
}

// Separately linked applications use the loader's staging buffers.
// The port is installed only in the application's copy of this module.
pub type BufferPort = unsafe extern "C" fn(u32, u32, *const u8, usize, *mut u8, usize) -> i32;
// The console linker places its unused, null callback in read-only memory.
// Apps keep their own writable callback in .data.
#[link_section = ".data.app_port"]
static mut PORT: Option<BufferPort> = None;

pub unsafe fn use_port(port: BufferPort) {
    unsafe { PORT = Some(port) }
}

pub unsafe extern "C" fn local_port(
    op: u32,
    arg: u32,
    src: *const u8,
    n: usize,
    dst: *mut u8,
    m: usize,
) -> i32 {
    let input = unsafe { core::slice::from_raw_parts(src, n) };
    let output = unsafe { core::slice::from_raw_parts_mut(dst, m) };
    match transfer(op, arg, input, output) {
        Ok(n) => n as i32,
        Err(e) => -(e as i32),
    }
}

pub fn read_block(fd: i32, bytes: &mut [u8]) -> Result<usize, u32> {
    transfer(crate::protocol::READ_BUFFER, fd as u32, &[], bytes)
}
pub fn write_block(fd: i32, bytes: &[u8]) -> Result<usize, u32> {
    transfer(
        crate::protocol::WRITE_FILE_BUFFER,
        fd as u32,
        bytes,
        &mut [],
    )
}
// Locate pinned ZUI15 objects only inside the authenticated RX segment.
pub fn adreno_object(text: &[u8], name: &str) -> Option<usize> {
    use sha2::{Digest, Sha256};
    let (marker, size): (&[u8], usize) = match name {
        "a630_sqe.fw" => (&[0,0,0,0,0x97,0xe1,0x6e,1], 32264),
        "a610_zap.mdt" => (b"\x7fELF\x01\x01\x01", 6860),
        "a610_zap.b02" => (&[0x20,0xf0,0x6f,1,0x0c,2,0x0f,0x88], 2096),
        _ => return None,
    };
    let hash = include_str!("../../arch/arm64/adreno.sha256").lines()
        .filter_map(|s| s.split_once("  ")).find(|&(_, file)| file == name)?.0;
    let mut digest = [0; 32];
    for (i, byte) in digest.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hash.get(i*2..i*2+2)?, 16).ok()?;
    }
    text.windows(marker.len()).enumerate().find_map(|(i, bytes)| {
        if bytes != marker { return None; }
        let object = text.get(i..i + size)?;
        (Sha256::digest(object)[..] == digest).then_some(i)
    })
}

pub fn authentic(key: &[u8; 32], image: &[u8], tag: &[u8]) -> bool {
    use hmac::{Hmac, Mac};
    let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key).unwrap();
    mac.update(b"DC32-ARM64-ELF-v1");
    mac.update(image);
    mac.verify_slice(tag).is_ok()
}

pub(crate) fn transfer(op: u32, arg: u32, input: &[u8], output: &mut [u8]) -> Result<usize, u32> {
    if let Some(port) = unsafe { PORT } {
        let n = unsafe {
            port(
                op,
                arg,
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
            )
        };
        return if n < 0 {
            Err(n.unsigned_abs())
        } else {
            Ok(n as usize)
        };
    }
    let len = input.len().max(output.len());
    if len > IO_BUFFER_MAX {
        return Err(EINVAL);
    }
    unsafe {
        (&mut *(&raw mut INPUT))[..input.len()].copy_from_slice(input);
        INPUT_LEN = input.len();
        OUTPUT_LEN = 0;
    }
    let reply = call_words([op, arg, 0, len as u32]);
    unsafe { INPUT_LEN = 0 };
    let count = reply?[1] as usize;
    let copied = unsafe { OUTPUT_LEN };
    // Stat replies use status zero and copy a full record. Stream replies
    // report their byte count, including zero at end of directory.
    use crate::protocol::{FSTAT, FSTATAT_FETCH, FSTATVFS, STATVFS_FETCH, STAT_FETCH};
    let expected = if output.is_empty() {
        0
    } else if op == (crate::protocol::POLL | crate::protocol::POLL_EPOLL) {
        count.checked_mul(12).ok_or(EIO)?
    } else if op == crate::protocol::POLL {
        // The reply counts ready descriptors. All descriptors receive revents.
        let entries = input.len().checked_sub(crate::poll::HEADER).ok_or(EIO)? / crate::poll::ENTRY;
        if count > entries { return Err(EIO); }
        (entries * 2).max(1)
    } else if op == crate::protocol::GETGROUPS {
        count.checked_mul(4).ok_or(EIO)?
    } else if matches!(
        op & 0xffff,
        STAT_FETCH | FSTAT | FSTATAT_FETCH | STATVFS_FETCH | FSTATVFS
    ) {
        output.len()
    } else {
        count
    };
    if copied != expected || copied > output.len() {
        return Err(EIO);
    }
    unsafe { output[..copied].copy_from_slice(&(&*(&raw const OUTPUT))[..copied]) };
    Ok(count)
}

pub(crate) fn call_read_buffer(op: u32, arg: u32, bytes: &[u8]) -> Result<usize, u32> {
    transfer(op, arg, bytes, &mut [])
}

// The shared client supplies an initialized, writable slice for each operation.
pub(crate) unsafe fn call_buffer(op: u32, fd: i32, buf: *mut u8, len: usize) -> Result<usize, u32> {
    let output = unsafe { core::slice::from_raw_parts_mut(buf, len) };
    transfer(op, fd as u32, &[], output)
}

pub(crate) fn call_exchange_buffer(op: u32, frame: &mut [u8], size: usize) -> Result<usize, u32> {
    let mut input = [0; crate::PATH_MAX];
    if size > frame.len() || size > input.len() {
        return Err(EINVAL);
    }
    input[..size].copy_from_slice(&frame[..size]);
    transfer(op, size as u32, &input[..size], frame)
}

pub fn borrow(pid: u32, owner: u32, m: SharedMapping, writable: bool) -> Result<u32, u32> {
    // The tablet currently has a shared identity map. Only return the entire
    // writable grant from our own /dev server, never a requested address.
    if pid != 1
        || owner != 2
        || !writable
        || m.staging == 0
        || m.staging % 4096 != 0
        || m.bytes == 0
        || m.bytes % 4096 != 0
        || m.staging.checked_add(m.bytes).is_none()
        || m.request != mapping(m.bytes)
    {
        return Err(EINVAL);
    }
    Ok(m.staging)
}

fn mapping(length: u32) -> SharedMapRequest {
    SharedMapRequest {
        address: 0,
        length,
        protection: PROT_READ | PROT_WRITE,
        flags: 0,
        offset: 0,
    }
}

/// One boot-lifetime mapping. The POSIX mapping lease pins the pages after close.
pub fn panel_buffer(constraints: sysmem::Constraints) -> Result<(u32, sysmem::Layout), u32> {
    let control = crate::open(sysmem::CONTROL, O_RDWR)?;
    let result = (|| {
        let create = sysmem::create_request(constraints, 0);
        if call_read_buffer(crate::protocol::WRITE_FILE_BUFFER, control as u32, &create)?
            != create.len()
        {
            return Err(EIO);
        }
        let mut info = [0; sysmem::INFO_BYTES];
        let mut at = 0;
        while at < info.len() {
            let n = crate::read(control, &mut info[at..])?;
            if n == 0 {
                return Err(EIO);
            }
            at += n;
        }
        let (id, layout) = sysmem::decode_info(&info, 0)?;
        if layout != constraints.negotiate(constraints)? {
            return Err(EIO);
        }
        let mut name = [0; sysmem::BUFFERS.len() + 11];
        let start = sysmem::buffer_path(id, &mut name);
        let fd = crate::open(&name[start..], O_RDWR)?;
        let bytes = mapping(layout.bytes).to_bytes();
        let mapped = call_read_buffer(crate::protocol::MAP_SHARED_FILE, fd as u32, &bytes);
        let _ = crate::close(fd);
        Ok((mapped? as u32, layout))
    })();
    let _ = crate::close(control);
    result
}

// Private calls on the console's userspace port. Never sent to the POSIX server.
pub const DL_OPEN: u32 = 0xffff_ff01;
pub const DL_SYM: u32 = 0xffff_ff02;
pub const DL_CLOSE: u32 = 0xffff_ff03;
