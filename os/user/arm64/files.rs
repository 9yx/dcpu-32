//! PID 1 uses the POSIX message ABI. PID 2 hosts the boot 9P endpoint.
use super::{ipc, request, write};
use dcpu32_user::{
    archive::NoDisk,
    dirent::DirEntry,
    ninep::{ArchiveMount, BootExports, Session},
    server::Server,
    Message, EINVAL, EIO, ENOENT, ENOSPC, ENOSYS, O_CREAT, O_DIRECTORY, O_RDONLY, O_TRUNC,
    O_WRONLY, TMPFS_BYTES,
};

const SIZE: usize = core::mem::size_of::<DirEntry>();
static mut STORAGE: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
static mut SESSION: Session<BootExports<'static, NoDisk>> = Session::with_capacity(
    BootExports::new(NoDisk, unsafe { &mut *(&raw mut STORAGE) }),
    1024,
    BootExports::<NoDisk>::FID_CAPACITY,
);
static mut FRAME: [u8; 1024] = [0; 1024];
static mut ROOT: ArchiveMount =
    ArchiveMount::new(unsafe { &mut *(&raw mut FRAME) }, exchange).with_tmpfs();
static mut SCRATCH: [u8; SIZE] = [0; SIZE];
static mut ENTRY: DirEntry = DirEntry::EMPTY;

fn exchange(frame: &mut [u8], n: usize) -> Result<usize, u32> {
    let mut reply = [0; 1024];
    // Single synchronous caller in the trusted terminal service.
    let session = unsafe { &mut *(&raw mut SESSION) };
    let len = session.handle(&frame[..n], &mut reply).map_err(|_| EIO)?;
    frame[..len].copy_from_slice(&reply[..len]);
    Ok(len)
}

fn copy_entry(pid: u32, data: &[u8]) -> Result<(), u32> {
    if pid != 1 || data.len() != SIZE {
        return Err(EINVAL);
    }
    // Both trusted tasks share the address space. The caller is blocked
    // until the reply and never supplies a destination pointer.
    unsafe {
        core::ptr::copy_nonoverlapping(data.as_ptr(), (&raw mut ENTRY).cast(), SIZE);
    }
    Ok(())
}

pub static mut SERVER: Server =
    Server::with_process_ops(NoDisk, |_, _| Err(ENOSYS), |_, _, _| Err(ENOSYS), unsafe {
        &mut *(&raw mut SCRATCH)
    })
    .with_archive(unsafe { &mut *(&raw mut ROOT) })
    .with_buffer_copy(copy_entry)
    .with_input_copy(request::copy_input)
    .with_borrow_shared(request::borrow);

// Only PID 1 can call this service. The kernel supplies the peer, checked
// in posix_main before dispatch. Never take the process id from a 9P packet.
pub fn devices(frame: &mut [u8], n: usize) -> Result<usize, u32> {
    use dcpu32_user::{ninep::StandardDevices, SharedRam};
    static mut DEV: Session<StandardDevices> =
        Session::new(StandardDevices::EMPTY.with_sysmem(SharedRam::allocate), 512)
            .with_local_page_grants();
    let mut reply = [0; 512];
    let len = unsafe { (&mut *(&raw mut DEV)).handle_for_process(&frame[..n], &mut reply, 1) }
        .map_err(|_| EIO)?;
    frame[..len].copy_from_slice(&reply[..len]);
    Ok(len)
}

pub fn call(msg: Message) -> Result<Message, u32> {
    let (_, reply) = ipc(1, 2, msg);
    if reply[0] == 0 {
        Ok(reply)
    } else {
        Err(reply[0])
    }
}

fn path(name: &[u8], flags: Option<u32>) -> Result<u32, u32> {
    let mut buf = [0; 25];
    buf[..5].copy_from_slice(b"/tmp/");
    let len = if flags == Some(O_DIRECTORY) {
        4
    } else {
        let name = name.strip_prefix(b"/tmp/").unwrap_or(name);
        if name.is_empty()
            || name.len() > 20
            || matches!(name, b"." | b"..")
            || name.iter().any(|b| matches!(b, b'/' | b' '))
        {
            return Err(EINVAL);
        }
        buf[5..5 + name.len()].copy_from_slice(name);
        5 + name.len()
    };
    request::path(&buf[..len], flags, call)
}

fn opened(name: &[u8], flags: u32, action: impl FnOnce(u32) -> Result<(), u32>) -> Result<(), u32> {
    let fd = path(name, Some(flags))?;
    let result = action(fd);
    result.and(call(request::close(fd)).map(|_| ()))
}

pub fn visit(mut item: impl FnMut(&[u8])) -> Result<(), u32> {
    opened(b"", O_DIRECTORY, |fd| {
        while call(request::entry(fd))?[1] != 0 {
            let entry = unsafe { ENTRY };
            let name = entry.name();
            if matches!(name, b"." | b"..") {
                continue;
            }
            item(name);
        }
        Ok(())
    })
}

pub fn read(name: &[u8], mut emit: impl FnMut(&[u8])) -> Result<(), u32> {
    opened(name, O_RDONLY, |fd| loop {
        let [_, n, a, b] = call(request::read_fd(fd))?;
        let n = request::read_count(n)?;
        if n == 0 {
            return Ok(());
        }
        emit(&(u64::from(a) | u64::from(b) << 32).to_le_bytes()[..n]);
    })
}

pub fn execute(command: &[u8], mut emit: impl FnMut(&[u8])) -> Result<(), u32> {
    if command == b"ls" || command == b"ls /tmp" {
        let mut first = true;
        visit(|name| {
            if !first {
                emit(b"\n");
            }
            emit(name);
            first = false;
        })?;
        if first {
            emit(b"(empty)");
        }
        return Ok(());
    }
    if let Some(args) = command.strip_prefix(b"put ") {
        let split = args.iter().position(|&b| b == b' ').ok_or(EINVAL)?;
        opened(&args[..split], O_CREAT | O_TRUNC | O_WRONLY, |fd| {
            for part in args[split + 1..].chunks(8) {
                if call(request::write_fd(fd, part))?[1] as usize != part.len() {
                    return Err(EIO);
                }
            }
            Ok(())
        })?;
    } else if let Some(name) = command.strip_prefix(b"cat ") {
        return read(name, emit);
    } else if let Some(name) = command.strip_prefix(b"rm ") {
        path(name, None)?;
    } else {
        emit(b"unknown command");
        return Ok(());
    }
    emit(b"OK");
    Ok(())
}

pub fn run(command: &[u8]) {
    if let Err(code) = execute(command, write) {
        write(match code {
            ENOENT => b"no such file",
            EINVAL => b"invalid name or args",
            ENOSPC => b"tmp full",
            _ => b"file error",
        });
    }
}
