//! POSIX adapters for GPI printer contexts.

use core::cell::RefCell;
use dcpu32_gpi::{device::{NativeDc, PrinterQueue}, Gpi};
use dcpu32_user::{
    close, ftruncate, link, lseek, ninep::LPT1_PATH, open, select::FD_SETSIZE, unlink, write, EFBIG, EINTR,
    EIO, EMFILE,
    O_WRONLY, PATH_MAX, SEEK_CUR, SEEK_SET,
};
use crate::gdi_files::begin_file;
use crate::gdi_spool::{begin_parallel_job, finish_parallel_job};
use crate::gpi_files::{load_metafile, FileError};
use crate::io::write_all;

/// Publish one completed IBM_Q_STD spool file without replacing a pending job.
pub fn publish_standard_spool(path: &[u8], bytes: &[u8]) -> Result<(), u32> {
    let mut temporary = [0; PATH_MAX];
    let (fd, length) = begin_file(path, &mut temporary, 0o600, O_WRONLY)?;
    let temporary = &temporary[..length];
    let written = write_all(fd, bytes);
    let closed = close(fd);
    let published = written.and(closed).and_then(|()| link(temporary, path));
    let _ = unlink(temporary);
    published
}

/// Load a standard spool file through POSIX and submit it on the attached queued printer.
pub fn print_standard_spool(
    path: &[u8], title: &[u8], dc: &NativeDc<'_>, ps: &mut Gpi<'_>,
    file_storage: &mut [u8], scratch: &mut [u8],
) -> Result<(), FileError> {
    load_metafile(path, file_storage)?
        .print_spool(dc, ps, title, scratch)
        .map_err(FileError::Graphics)
}

/// Release the descriptor after each escape so direct contexts can interleave.
pub fn write_lpt1(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    let Ok(fd) = open(LPT1_PATH, O_WRONLY) else { return false };
    let written = write_all(fd, bytes);
    let closed = close(fd);
    written.is_ok() && closed.is_ok()
}

/// Private POSIX spool files for one queued GPI context.
#[derive(Default)]
pub struct PosixPrinterQueue {
    spools: RefCell<Segments>,
}

#[derive(Default)]
struct Segments {
    fds: [i32; FD_SETSIZE],
    len: usize,
}

impl Segments {
    fn open(&mut self) -> Result<(), u32> {
        let next = self.fds.get_mut(self.len).ok_or(EMFILE)?;
        *next = begin_parallel_job()?;
        self.len += 1;
        Ok(())
    }

    fn append(&mut self, mut bytes: &[u8]) -> Result<(), u32> {
        while !bytes.is_empty() {
            let spool = *self.fds[..self.len].last().ok_or(EIO)?;
            match write(spool, bytes) {
                Ok(count) if (1..=bytes.len()).contains(&count) => bytes = &bytes[count..],
                Ok(_) => return Err(EIO),
                Err(EINTR) => continue,
                Err(EFBIG) if lseek(spool, 0, SEEK_CUR)? != 0 => self.open()?,
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

impl PrinterQueue for PosixPrinterQueue {
    fn start(&self, _title: &[u8]) -> bool {
        let Ok(mut spools) = self.spools.try_borrow_mut() else { return false; };
        spools.len == 0 && spools.open().is_ok()
    }

    fn append(&self, bytes: &[u8]) -> bool {
        let Ok(mut spools) = self.spools.try_borrow_mut() else { return false; };
        let segments = spools.len;
        let Some(&spool) = spools.fds[..segments].last() else { return false; };
        let Ok(before) = lseek(spool, 0, SEEK_CUR) else { return false; };
        if spools.append(bytes).is_ok() {
            return true;
        }
        // A failed staged append must leave the preceding pages intact.
        for &extra in &spools.fds[segments..spools.len] {
            let _ = close(extra);
        }
        spools.len = segments;
        if ftruncate(spool, before).and_then(|()| lseek(spool, before, SEEK_SET)).is_err() {
            let _ = finish_parallel_job(&spools.fds[..spools.len], false);
            spools.len = 0;
        }
        false
    }

    fn finish(&self, submit: bool) -> Option<u16> {
        let mut spools = self.spools.try_borrow_mut().ok()?;
        let fds = &spools.fds[..spools.len];
        let Some(&first) = fds.first() else { return (!submit).then_some(0); };
        let result = finish_parallel_job(fds, submit);
        spools.len = 0;
        result.ok()?;
        // The native spool descriptor identifies a live job within its process.
        Some(u16::try_from(first.saturating_add(1)).unwrap_or(0))
    }
}

impl Drop for PosixPrinterQueue {
    fn drop(&mut self) {
        let _ = self.finish(false);
    }
}
