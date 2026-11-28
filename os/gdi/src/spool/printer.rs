//! Standard printer escapes backed by the spooler's job and page lifecycle.

use super::{Backend, JobHandle, SpoolError, Spooler};
use crate::{DcHandle, Error, Gdi, Point, Rect};

pub const NEWFRAME: u32 = 1;
pub const ABORTDOC: u32 = 2;
pub const NEXTBAND: u32 = 3;
pub const FLUSHOUTPUT: u32 = 6;
pub const DRAFTMODE: u32 = 7;
pub const QUERYESCSUPPORT: u32 = 8;
pub const STARTDOC: u32 = 10;
pub const ENDDOC: u32 = 11;
pub const GETPHYSPAGESIZE: u32 = 12;
pub const GETPRINTINGOFFSET: u32 = 13;
pub const GETSCALINGFACTOR: u32 = 14;

pub const SP_ERROR: i32 = -1;
pub const SP_APPABORT: i32 = -2;
pub const SP_USERABORT: i32 = -3;
pub const SP_OUTOFDISK: i32 = -4;
pub const SP_OUTOFMEMORY: i32 = -5;

/// Printer control state for one DC. The renderer supplies the encoded page
/// or band bytes with [`Self::write`]. Coordinates in control replies are i32.
pub struct Printer<'a> {
    dc: DcHandle,
    destination: &'a [u8],
    physical: Point,
    printable: Rect,
    scaling_log2: Point,
    band_height: i32,
    job: Option<JobHandle>,
    band_bottom: Option<i32>,
    draft: bool,
}

impl<'a> Printer<'a> {
    /// The printable rectangle is in physical-page coordinates. Band replies
    /// are relative to the upper-left corner of that rectangle.
    pub fn new(
        dc: DcHandle,
        destination: &'a [u8],
        physical: Point,
        printable: Rect,
        scaling_log2: Point,
        band_height: i32,
    ) -> Result<Self, Error> {
        if destination.is_empty()
            || printable.is_empty()
            || printable.left < 0
            || printable.top < 0
            || printable.right > physical.x
            || printable.bottom > physical.y
            || band_height <= 0
        {
            return Err(Error::InvalidParameter);
        }
        Ok(Self {
            dc,
            destination,
            physical,
            printable,
            scaling_log2,
            band_height,
            job: None,
            band_bottom: None,
            draft: false,
        })
    }

    pub fn job(&self) -> Option<JobHandle> {
        self.job
    }

    pub fn dc(&self) -> DcHandle {
        self.dc
    }

    pub fn printable_size(&self) -> (u32, u32) {
        (
            (self.printable.right - self.printable.left) as u32,
            (self.printable.bottom - self.printable.top) as u32,
        )
    }

    pub fn draft(&self) -> bool {
        self.draft
    }

    /// Dispatch a direct GDI printer escape and honor the context's abort
    /// procedure before a pending page or job can be submitted.
    pub fn escape<B: Backend>(
        &mut self,
        gdi: &mut Gdi<'_>,
        spooler: &mut Spooler<'_, B>,
        code: u32,
        input: &[u8],
        output: Option<&mut [u8]>,
    ) -> Result<i32, Error> {
        if self.job.is_some()
            && matches!(code, NEWFRAME | NEXTBAND | ENDDOC | FLUSHOUTPUT)
            && !gdi.query_abort(self.dc, 0)?
        {
            let _ = self.abort(spooler);
            return Ok(SP_APPABORT);
        }
        gdi.escape_raw_with_driver(
            self.dc,
            code,
            input,
            output,
            &mut |dc, code, input, output| self.control(spooler, dc, code, input, output),
        )
    }

    /// Handle an EscapeDriver call. No output buffer is needed during replay.
    pub fn control<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
        dc: DcHandle,
        code: u32,
        input: &[u8],
        output: Option<&mut [u8]>,
    ) -> Result<i32, Error> {
        if dc != self.dc {
            return Err(Error::InvalidHandle);
        }
        let result = match code {
            QUERYESCSUPPORT => return Ok(i32::from(supports(input_word(input)?))),
            GETPHYSPAGESIZE | GETPRINTINGOFFSET | GETSCALINGFACTOR => {
                let value = match code {
                    GETPHYSPAGESIZE => self.physical,
                    GETPRINTINGOFFSET => Point::new(self.printable.left, self.printable.top),
                    _ => self.scaling_log2,
                };
                write_coordinates(output, [value.x, value.y])?;
                return Ok(1);
            }
            STARTDOC => {
                let title = input.split(|&byte| byte == 0).next().unwrap_or_default();
                self.start(spooler, title)
            }
            ENDDOC => self.end(spooler),
            ABORTDOC => self.abort(spooler),
            NEWFRAME => self.new_frame(spooler),
            NEXTBAND => {
                if output.as_ref().is_some_and(|bytes| bytes.len() < 16) {
                    return Err(Error::InvalidParameter);
                }
                match self.next_band(spooler) {
                    Ok(band) => {
                        write_coordinates(output, [band.left, band.top, band.right, band.bottom])?;
                        return Ok(1);
                    }
                    Err(error) => Err(error),
                }
            }
            FLUSHOUTPUT => self.handle().and_then(|job| spooler.flush_job(job)),
            DRAFTMODE => {
                let draft = match input_word(input)? {
                    0 => false,
                    1 => true,
                    _ => return Err(Error::InvalidParameter),
                };
                self.set_draft(spooler, draft)
            }
            _ => return Ok(0),
        };
        Ok(result.map_or_else(|error| status(spooler, error), |()| 1))
    }

    /// Submit printer bytes for the current page. Returns a short write count
    /// so the renderer can submit the remaining suffix.
    pub fn write<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
        bytes: &[u8],
    ) -> Result<u32, SpoolError<B::Error>> {
        let job = self.handle()?;
        if bytes.is_empty() {
            return Ok(0);
        }
        open_page(spooler, job)?;
        spooler.write_spool(job, bytes)
    }

    fn handle<E>(&self) -> Result<JobHandle, SpoolError<E>> {
        self.job.ok_or(SpoolError::InvalidJob)
    }

    fn start<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
        title: &[u8],
    ) -> Result<(), SpoolError<B::Error>> {
        if self.job.is_none_or(|job| spooler.job_info(job).is_err()) {
            self.job = None;
            self.band_bottom = None;
            self.job = Some(spooler.open_job(self.destination, title, Some(self.dc))?);
        }
        Ok(())
    }

    fn end<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
    ) -> Result<(), SpoolError<B::Error>> {
        if let Some(job) = self.job {
            if spooler.job_info(job)?.open_page.is_some() {
                spooler.end_spool_page(job)?;
            }
            self.job = None;
            self.band_bottom = None;
            spooler.close_job(job)?;
        }
        Ok(())
    }

    fn abort<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
    ) -> Result<(), SpoolError<B::Error>> {
        self.band_bottom = None;
        if let Some(job) = self.job.take() {
            spooler.delete_job(job)?;
        }
        Ok(())
    }

    fn new_frame<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
    ) -> Result<(), SpoolError<B::Error>> {
        let job = self.handle()?;
        open_page(spooler, job)?;
        spooler.end_spool_page(job)?;
        self.band_bottom = None;
        Ok(())
    }

    /// Open or advance a band in printable coordinates. An empty rectangle
    /// seals the current page.
    pub fn next_band<B: Backend>(
        &mut self,
        spooler: &mut Spooler<'_, B>,
    ) -> Result<Rect, SpoolError<B::Error>> {
        let job = self.handle()?;
        let height = self.printable.bottom - self.printable.top;
        let top = self.band_bottom.unwrap_or(0);
        if top == height {
            spooler.end_spool_page(job)?;
            self.band_bottom = None;
            return Ok(Rect::new(0, 0, 0, 0));
        }
        open_page(spooler, job)?;
        let bottom = top.saturating_add(self.band_height).min(height);
        self.band_bottom = Some(bottom);
        Ok(Rect::new(
            0,
            top,
            self.printable.right - self.printable.left,
            bottom,
        ))
    }

    fn set_draft<B: Backend>(
        &mut self,
        spooler: &Spooler<'_, B>,
        draft: bool,
    ) -> Result<(), SpoolError<B::Error>> {
        if let Some(job) = self.job {
            if spooler.job_info(job)?.open_page.is_some() {
                return Err(SpoolError::PageAlreadyOpen);
            }
        }
        self.draft = draft;
        Ok(())
    }
}

fn supports(code: u32) -> bool {
    matches!(
        code,
        NEWFRAME
            | ABORTDOC
            | NEXTBAND
            | FLUSHOUTPUT
            | DRAFTMODE
            | QUERYESCSUPPORT
            | STARTDOC
            | ENDDOC
            | GETPHYSPAGESIZE
            | GETPRINTINGOFFSET
            | GETSCALINGFACTOR
    )
}

fn input_word(input: &[u8]) -> Result<u32, Error> {
    match input {
        [a, b] => Ok(u32::from(u16::from_le_bytes([*a, *b]))),
        [a, b, c, d] => Ok(u32::from_le_bytes([*a, *b, *c, *d])),
        _ => Err(Error::InvalidParameter),
    }
}

fn write_coordinates<const N: usize>(
    output: Option<&mut [u8]>,
    values: [i32; N],
) -> Result<(), Error> {
    if let Some(output) = output {
        let bytes = output.get_mut(..N * 4).ok_or(Error::InvalidParameter)?;
        for (word, value) in bytes.chunks_exact_mut(4).zip(values) {
            word.copy_from_slice(&value.to_le_bytes());
        }
    }
    Ok(())
}

fn open_page<B: Backend>(
    spooler: &mut Spooler<'_, B>,
    job: JobHandle,
) -> Result<(), SpoolError<B::Error>> {
    if spooler.job_info(job)?.open_page.is_none() {
        spooler.start_spool_page(job)?;
    }
    Ok(())
}

fn status<B: Backend>(spooler: &Spooler<'_, B>, error: SpoolError<B::Error>) -> i32 {
    match error {
        SpoolError::Capacity => SP_OUTOFMEMORY,
        SpoolError::UserAborted => SP_USERABORT,
        SpoolError::Destination(error) => spooler.backend.error_status(&error),
        _ => SP_ERROR,
    }
}
