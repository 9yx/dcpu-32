//! PID 1 uses the POSIX message ABI. PID 2 hosts the boot 9P endpoint.
use super::{request, write};
use dcpu32_user::{
    archive::NoDisk,
    dirent::DirEntry,
    ninep::{ArchiveMount, BootExports, Session},
    server::Server,
    EINVAL, EIO, ENOENT, ENOSPC, ENOSYS, O_CREAT, O_DIRECTORY, O_RDONLY, O_TRUNC, O_WRONLY,
    TMPFS_BYTES,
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

fn exchange(frame: &mut [u8], n: usize) -> Result<usize, u32> {
    let mut reply = [0; 1024];
    // Single synchronous caller in the trusted terminal service.
    let session = unsafe { &mut *(&raw mut SESSION) };
    let len = session.handle(&frame[..n], &mut reply).map_err(|_| EIO)?;
    frame[..len].copy_from_slice(&reply[..len]);
    Ok(len)
}

pub static mut SERVER: Server =
    Server::with_process_ops(NoDisk, |_, _| Err(ENOSYS), |_, _, _| Err(ENOSYS), unsafe {
        &mut *(&raw mut SCRATCH)
    })
    .with_archive(unsafe { &mut *(&raw mut ROOT) })
    .with_buffer_copy(request::copy_output)
    .with_input_copy(request::copy_input)
    // Only volatile Sysmem pages are mapped. There are no dirty file-backed
    // leases on this machine. The server still syncs the 9P storage endpoint.
    .with_active_write_times(|_| Ok(0))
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

fn path(name: &[u8], flags: Option<u32>) -> Result<i32, u32> {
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
    match flags {
        Some(flags) => dcpu32_user::open_mode(&buf[..len], flags, 0o600),
        None => dcpu32_user::unlink(&buf[..len]).map(|_| 0),
    }
}

fn opened(name: &[u8], flags: u32, action: impl FnOnce(i32) -> Result<(), u32>) -> Result<(), u32> {
    let fd = path(name, Some(flags))?;
    let result = action(fd);
    result.and(dcpu32_user::close(fd))
}

pub fn visit(mut item: impl FnMut(&[u8])) -> Result<(), u32> {
    opened(b"", O_DIRECTORY, |fd| {
        let mut entry = DirEntry::EMPTY;
        while dcpu32_user::read_dir(fd, core::slice::from_mut(&mut entry), 0)? != 0 {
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
        let mut bytes = [0; 64];
        let n = dcpu32_user::read(fd, &mut bytes)?;
        if n == 0 {
            return Ok(());
        }
        emit(&bytes[..n]);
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
            let bytes = &args[split + 1..];
            if dcpu32_user::write(fd, bytes)? != bytes.len() {
                return Err(EIO);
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
