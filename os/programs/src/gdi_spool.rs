//! File destination for the GDI printer job lifecycle through guest POSIX.

use crate::gdi_files::{begin_file, directory_end, finish_file, TEMPORARY_NAME_BYTES};
use crate::io::{number, write_all};
use dcpu32_gdi::metafile::{MetafileHandle, MetafileOutput};
use dcpu32_gdi::spool::printer::{
    Printer, ABORTDOC, NEWFRAME, NEXTBAND, SP_APPABORT, SP_ERROR, SP_OUTOFDISK, STARTDOC,
};
use dcpu32_gdi::spool::{Backend, DialogResponse, JobEnd, SpoolError, Spooler};
use dcpu32_gdi::{BitmapHandle, ColorRef, DeviceProfile, Error, Gdi, RasterView};
use dcpu32_user::ninep::LPT1_PATH;
use dcpu32_user::{
    close, getcwd, lseek, open, read, stat, unlink, write, EINTR, ENAMETOOLONG, ENOSPC, O_RDWR,
    O_WRONLY, PATH_MAX, SEEK_SET,
};

const EINVAL: u32 = 22;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PrintPageError<E> {
    Gdi(Error),
    Spool(SpoolError<E>),
    Escape(i32),
}

/// Write one raster page as a binary Portable Bitmap. The printer escapes
/// own page boundaries and publication. Scratch holds one packed row.
pub fn write_pbm_page<B: Backend>(
    gdi: &Gdi<'_>,
    bitmap: BitmapHandle,
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
    scratch: &mut [u8],
) -> Result<(), PrintPageError<B::Error>> {
    let page = gdi.bitmap_raster(bitmap).map_err(PrintPageError::Gdi)?;
    let (width, height) = page.dimensions();
    let row = pbm_row_buffer(width, scratch).map_err(PrintPageError::Gdi)?;
    write_pbm_header(width, height, printer, spooler)?;
    write_pbm_rows(&page, 0..height, row, printer, spooler)
}

/// Print a document metafile with STARTDOC, NEWFRAME and ENDDOC records.
/// Pages are drawn once into the printer DC and then sent in device bands.
pub fn print_pbm_metafile<B: Backend>(
    gdi: &mut Gdi<'_>,
    file: MetafileHandle,
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
    replay_scratch: &mut [u32],
    row_scratch: &mut [u8],
) -> Result<(), PrintPageError<B::Error>> {
    if printer.job().is_some() {
        return Err(PrintPageError::Gdi(Error::InUse));
    }
    let row =
        pbm_row_buffer(printer.printable_size().0, row_scratch).map_err(PrintPageError::Gdi)?;
    let mut device_error = None;
    let mut started = false;
    let dc = printer.dc();
    let result =
        gdi.play_metafile_with_device(dc, file, replay_scratch, &mut |output, code, input| {
            match print_control(output, code, input, row, printer, spooler) {
                Ok(()) => {
                    started |= code == STARTDOC;
                    Ok(())
                }
                Err(error) => {
                    device_error = Some(error);
                    Err(Error::InvalidParameter)
                }
            }
        });
    let result = result.map_err(|error| {
        device_error.unwrap_or(match error {
            Error::Aborted => PrintPageError::Escape(SP_APPABORT),
            _ => PrintPageError::Gdi(error),
        })
    });
    let unfinished = printer.job().is_some();
    if unfinished {
        let _ = printer.control(spooler, dc, ABORTDOC, &[], None);
    }
    if unfinished || !started {
        return result.and(Err(PrintPageError::Gdi(Error::InvalidParameter)));
    }
    result
}

fn print_control<B: Backend>(
    output: &mut MetafileOutput<'_, '_>,
    code: u32,
    input: &[u8],
    row: &mut [u8],
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
) -> Result<(), PrintPageError<B::Error>> {
    match code {
        STARTDOC => {
            if output.raster().map_err(PrintPageError::Gdi)?.dimensions()
                != printer.printable_size()
            {
                return Err(PrintPageError::Gdi(Error::InvalidParameter));
            }
            let first = printer.job().is_none();
            call_printer(printer, spooler, code, input)?;
            if first {
                output.clear(ColorRef::WHITE).map_err(PrintPageError::Gdi)?;
            }
            Ok(())
        }
        NEWFRAME => {
            let page = output.raster().map_err(PrintPageError::Gdi)?;
            let (width, height) = page.dimensions();
            // Validate the job and obtain the first band before sending bytes.
            let mut band = printer.next_band(spooler).map_err(PrintPageError::Spool)?;
            write_pbm_header(width, height, printer, spooler)?;
            while !band.is_empty() {
                write_pbm_rows(
                    &page,
                    band.top as u32..band.bottom as u32,
                    row,
                    printer,
                    spooler,
                )?;
                band = printer.next_band(spooler).map_err(PrintPageError::Spool)?;
            }
            output.clear(ColorRef::WHITE).map_err(PrintPageError::Gdi)
        }
        // The document supplies page boundaries. The renderer drives NEXTBAND
        // itself because replayed escapes have no coordinates to return.
        NEXTBAND => Err(PrintPageError::Gdi(Error::InvalidParameter)),
        _ => call_printer(printer, spooler, code, input),
    }
}

fn call_printer<B: Backend>(
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
    code: u32,
    input: &[u8],
) -> Result<(), PrintPageError<B::Error>> {
    let status = printer
        .control(spooler, printer.dc(), code, input, None)
        .map_err(PrintPageError::Gdi)?;
    if status < 0 {
        Err(PrintPageError::Escape(status))
    } else {
        Ok(())
    }
}

fn pbm_row_buffer(width: u32, scratch: &mut [u8]) -> Result<&mut [u8], Error> {
    scratch
        .get_mut(..(width as usize).div_ceil(8))
        .ok_or(Error::ScratchTooSmall)
}

fn write_pbm_header<B: Backend>(
    width: u32,
    height: u32,
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
) -> Result<(), PrintPageError<B::Error>> {
    let mut x_digits = [0; 20];
    let mut y_digits = [0; 20];
    let width = number(u64::from(width), &mut x_digits);
    let height = number(u64::from(height), &mut y_digits);
    for part in [b"P4\n".as_slice(), width, b" ", height, b"\n"] {
        write_printer(part, printer, spooler)?;
    }
    Ok(())
}

fn write_pbm_rows<B: Backend>(
    page: &RasterView<'_>,
    rows: core::ops::Range<u32>,
    row: &mut [u8],
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
) -> Result<(), PrintPageError<B::Error>> {
    for y in rows {
        let scanline = page
            .row(y)
            .ok_or(PrintPageError::Gdi(Error::InvalidParameter))?;
        row.fill(0);
        for (x, pixel) in scanline.enumerate() {
            if DeviceProfile::Hercules.nearest_color(pixel) == ColorRef::BLACK {
                row[x / 8] |= 0x80 >> (x % 8);
            }
        }
        write_printer(row, printer, spooler)?;
    }
    Ok(())
}

fn write_printer<B: Backend>(
    mut bytes: &[u8],
    printer: &mut Printer<'_>,
    spooler: &mut Spooler<'_, B>,
) -> Result<(), PrintPageError<B::Error>> {
    while !bytes.is_empty() {
        let written = printer
            .write(spooler, bytes)
            .map_err(PrintPageError::Spool)?;
        bytes = &bytes[written as usize..];
    }
    Ok(())
}

/// Raw printer bytes are written to a private temporary file and published
/// atomically at CloseJob. The caller supplies the operator prompt.
pub struct PosixSpoolBackend<D> {
    dialog: D,
}

impl<D> PosixSpoolBackend<D> {
    pub const fn new(dialog: D) -> Self {
        Self { dialog }
    }
}

pub struct PosixSpoolJob {
    fd: i32,
    target: PosixPrintTarget,
}

enum PosixPrintTarget {
    File {
        destination: [u8; PATH_MAX],
        destination_len: usize,
        temporary_name: [u8; TEMPORARY_NAME_BYTES],
        temporary_name_len: usize,
    },
    Parallel,
}

impl<D: FnMut(&[u8]) -> Result<DialogResponse, u32>> Backend for PosixSpoolBackend<D> {
    type Session = PosixSpoolJob;
    type Error = u32;

    fn open(&mut self, path: &[u8], _title: &[u8]) -> Result<Self::Session, Self::Error> {
        if path.is_empty() || path.contains(&0) {
            return Err(EINVAL);
        }
        if path == LPT1_PATH
            || path
                .strip_suffix(b":")
                .unwrap_or(path)
                .eq_ignore_ascii_case(b"LPT1")
        {
            return Ok(PosixSpoolJob {
                fd: begin_parallel_job()?,
                target: PosixPrintTarget::Parallel,
            });
        }
        let mut destination = [0; PATH_MAX];
        let directory_len = if path.starts_with(b"/") {
            0
        } else {
            // Resolve the relative destination while opening the job. The
            // caller can change directories before closing it.
            let cwd = getcwd(&mut destination)?.len();
            if cwd == 1 {
                cwd
            } else {
                destination[cwd] = b'/';
                cwd + 1
            }
        };
        let destination_len = directory_len
            .checked_add(path.len())
            .filter(|&len| len < PATH_MAX)
            .ok_or(ENAMETOOLONG)?;
        destination[directory_len..destination_len].copy_from_slice(path);
        let mut temporary = [0; PATH_MAX];
        let (fd, temporary_len) = begin_file(
            &destination[..destination_len],
            &mut temporary,
            0o600,
            O_WRONLY,
        )?;
        let name = &temporary[directory_end(&destination[..destination_len])..temporary_len];
        let mut temporary_name = [0; TEMPORARY_NAME_BYTES];
        temporary_name[..name.len()].copy_from_slice(name);
        Ok(PosixSpoolJob {
            fd,
            target: PosixPrintTarget::File {
                destination,
                destination_len,
                temporary_name,
                temporary_name_len: name.len(),
            },
        })
    }

    // This destination concatenates printer bytes from all pages. Its caller
    // supplies any device-specific page separators as printer bytes.
    fn start_page(&mut self, _job: &mut Self::Session, _page: u32) -> Result<(), Self::Error> {
        Ok(())
    }

    fn write(&mut self, job: &mut Self::Session, bytes: &[u8]) -> Result<usize, Self::Error> {
        loop {
            match write(job.fd, bytes) {
                Err(EINTR) => continue,
                result => return result,
            }
        }
    }

    fn dialog(
        &mut self,
        _job: &mut Self::Session,
        message: &[u8],
    ) -> Result<DialogResponse, Self::Error> {
        (self.dialog)(message)
    }

    fn end_page(&mut self, _job: &mut Self::Session, _page: u32) -> Result<(), Self::Error> {
        Ok(())
    }

    fn finish(&mut self, job: Self::Session, end: JobEnd) -> Result<(), Self::Error> {
        match job.target {
            PosixPrintTarget::File {
                destination,
                destination_len,
                temporary_name,
                temporary_name_len,
            } => {
                let path = &destination[..destination_len];
                // The staging file shares the destination directory. Keeping
                // just its name saves a full path buffer per queued job.
                let directory = directory_end(path);
                let mut temporary = [0; PATH_MAX];
                let end_of_name = directory + temporary_name_len;
                temporary[..directory].copy_from_slice(&path[..directory]);
                temporary[directory..end_of_name]
                    .copy_from_slice(&temporary_name[..temporary_name_len]);
                finish_file(
                    job.fd,
                    &temporary[..end_of_name],
                    (end == JobEnd::Complete).then_some(path),
                )
            }
            PosixPrintTarget::Parallel => finish_parallel_job(&[job.fd], end == JobEnd::Complete),
        }
    }

    fn error_status(&self, error: &Self::Error) -> i32 {
        if *error == ENOSPC {
            SP_OUTOFDISK
        } else {
            SP_ERROR
        }
    }
}

pub(crate) fn begin_parallel_job() -> Result<i32, u32> {
    stat(LPT1_PATH)?;
    let mut temporary = [0; PATH_MAX];
    let (fd, length) = begin_file(b"/tmp/lpt1", &mut temporary, 0o600, O_RDWR)?;
    // Keep a private open description until submission or cancellation.
    if let Err(error) = unlink(&temporary[..length]) {
        let _ = close(fd);
        return Err(error);
    }
    Ok(fd)
}

pub(crate) fn finish_parallel_job(spools: &[i32], submit: bool) -> Result<(), u32> {
    let mut result = if submit && !spools.is_empty() { submit_parallel(spools) } else { Ok(()) };
    for &spool in spools {
        result = result.and(close(spool));
    }
    result
}

fn submit_parallel(spools: &[i32]) -> Result<(), u32> {
    let port = open(LPT1_PATH, O_WRONLY)?;
    let result = spools.iter().try_for_each(|&spool| copy_parallel(spool, port));
    result.and(close(port))
}

fn copy_parallel(spool: i32, port: i32) -> Result<(), u32> {
    lseek(spool, 0, SEEK_SET)?;
    let mut buffer = [0; 512];
    loop {
        match read(spool, &mut buffer) {
            Err(EINTR) => continue,
            Err(error) => return Err(error),
            Ok(0) => return Ok(()),
            Ok(count) => write_all(port, &buffer[..count])?,
        }
    }
}
