//! User-space consumer of completed IBM_Q_STD jobs.
#![no_std]
#![no_main]

extern crate alloc;

use alloc::{boxed::Box, vec, vec::Vec};
use dcpu32_gpi::{
    device::{DeviceOpen, NativeDc, NativeDevice, GPIA_ASSOC, IBM4201_PAGE_BYTES,
        IBM4201_PAGE_PELS, OD_QUEUED, PU_PELS},
    logical_font::FontCatalog,
    path::ClipPath,
    Point,
};
#[cfg(target_arch = "aarch64")]
#[path = "gpi-spooler/tablet.rs"]
mod tablet;
#[cfg(target_arch = "aarch64")]
use tablet::{write_lpt1, PosixPrinterQueue};
#[cfg(target_arch = "dcpu32")]
use dcpu32_programs::{
    gpi_files::visit_public_fonts,
    gpi_printer::{write_lpt1, PosixPrinterQueue},
    io::input,
};
use dcpu32_programs::{
    gpi_input::{load_metafile, FileError},
    io::diagnostic,
    startup::Startup,
};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{ninep::GPI_FONT_CATALOG_PATH, read, select::{select, Timeval}, ENOMEM};
use dcpu32_user::{
    chdir, close, link, lstat, open, read_dir, rename, unlink,
    dirent::{DirEntry, DT_FORCE_TYPE, DT_REG},
    stat::{S_IFMT, S_IFREG},
    temporary::mkstemp,
    EBUSY, EINTR, EINVAL, ENOENT, O_DIRECTORY, O_RDONLY,
};

dcpu32_programs::entry!(run; allocator);

const NAME: &[u8] = b"gpi-spooler";

fn run(start: &Startup<'_>) -> i32 {
    let mut args = start.operands();
    let (directory, once, desktop) = match (args.next(), args.next(), args.next()) {
        (Some(b"--once"), Some(directory), None) => (directory, true, false),
        (Some(b"--desktop-once"), Some(directory), None) => (directory, true, true),
        (Some(directory), None, None) if !directory.starts_with(b"-") => (directory, false, false),
        _ => {
            diagnostic(NAME, b"", b"usage: gpi-spooler [--once | --desktop-once] queue-directory");
            return 2;
        }
    };
    match chdir(directory).and_then(|()| process_queue(once, desktop)) {
        Ok(failed) => i32::from(failed),
        Err(_) => {
            diagnostic(NAME, directory, b"cannot service print queue");
            1
        }
    }
}

fn process_queue(once: bool, desktop: bool) -> Result<bool, u32> {
    let mut pels = vec![0; IBM4201_PAGE_PELS];
    let mut encoded = vec![0; IBM4201_PAGE_BYTES];
    let mut failed = false;
    loop {
        let Some(job) = next_job()? else {
            if once {
                return Ok(failed);
            }
            wait_for_queue()?;
            continue;
        };
        let snapshot = read_font_snapshot();
        if matches!(snapshot, Err(FileError::Posix(EBUSY))) {
            if once {
                return Err(EBUSY);
            }
            wait_for_queue()?;
            continue;
        }
        let name = job.name();
        let mut claimed = *b".printing-XXXXXX";
        let fd = mkstemp(&mut claimed)?;
        match close(fd).and_then(|()| rename(name, &claimed)) {
            Ok(()) => (),
            Err(error) => {
                let _ = unlink(&claimed);
                if error == ENOENT { continue; }
                return Err(error);
            }
        }
        let result = snapshot.and_then(|bytes| print_job(&claimed, name, &bytes, &mut pels, &mut encoded));
        if let Err(error) = result {
            failed = true;
            let reason: &[u8] = match error {
                FileError::Posix(_) => b"cannot read job. File retained",
                FileError::BufferTooSmall => b"job exceeds available storage. File retained",
                FileError::Graphics(_) => b"printing failed. File retained",
            };
            let mut retained = *b".failed-XXXXXX";
            retained[8..].copy_from_slice(&claimed[10..]);
            if desktop && link(&claimed, &retained).and_then(|()| unlink(&claimed)).is_ok() {
                diagnostic(NAME, &retained, reason);
            } else {
                diagnostic(NAME, &claimed, reason);
            }
        } else if unlink(&claimed).is_err() {
            failed = true;
            diagnostic(NAME, &claimed, b"printed. Cannot remove claimed file");
        }
    }
}

fn wait_for_queue() -> Result<(), u32> {
    #[cfg(target_arch = "aarch64")]
    let result = dcpu32_user::time::nanosleep(dcpu32_user::stat::Timespec::new(1, 0), None);
    #[cfg(target_arch = "dcpu32")]
    let result = select(0, None, None, None, Some(Timeval { tv_sec: 1, tv_usec: 0 }));
    match result {
        Ok(_) | Err(EINTR) => Ok(()),
        Err(error) => Err(error),
    }
}

fn next_job() -> Result<Option<DirEntry>, u32> {
    let fd = open(b".", O_RDONLY | O_DIRECTORY)?;
    let found = (|| {
        let mut batch = [DirEntry::EMPTY; 4];
        let mut selected: Option<DirEntry> = None;
        loop {
            let count = read_dir(fd, &mut batch, DT_FORCE_TYPE)?;
            if count == 0 { return Ok(selected); }
            for entry in &batch[..count] {
                let name = entry.name();
                if entry.d_type == DT_REG && !name.starts_with(b".") && name.ends_with(b".met")
                    && selected.as_ref().is_none_or(|current| name < current.name())
                {
                    selected = Some(*entry);
                }
            }
        }
    })();
    let closed = close(fd);
    found.and_then(|entry| closed.map(|()| entry))
}

fn print_job(
    path: &[u8], title: &[u8], snapshot: &[u8], pels: &mut [u8], encoded: &mut [u8],
) -> Result<(), FileError> {
    let info = lstat(path).map_err(FileError::Posix)?;
    if info.st_mode & S_IFMT != S_IFREG {
        return Err(FileError::Posix(EINVAL));
    }
    let size = usize::try_from(info.st_size).map_err(|_| FileError::BufferTooSmall)?;
    let mut file = buffer(size)?;
    let mut scratch = buffer(size)?;
    let metafile = load_metafile(path, &mut file)?;
    let mut clips = clip_storage(metafile.spool_clip_slots(&mut scratch).map_err(FileError::Graphics)?)?;
    #[cfg(target_arch = "aarch64")]
    let public = { debug_assert!(snapshot.is_empty()); Vec::new() };
    #[cfg(target_arch = "dcpu32")]
    let mut public = Vec::new();
    #[cfg(target_arch = "dcpu32")]
    visit_public_fonts(snapshot, |font| {
        public.try_reserve(1).map_err(|_| dcpu32_gpi::GpiError::CAPACITY)?;
        public.push(font);
        Ok(())
    }).map_err(FileError::Graphics)?;
    let queue = PosixPrinterQueue::default();
    let dc = NativeDc::with_raster_printer(write_lpt1, pels, encoded)
        .map_err(FileError::Graphics)?.with_printer_queue(&queue);
    let mut slot = Box::write(Box::new_uninit(), None);
    let mut device = NativeDevice::unopened(&dc, &mut slot).map_err(FileError::Graphics)?;
    device.open(OD_QUEUED, &mut DeviceOpen { pixels: None, size: Point::default(), colors: &[] })
        .map_err(FileError::Graphics)?;
    let ps = device.create(Point::default(), GPIA_ASSOC | PU_PELS).map_err(FileError::Graphics)?;
    ps.set_font_catalog(FontCatalog { public: &public, private: &[] }).map_err(FileError::Graphics)?;
    ps.provide_metafile_clip_storage(&mut clips);
    metafile.print_spool(&dc, ps, title, &mut scratch).map_err(FileError::Graphics)
}

// Keep the temporary path initializer off the printer PS setup stack.
#[inline(never)]
fn clip_storage<'a>(count: usize) -> Result<Vec<ClipPath<'a>>, FileError> {
    let mut clips = Vec::new();
    clips.try_reserve_exact(count).map_err(|_| FileError::BufferTooSmall)?;
    clips.resize_with(count, ClipPath::default);
    Ok(clips)
}

#[cfg(target_arch = "aarch64")]
fn read_font_snapshot() -> Result<Vec<u8>, FileError> {
    // The tablet currently has no public font service.
    Ok(Vec::new())
}

#[cfg(target_arch = "dcpu32")]
fn read_font_snapshot() -> Result<Vec<u8>, FileError> {
    match input(GPI_FONT_CATALOG_PATH, |fd| {
        const CHUNK_BYTES: usize = 4096;
        let mut bytes = Vec::new();
        loop {
            let used = bytes.len();
            bytes.try_reserve(CHUNK_BYTES).map_err(|_| ENOMEM)?;
            bytes.resize(used + CHUNK_BYTES, 0);
            let count = read(fd, &mut bytes[used..])?;
            bytes.truncate(used + count);
            if count == 0 {
                return Ok(bytes);
            }
        }
    }) {
        Ok(bytes) => Ok(bytes),
        Err(ENOENT) => Ok(Vec::new()),
        Err(error) => Err(FileError::Posix(error)),
    }
}

fn buffer(size: usize) -> Result<Vec<u8>, FileError> {
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| FileError::BufferTooSmall)?;
    bytes.resize(size, 0);
    Ok(bytes)
}
