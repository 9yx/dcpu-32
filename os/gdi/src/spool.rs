//! Printer job and page control, independent of the output destination.
//!
//! The driver-level lifecycle follows GDI.EXE segment 25 and the printing
//! sequence in Windows SDK 1.03. A backend owns each job's destination and
//! implements page boundaries, writes, operator prompts, and finalization.

use crate::{DcHandle, Error};
use core::num::NonZeroU32;

mod manager;
pub mod printer;
use manager::Manager;
pub use manager::{GetSpoolJob, ManagerHandle, SpoolControlReply, SpoolPort};

const MAX_JOBS: usize = 8;

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobHandle(u32);

impl JobHandle {
    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobEnd {
    Complete,
    Discard,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DialogResponse {
    Continue,
    Cancel,
}

/// One backend session is created per job. An unsuccessful page transition
/// leaves that page state unchanged. `finish` consumes the session on either
/// outcome and releases the destination's resources.
pub trait Backend {
    type Session;
    type Error;

    fn open(&mut self, destination: &[u8], title: &[u8]) -> Result<Self::Session, Self::Error>;
    fn start_page(&mut self, session: &mut Self::Session, page: u32) -> Result<(), Self::Error>;
    fn write(&mut self, session: &mut Self::Session, bytes: &[u8]) -> Result<usize, Self::Error>;
    fn flush(&mut self, _session: &mut Self::Session) -> Result<(), Self::Error> {
        Ok(())
    }
    fn dialog(
        &mut self,
        session: &mut Self::Session,
        message: &[u8],
    ) -> Result<DialogResponse, Self::Error>;
    fn end_page(&mut self, session: &mut Self::Session, page: u32) -> Result<(), Self::Error>;
    fn finish(&mut self, session: Self::Session, end: JobEnd) -> Result<(), Self::Error>;

    /// Synchronously obtain the application's pending spool bytes after a
    /// page or job is submitted. A backend without this channel keeps the
    /// last count explicitly reported by the manager.
    fn manager_pending_bytes(&mut self, _endpoint: NonZeroU32) -> Option<u32> {
        None
    }

    /// Translate a destination error to a negative GDI printer status.
    fn error_status(&self, _error: &Self::Error) -> i32 {
        printer::SP_ERROR
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SpoolError<E> {
    InvalidJob,
    InvalidDestination,
    InvalidManager,
    InvalidPort,
    ManagerRegistered,
    PageAlreadyOpen,
    NoOpenPage,
    Capacity,
    Overflow,
    InvalidWriteCount,
    UserAborted,
    Destination(E),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct JobInfo {
    pub context: Option<DcHandle>,
    pub open_page: Option<u32>,
    pub completed_pages: u32,
    pub bytes_written: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum JobQuery {
    BytesWritten,
    IsValid(JobHandle),
    PendingBytes,
}

struct Job<S> {
    handle: JobHandle,
    session: S,
    info: JobInfo,
}

pub struct Spooler<'a, B: Backend> {
    backend: B,
    manager: Manager<'a>,
    jobs: [Option<Job<B::Session>>; MAX_JOBS],
    next_handle: u32,
    bytes_written: u32,
}

impl<'a, B: Backend> Spooler<'a, B> {
    pub const fn new(backend: B) -> Self {
        Self {
            backend,
            manager: Manager::new(),
            jobs: [const { None }; MAX_JOBS],
            next_handle: 1,
            bytes_written: 0,
        }
    }

    pub fn with_ports(
        backend: B,
        ports: &'a [SpoolPort<'a>],
    ) -> Result<Self, SpoolError<B::Error>> {
        let mut spooler = Self::new(backend);
        spooler.manager.set_ports(ports)?;
        Ok(spooler)
    }

    pub fn get_spool_job(
        &mut self,
        request: GetSpoolJob<'a>,
    ) -> Result<SpoolControlReply<'a>, SpoolError<B::Error>> {
        self.manager.control(request)
    }

    pub fn open_job(
        &mut self,
        destination: &[u8],
        title: &[u8],
        context: Option<DcHandle>,
    ) -> Result<JobHandle, SpoolError<B::Error>> {
        if destination.is_empty() {
            return Err(SpoolError::InvalidDestination);
        }
        let slot = self
            .jobs
            .iter_mut()
            .find(|job| job.is_none())
            .ok_or(SpoolError::Capacity)?;
        let handle = JobHandle(self.next_handle);
        let next = self
            .next_handle
            .checked_add(1)
            .ok_or(SpoolError::Overflow)?;
        let session = self
            .backend
            .open(destination, title)
            .map_err(SpoolError::Destination)?;
        *slot = Some(Job {
            handle,
            session,
            info: JobInfo {
                context,
                open_page: None,
                completed_pages: 0,
                bytes_written: 0,
            },
        });
        self.next_handle = next;
        Ok(handle)
    }

    pub fn start_spool_page(&mut self, handle: JobHandle) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        let job = self.jobs[slot].as_mut().unwrap();
        if job.info.open_page.is_some() {
            return Err(SpoolError::PageAlreadyOpen);
        }
        let page = job
            .info
            .completed_pages
            .checked_add(1)
            .ok_or(SpoolError::Overflow)?;
        self.backend
            .start_page(&mut job.session, page)
            .map_err(SpoolError::Destination)?;
        job.info.open_page = Some(page);
        Ok(())
    }

    /// Returns the exact number of bytes accepted. The caller can retry the
    /// unwritten suffix when the destination accepts a short write.
    pub fn write_spool(
        &mut self,
        handle: JobHandle,
        bytes: &[u8],
    ) -> Result<u32, SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        let job = self.jobs[slot].as_mut().unwrap();
        job.info.open_page.ok_or(SpoolError::NoOpenPage)?;
        let length = u32::try_from(bytes.len()).map_err(|_| SpoolError::Overflow)?;
        job.info
            .bytes_written
            .checked_add(length)
            .ok_or(SpoolError::Overflow)?;
        if length == 0 {
            return Ok(0);
        }
        let written = self
            .backend
            .write(&mut job.session, bytes)
            .map_err(SpoolError::Destination)?;
        if written == 0 || written > bytes.len() {
            return Err(SpoolError::InvalidWriteCount);
        }
        let written = written as u32;
        job.info.bytes_written += written;
        self.bytes_written = self.bytes_written.wrapping_add(written);
        Ok(written)
    }

    pub fn write_dialog(
        &mut self,
        handle: JobHandle,
        message: &[u8],
    ) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        let job = self.jobs[slot].as_mut().unwrap();
        job.info.open_page.ok_or(SpoolError::NoOpenPage)?;
        let response = self
            .backend
            .dialog(&mut job.session, message)
            .map_err(SpoolError::Destination)?;
        if response == DialogResponse::Cancel {
            self.finish(slot, JobEnd::Discard)?;
            return Err(SpoolError::UserAborted);
        }
        Ok(())
    }

    pub fn end_spool_page(&mut self, handle: JobHandle) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        let job = self.jobs[slot].as_mut().unwrap();
        let page = job.info.open_page.ok_or(SpoolError::NoOpenPage)?;
        self.backend
            .end_page(&mut job.session, page)
            .map_err(SpoolError::Destination)?;
        job.info.open_page = None;
        job.info.completed_pages = page;
        self.refresh_manager_bytes();
        Ok(())
    }

    fn flush_job(&mut self, handle: JobHandle) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        let job = self.jobs[slot].as_mut().unwrap();
        self.backend
            .flush(&mut job.session)
            .map_err(SpoolError::Destination)
    }

    pub fn close_job(&mut self, handle: JobHandle) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        if self.jobs[slot].as_ref().unwrap().info.open_page.is_some() {
            return Err(SpoolError::PageAlreadyOpen);
        }
        self.finish(slot, JobEnd::Complete)
    }

    pub fn delete_job(&mut self, handle: JobHandle) -> Result<(), SpoolError<B::Error>> {
        let slot = self.slot(handle)?;
        self.finish(slot, JobEnd::Discard)
    }

    pub fn job_info(&self, handle: JobHandle) -> Result<JobInfo, SpoolError<B::Error>> {
        Ok(self.jobs[self.slot(handle)?].as_ref().unwrap().info)
    }

    /// QUERYJOB selectors 0x1A (accepted bytes), 0x1E (live job), and 0x1004
    /// (bytes awaiting output, as reported by the registered spool manager).
    pub fn query_job(&self, query: JobQuery) -> u32 {
        match query {
            JobQuery::BytesWritten => self.bytes_written,
            JobQuery::IsValid(handle) => u32::from(self.slot(handle).is_ok()),
            JobQuery::PendingBytes => self.manager.pending_bytes,
        }
    }

    fn slot(&self, handle: JobHandle) -> Result<usize, SpoolError<B::Error>> {
        self.jobs
            .iter()
            .position(|job| job.as_ref().is_some_and(|job| job.handle == handle))
            .ok_or(SpoolError::InvalidJob)
    }

    fn finish(&mut self, slot: usize, end: JobEnd) -> Result<(), SpoolError<B::Error>> {
        let job = self.jobs[slot].take().unwrap();
        let result = self
            .backend
            .finish(job.session, end)
            .map_err(SpoolError::Destination);
        self.refresh_manager_bytes();
        result
    }

    fn refresh_manager_bytes(&mut self) {
        if let Some(endpoint) = self.manager.endpoint() {
            if let Some(bytes) = self.backend.manager_pending_bytes(endpoint) {
                self.manager.pending_bytes = bytes;
            }
        }
    }
}

impl<B: Backend> Drop for Spooler<'_, B> {
    fn drop(&mut self) {
        for job in self.jobs.iter_mut().filter_map(Option::take) {
            let _ = self.backend.finish(job.session, JobEnd::Discard);
        }
    }
}

/// Native equivalent of OEM export 250 (`COPY`), a bounded byte copy.
pub fn copy(destination: &mut [u8], source: &[u8], count: u32) -> Result<(), Error> {
    let count = usize::try_from(count).map_err(|_| Error::Overflow)?;
    let source = source.get(..count).ok_or(Error::InvalidParameter)?;
    let destination = destination
        .get_mut(..count)
        .ok_or(Error::InvalidParameter)?;
    destination.copy_from_slice(source);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Device {
        bytes: [u8; 12],
        used: usize,
        end: Option<JobEnd>,
        ended_page: u32,
        fail_end_page: bool,
        fail_finish: bool,
        manager_endpoint: Option<NonZeroU32>,
        manager_bytes: Option<u32>,
    }

    impl Backend for Device {
        type Session = ();
        type Error = u32;

        fn open(&mut self, path: &[u8], title: &[u8]) -> Result<(), u32> {
            assert_eq!(path, b"printer");
            assert_eq!(title, b"Report");
            Ok(())
        }

        fn start_page(&mut self, _session: &mut (), page: u32) -> Result<(), u32> {
            assert_eq!(page, self.ended_page + 1);
            Ok(())
        }

        fn write(&mut self, _session: &mut (), bytes: &[u8]) -> Result<usize, u32> {
            let accepted = bytes.len().min(2);
            let end = self.used + accepted;
            self.bytes[self.used..end].copy_from_slice(&bytes[..accepted]);
            self.used = end;
            Ok(accepted)
        }

        fn dialog(&mut self, _session: &mut (), message: &[u8]) -> Result<DialogResponse, u32> {
            Ok(if message == b"cancel" {
                DialogResponse::Cancel
            } else {
                DialogResponse::Continue
            })
        }

        fn end_page(&mut self, _session: &mut (), page: u32) -> Result<(), u32> {
            if self.fail_end_page {
                return Err(7);
            }
            self.ended_page = page;
            Ok(())
        }

        fn finish(&mut self, _session: (), end: JobEnd) -> Result<(), u32> {
            self.end = Some(end);
            if self.fail_finish {
                return Err(8);
            }
            Ok(())
        }

        fn manager_pending_bytes(&mut self, endpoint: NonZeroU32) -> Option<u32> {
            self.manager_endpoint = Some(endpoint);
            self.manager_bytes
        }
    }

    #[test]
    fn printer_escape_seals_frames_and_keeps_the_job_on_a_failed_page_end() {
        use crate::{Gdi, Point, Rect};
        use printer::*;

        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mut spool = Spooler::new(Device::default());
        let mut printer = Printer::new(
            dc,
            b"printer",
            Point::new(720, 480),
            Rect::new(2, 3, 708, 474),
            Point::new(0, 1),
            100,
        )
        .unwrap();
        let call = |gdi: &mut Gdi<'_>,
                    spool: &mut Spooler<'_, Device>,
                    printer: &mut Printer<'_>,
                    code,
                    input: &[u8]| {
            gdi.escape_raw_with_driver(dc, code, input, None, &mut |context, code, data, output| {
                printer.control(spool, context, code, data, output)
            })
        };
        assert_eq!(
            call(
                &mut gdi,
                &mut spool,
                &mut printer,
                QUERYESCSUPPORT,
                &[10, 0]
            ),
            Ok(1)
        );
        assert_eq!(
            call(
                &mut gdi,
                &mut spool,
                &mut printer,
                QUERYESCSUPPORT,
                &[0xbe, 0xef]
            ),
            Ok(0)
        );
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, NEWFRAME, &[]),
            Ok(SP_ERROR)
        );
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, STARTDOC, b"Report\0"),
            Ok(1)
        );
        let job = printer.job().unwrap();
        assert_eq!(spool.job_info(job).unwrap().context, Some(dc));
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, STARTDOC, b"other title"),
            Ok(1)
        );
        assert_eq!(printer.job(), Some(job));
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, DRAFTMODE, &[1, 0, 0, 0]),
            Ok(1)
        );
        assert!(printer.draft());
        assert_eq!(printer.write(&mut spool, b"abc"), Ok(2));
        assert_eq!(printer.write(&mut spool, b"c"), Ok(1));
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, DRAFTMODE, &[0, 0]),
            Ok(SP_ERROR)
        );
        assert!(printer.draft());
        spool.backend.fail_end_page = true;
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, NEWFRAME, &[]),
            Ok(SP_ERROR)
        );
        assert_eq!(spool.job_info(job).unwrap().open_page, Some(1));
        spool.backend.fail_end_page = false;
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, NEWFRAME, &[]),
            Ok(1)
        );
        assert_eq!(
            call(&mut gdi, &mut spool, &mut printer, FLUSHOUTPUT, &[]),
            Ok(1)
        );
        assert_eq!(call(&mut gdi, &mut spool, &mut printer, ENDDOC, &[]), Ok(1));
        assert_eq!(spool.backend.ended_page, 1);
        assert_eq!(spool.backend.end, Some(JobEnd::Complete));
        assert_eq!(&spool.backend.bytes[..3], b"abc");
        assert_eq!(printer.job(), None);
    }

    #[test]
    fn printer_next_band_uses_the_printable_origin_and_32_bit_coordinates() {
        use crate::{Gdi, Point, Rect};
        use printer::*;

        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mut spool = Spooler::new(Device::default());
        let mut printer = Printer::new(
            dc,
            b"printer",
            Point::new(80_000, 5),
            Rect::new(20, 1, 70_020, 4),
            Point::new(0, 1),
            2,
        )
        .unwrap();
        let mut reply = [0; 20];
        assert_eq!(
            printer.control(&mut spool, dc, GETPHYSPAGESIZE, &[], Some(&mut reply)),
            Ok(1)
        );
        assert_eq!(reply[..8], [0x80, 0x38, 1, 0, 5, 0, 0, 0]);
        assert_eq!(
            printer.control(&mut spool, dc, GETPRINTINGOFFSET, &[], Some(&mut reply)),
            Ok(1)
        );
        assert_eq!(reply[..8], [20, 0, 0, 0, 1, 0, 0, 0]);
        assert_eq!(
            printer.control(&mut spool, dc, STARTDOC, b"Report", None),
            Ok(1)
        );
        let job = printer.job().unwrap();
        assert_eq!(
            printer.control(&mut spool, dc, NEXTBAND, &[], Some(&mut reply[..15])),
            Err(Error::InvalidParameter)
        );
        assert_eq!(spool.job_info(job).unwrap().open_page, None);
        for expected in [[0, 0, 70_000, 2], [0, 2, 70_000, 3], [0, 0, 0, 0]] {
            assert_eq!(
                printer.control(&mut spool, dc, NEXTBAND, &[], Some(&mut reply)),
                Ok(1)
            );
            let actual = core::array::from_fn(|i| {
                i32::from_le_bytes(reply[i * 4..i * 4 + 4].try_into().unwrap())
            });
            assert_eq!(actual, expected);
        }
        assert_eq!(spool.job_info(job).unwrap().completed_pages, 1);
        assert_eq!(printer.control(&mut spool, dc, NEXTBAND, &[], None), Ok(1));
        assert_eq!(spool.job_info(job).unwrap().open_page, Some(2));
        assert_eq!(printer.control(&mut spool, dc, ABORTDOC, &[], None), Ok(1));
        assert_eq!(spool.backend.end, Some(JobEnd::Discard));
        assert_eq!(spool.job_info(job), Err(SpoolError::InvalidJob));
    }

    #[test]
    fn page_lifecycle_handles_short_writes_and_rejects_invalid_transitions() {
        let mut gdi = crate::Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let mut spool = Spooler::new(Device::default());
        let job = spool.open_job(b"printer", b"Report", Some(dc)).unwrap();
        assert_eq!(spool.query_job(JobQuery::IsValid(job)), 1);
        assert_eq!(spool.write_spool(job, b"bad"), Err(SpoolError::NoOpenPage));
        assert_eq!(spool.end_spool_page(job), Err(SpoolError::NoOpenPage));
        spool.start_spool_page(job).unwrap();
        assert_eq!(
            spool.start_spool_page(job),
            Err(SpoolError::PageAlreadyOpen)
        );
        assert_eq!(spool.close_job(job), Err(SpoolError::PageAlreadyOpen));
        assert_eq!(spool.write_spool(job, b"abc"), Ok(2));
        spool.write_dialog(job, b"insert paper").unwrap();
        assert_eq!(spool.write_spool(job, b"c"), Ok(1));
        spool.end_spool_page(job).unwrap();
        spool.start_spool_page(job).unwrap();
        assert_eq!(spool.write_spool(job, b"de"), Ok(2));
        assert_eq!(spool.write_spool(job, b""), Ok(0));
        spool.end_spool_page(job).unwrap();
        assert_eq!(
            spool.job_info(job),
            Ok(JobInfo {
                context: Some(dc),
                open_page: None,
                completed_pages: 2,
                bytes_written: 5,
            })
        );
        spool.close_job(job).unwrap();
        assert_eq!(&spool.backend.bytes[..spool.backend.used], b"abcde");
        assert_eq!(spool.backend.end, Some(JobEnd::Complete));
        assert_eq!(spool.query_job(JobQuery::IsValid(job)), 0);
        assert_eq!(spool.query_job(JobQuery::BytesWritten), 5);
    }

    #[test]
    fn retry_keeps_current_page_and_terminal_calls_release_job() {
        let mut spool = Spooler::new(Device::default());
        let job = spool.open_job(b"printer", b"Report", None).unwrap();
        spool.start_spool_page(job).unwrap();
        spool.backend.fail_end_page = true;
        assert_eq!(spool.end_spool_page(job), Err(SpoolError::Destination(7)));
        assert_eq!(spool.job_info(job).unwrap().open_page, Some(1));
        assert_eq!(
            spool.write_dialog(job, b"cancel"),
            Err(SpoolError::UserAborted)
        );
        assert_eq!(spool.job_info(job), Err(SpoolError::InvalidJob));
        assert_eq!(spool.backend.end, Some(JobEnd::Discard));

        let another = spool.open_job(b"printer", b"Report", None).unwrap();
        assert_ne!(another, job);
        spool.backend.fail_finish = true;
        assert_eq!(spool.delete_job(another), Err(SpoolError::Destination(8)));
        assert_eq!(spool.query_job(JobQuery::IsValid(another)), 0);
    }

    #[test]
    fn copy_preserves_destination_when_argument_bounds_fail() {
        let mut destination = [0; 4];
        copy(&mut destination, b"abc", 2).unwrap();
        for source in [b"a".as_slice(), b"abcdef".as_slice()] {
            assert_eq!(
                copy(&mut destination, source, 5),
                Err(Error::InvalidParameter)
            );
            assert_eq!(destination, *b"ab\0\0");
        }
    }

    #[test]
    fn manager_controls_ports_and_refreshes_pending_bytes_on_page_and_job_completion() {
        let original = [
            SpoolPort {
                destination: b"printer",
                printer: Some(b"Matrix"),
            },
            SpoolPort {
                destination: b"other",
                printer: None,
            },
        ];
        let refreshed = [SpoolPort {
            destination: b"network",
            printer: Some(b"Laser"),
        }];
        let invalid = [original[0], original[0]];
        let endpoint = NonZeroU32::new(0x0001_002a).unwrap();
        let mut spool = Spooler::with_ports(Device::default(), &original).unwrap();
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 0);
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::ConfiguredPrinterCount),
            Ok(SpoolControlReply::PrinterCount(1))
        );
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::ListPorts),
            Ok(SpoolControlReply::Ports(&original))
        );
        let Ok(SpoolControlReply::Registered(manager)) =
            spool.get_spool_job(GetSpoolJob::Register { endpoint })
        else {
            panic!("manager registration failed");
        };
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::Register { endpoint }),
            Err(SpoolError::ManagerRegistered)
        );
        spool
            .get_spool_job(GetSpoolJob::SetPendingBytes { manager, bytes: 12 })
            .unwrap();
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 12);
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::RefreshPorts {
                manager,
                ports: &invalid,
            }),
            Err(SpoolError::InvalidPort)
        );
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::ListPorts),
            Ok(SpoolControlReply::Ports(&original))
        );
        spool
            .get_spool_job(GetSpoolJob::RefreshPorts {
                manager,
                ports: &refreshed,
            })
            .unwrap();
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::ListPorts),
            Ok(SpoolControlReply::Ports(&refreshed))
        );
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 12);

        let job = spool.open_job(b"printer", b"Report", None).unwrap();
        spool.start_spool_page(job).unwrap();
        spool.backend.manager_bytes = Some(90_019);
        spool.end_spool_page(job).unwrap();
        assert_eq!(spool.backend.manager_endpoint, Some(endpoint));
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 90_019);
        spool.backend.manager_bytes = Some(90_010);
        spool.close_job(job).unwrap();
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 90_010);
    }

    #[test]
    fn unregister_resets_manager_accounting_and_keeps_existing_jobs() {
        let endpoint = NonZeroU32::new(1).unwrap();
        let mut spool = Spooler::new(Device::default());
        let Ok(SpoolControlReply::Registered(manager)) =
            spool.get_spool_job(GetSpoolJob::Register { endpoint })
        else {
            panic!("manager registration failed");
        };
        spool
            .get_spool_job(GetSpoolJob::SetPendingBytes { manager, bytes: 30 })
            .unwrap();
        let job = spool.open_job(b"printer", b"Report", None).unwrap();
        spool.start_spool_page(job).unwrap();
        spool
            .get_spool_job(GetSpoolJob::Unregister { manager })
            .unwrap();
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 0);
        assert_eq!(spool.query_job(JobQuery::IsValid(job)), 1);
        let Ok(SpoolControlReply::Registered(registered)) =
            spool.get_spool_job(GetSpoolJob::Register { endpoint })
        else {
            panic!("manager replacement failed");
        };
        assert_ne!(manager, registered);
        assert_eq!(
            spool.get_spool_job(GetSpoolJob::SetPendingBytes { manager, bytes: 50 }),
            Err(SpoolError::InvalidManager)
        );
        spool
            .get_spool_job(GetSpoolJob::SetPendingBytes {
                manager: registered,
                bytes: 60,
            })
            .unwrap();
        spool.end_spool_page(job).unwrap();
        assert_eq!(spool.query_job(JobQuery::PendingBytes), 60);
        spool.close_job(job).unwrap();
    }
}
