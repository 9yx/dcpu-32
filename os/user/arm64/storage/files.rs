//! PID 1 uses the POSIX message ABI. PID 2 hosts the boot 9P endpoint.
use super::{request, write};
use dcpu32_user::{
    archive::NoDisk,
    dirent::DirEntry,
    ninep::{ArchiveMount, BootExports, Session},
    server::Server,
    EINVAL, EIO, ENOENT, ENOSPC, O_CREAT, O_DIRECTORY, O_RDONLY, O_TRUNC, O_WRONLY,
    TMPFS_BYTES,
};

const SIZE: usize = 4096;
const _: () = assert!(core::mem::size_of::<DirEntry>() <= SIZE);
// One full UFS sector plus 9P framing per transfer.
const FRAME_BYTES: usize = SIZE + 128;
static mut STORAGE: [u8; TMPFS_BYTES] = [0; TMPFS_BYTES];
type RamSession = Session<BootExports<'static, NoDisk>>;
#[cfg(all(tablet_storage, not(provision)))]
use dcpu32_user::{
    block::BlockDevice,
    exfat::{Filesystem, UpcaseTable},
    ninep::{BootTrees, ExfatExport, ExfatNodes, PlacedTree},
};

#[cfg(all(tablet_storage, not(provision)))]
type Storage = PlacedTree<'static, ExfatExport<'static, super::ufs::Data>>;

enum Root {
    Ram(RamSession),
    #[cfg(all(tablet_storage, not(provision)))]
    Disk(Session<BootTrees<'static, Storage>>),
}

#[cfg(all(tablet_storage, not(provision)))]
fn mount() -> Result<Storage, u32> {
    static mut UPCASE: UpcaseTable = [0; 65536];
    static mut NODES: ExfatNodes = ExfatNodes::new();
    let disk = super::ufs::userdata()?;
    let count = disk.capacity();
    // 9P truncation uses TimeUpdate::Now. The exFAT codec bounds RTC
    // values to the on-disk timestamp range, even before the clock is set.
    let fs = Filesystem::mount(disk, 0, count, unsafe { &mut *(&raw mut UPCASE) })?
        .with_clock(super::realtime);
    let geometry = fs.geometry();
    if geometry.serial != super::ufs::SERIAL || geometry.from_backup || geometry.sector_shift != 12
    {
        return Err(EINVAL);
    }
    PlacedTree::new(
        ExfatExport::new(fs, unsafe { &mut *(&raw mut NODES) }),
        b"/data",
    )
}

fn root() -> Root {
    // Only the first request can claim the backing buffers.
    let ram = unsafe { &mut *(&raw mut STORAGE) };
    #[cfg(all(tablet_storage, not(provision)))]
    if let Ok(storage) = mount() {
        return Root::Disk(Session::with_capacity(
            BootTrees::with_root(storage, ram),
            FRAME_BYTES as u32,
            BootTrees::<Storage>::FID_CAPACITY,
        ));
    }
    Root::Ram(Session::with_capacity(
        BootExports::new(NoDisk, ram),
        FRAME_BYTES as u32,
        BootExports::<NoDisk>::FID_CAPACITY,
    ))
}

static mut SESSION: Option<Root> = None;
static mut FRAME: [u8; FRAME_BYTES] = [0; FRAME_BYTES];
static mut ROOT: ArchiveMount =
    ArchiveMount::new(unsafe { &mut *(&raw mut FRAME) }, exchange).with_tmpfs();
static mut SCRATCH: [u8; SIZE] = [0; SIZE];

fn exchange(frame: &mut [u8], n: usize) -> Result<usize, u32> {
    let mut reply = [0; FRAME_BYTES];
    // Single synchronous caller in the trusted terminal service.
    let session = unsafe { &mut *(&raw mut SESSION) };
    let len = match session.get_or_insert_with(root) {
        Root::Ram(s) => s.handle(&frame[..n], &mut reply),
        #[cfg(all(tablet_storage, not(provision)))]
        Root::Disk(s) => s.handle(&frame[..n], &mut reply),
    }
    .map_err(|_| EIO)?;
    frame[..len].copy_from_slice(&reply[..len]);
    Ok(len)
}

pub static mut SERVER: Server = {
    let scratch = unsafe { &mut *(&raw mut SCRATCH) };
    #[cfg(guest_std_probe)]
    let server = Server::with_process_ops(
        NoDisk, |_, _| Err(dcpu32_user::ENOSYS), |_, _, _| Err(dcpu32_user::ENOSYS), scratch,
    );
    #[cfg(not(guest_std_probe))]
    let server = Server::with_process_ops(NoDisk, request::fork_caller, super::loader::prepare_exec, scratch)
        .with_exec_staging(super::loader::stage_exec)
        .with_clock(super::realtime);
    server
}
    .with_archive(unsafe { &mut *(&raw mut ROOT) })
    .with_buffer_copy(request::copy_output)
    .with_input_copy(request::copy_input)
    .with_poll_clock(dcpu32_user::time::monotonic_micros)
    .with_deferred_cpu_client(request::select_deferred)
    // Only volatile Sysmem pages are mapped. There are no dirty file-backed
    // leases on this machine. The server still syncs the 9P storage endpoint.
    .with_active_write_times(|_| Ok(0))
    .with_borrow_shared(request::borrow);

// The kernel supplies the peer to posix_main. Never take the process id from a 9P packet.
pub fn devices(frame: &mut [u8], n: usize) -> Result<usize, u32> {
    use dcpu32_user::{ninep::StandardDevices, SharedRam};
    static mut DEV: Session<StandardDevices> =
        Session::new(StandardDevices::EMPTY.with_pm_settings().with_sysmem(SharedRam::allocate), 512)
            .with_local_page_grants();
    let mut reply = [0; 512];
    let len = unsafe { (&mut *(&raw mut DEV)).handle_for_process(&frame[..n], &mut reply, 1) }
        .map_err(|_| EIO)?;
    frame[..len].copy_from_slice(&reply[..len]);
    Ok(len)
}

fn path(name: &[u8], flags: Option<u32>) -> Result<i32, u32> {
    let mut buf = [0; 26];
    let dir = flags == Some(O_DIRECTORY);
    let prefix: &[u8] = if name.starts_with(b"/data/") || (dir && name == b"/data") {
        b"/data/"
    } else {
        b"/tmp/"
    };
    buf[..prefix.len()].copy_from_slice(prefix);
    let len = if dir {
        prefix.len() - 1
    } else {
        let name = name.strip_prefix(prefix).unwrap_or(name);
        if name.is_empty()
            || name.len() > 20
            || matches!(name, b"." | b"..")
            || name.iter().any(|b| matches!(b, b'/' | b' '))
        {
            return Err(EINVAL);
        }
        let end = prefix.len() + name.len();
        buf[prefix.len()..end].copy_from_slice(name);
        end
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

pub fn list(path: &[u8], mut item: impl FnMut(&[u8])) -> Result<(), u32> {
    opened(path, O_DIRECTORY, |fd| {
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

pub fn preview(name: &[u8], out: &mut [u8]) -> Result<usize, u32> {
    let mut size = 0;
    opened(name, O_RDONLY, |fd| {
        size = dcpu32_user::read(fd, out)?;
        Ok(())
    })?;
    Ok(size)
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
    if matches!(command, b"ls" | b"ls /tmp" | b"ls /data") {
        let mut first = true;
        list(command.strip_prefix(b"ls ").unwrap_or(b"/tmp"), |name| {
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
            ENOSPC => b"volume full",
            _ => b"file error",
        });
    }
}
