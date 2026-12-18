//! Publish the queued IBM 4201 stream beside its source metafile.
use alloc::vec::Vec;
use core::cell::RefCell;
use dcpu32_gpi::device::PrinterQueue;
use dcpu32_programs::io::write_all;
use dcpu32_user::{close, link, temporary::mkstemp, unlink};

// Only OD_QUEUED is supported on the tablet.
pub fn write_lpt1(_: &[u8]) -> bool {
    false
}

#[derive(Default)]
pub struct PosixPrinterQueue(RefCell<Option<Job>>);

struct Job {
    fd: i32,
    temporary: [u8; 13],
    output: Vec<u8>,
}

impl Drop for Job {
    fn drop(&mut self) {
        if self.fd >= 0 {
            let _ = close(self.fd);
        }
        let _ = unlink(&self.temporary);
    }
}

impl PrinterQueue for PosixPrinterQueue {
    fn start(&self, title: &[u8]) -> bool {
        let mut slot = self.0.borrow_mut();
        let Some(stem) = title.strip_suffix(b".met") else { return false };
        if slot.is_some() || stem.is_empty() || stem.contains(&b'/') || stem.contains(&0) {
            return false;
        }
        let output = [stem, b".prn"].concat();
        let mut temporary = *b".spool-XXXXXX";
        let Ok(fd) = mkstemp(&mut temporary) else { return false };
        *slot = Some(Job { fd, temporary, output });
        true
    }

    fn append(&self, bytes: &[u8]) -> bool {
        let mut slot = self.0.borrow_mut();
        if let Some(job) = slot.as_ref() {
            if write_all(job.fd, bytes).is_ok() {
                return true;
            }
            // Discard a partial write so a retry cannot duplicate its prefix.
            *slot = None;
        }
        false
    }

    fn finish(&self, submit: bool) -> Option<u16> {
        let mut job = self.0.borrow_mut().take()?;
        close(core::mem::replace(&mut job.fd, -1)).ok()?;
        if !submit {
            return Some(0);
        }
        // link publishes atomically and never replaces an existing printout.
        link(&job.temporary, &job.output).ok()?;
        Some(1)
    }
}
