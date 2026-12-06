//! POSIX adapters for OS/2 font modules and presentation metafiles.
use crate::io::read_bounded_file;
use dcpu32_gpi::{font::ImageFont, metafile::Metafile, GpiError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileError {
    Posix(u32),
    Graphics(GpiError),
    BufferTooSmall,
}

fn load<'a>(path: &[u8], buf: &'a mut [u8]) -> Result<&'a mut [u8], FileError> {
    let used = read_bounded_file(path, buf)
        .map_err(FileError::Posix)?
        .ok_or(FileError::BufferTooSmall)?;
    Ok(&mut buf[..used])
}

fn load_module<'a>(name: &[u8], libpath: &[u8], buf: &'a mut [u8]) -> Result<&'a [u8], FileError> {
    let used = crate::gpi_path::open_os2_module(name, libpath, |path| read_bounded_file(path, buf))
        .map_err(FileError::Posix)?
        .ok_or(FileError::BufferTooSmall)?;
    Ok(&buf[..used])
}

pub fn load_exports_by_name<'a>(
    name: &[u8],
    libpath: &[u8],
    buf: &'a mut [u8],
) -> Result<dcpu32_gpi::Exports<'a>, FileError> {
    dcpu32_gpi::Exports::open(load_module(name, libpath, buf)?)
        .map_err(|_| FileError::Graphics(GpiError::INVALID_PARAMETER))
}

pub fn load_exports<'a>(
    path: &[u8],
    buf: &'a mut [u8],
) -> Result<dcpu32_gpi::Exports<'a>, FileError> {
    dcpu32_gpi::Exports::open(load(path, buf)?)
        .map_err(|_| FileError::Graphics(GpiError::INVALID_PARAMETER))
}

pub fn load_font<'a>(path: &[u8], id: u16, buf: &'a mut [u8]) -> Result<ImageFont<'a>, FileError> {
    ImageFont::from_module(load(path, buf)?, id).map_err(FileError::Graphics)
}

pub fn load_image_fonts<'a>(
    path: &[u8],
    buf: &'a mut [u8],
    visit: impl FnMut(ImageFont<'a>) -> dcpu32_gpi::GpiResult<()>,
) -> Result<(), FileError> {
    dcpu32_gpi::font::visit_image_fonts(load(path, buf)?, visit).map_err(FileError::Graphics)
}

pub fn load_image_fonts_by_name<'a>(
    name: &[u8],
    libpath: &[u8],
    buf: &'a mut [u8],
    visit: impl FnMut(ImageFont<'a>) -> dcpu32_gpi::GpiResult<()>,
) -> Result<(), FileError> {
    dcpu32_gpi::font::visit_image_fonts(load_module(name, libpath, buf)?, visit)
        .map_err(FileError::Graphics)
}

pub(crate) fn change_public_fonts(
    request: &mut dcpu32_gpi::pmgre::PublicFontRequest<'_>, load: bool,
) -> Result<(), u32> {
    let module = if load {
        let scratch = request.scratch.as_deref_mut().ok_or(dcpu32_user::EINVAL)?;
        match load_module(request.name, request.libpath, scratch) {
            Ok(module) => module,
            Err(FileError::Posix(error)) => return Err(error),
            Err(FileError::BufferTooSmall) => return Err(dcpu32_user::ENOSPC),
            Err(FileError::Graphics(_)) => return Err(dcpu32_user::EINVAL),
        }
    } else {
        &[]
    };
    if load && module.is_empty() {
        return Err(dcpu32_user::EINVAL);
    }
    crate::gdi_files::change_font_catalog(dcpu32_user::ninep::GPI_FONT_CONTROL_PATH, request.name, module)
        .map_err(|error| match error {
            crate::gdi_files::GraphicsFileError::Posix(error) => error,
            _ => dcpu32_user::EINVAL,
        })
}

/// Read a consistent copy of the session font catalog for a new presentation space.
pub fn read_public_fonts<'a>(
    storage: dcpu32_gpi::pmgre::FontStorage<'a>,
) -> Result<&'a [ImageFont<'a>], FileError> {
    let records = load(dcpu32_user::ninep::GPI_FONT_CATALOG_PATH, storage.bytes)?;
    let mut count = 0;
    visit_public_fonts(records, |font| {
        storage.entries.get_mut(count).ok_or(GpiError::CAPACITY)?.write(font);
        count += 1;
        Ok(())
    }).map_err(FileError::Graphics)?;
    // Every entry in this prefix was initialized by the parser above.
    Ok(unsafe { core::slice::from_raw_parts(storage.entries.as_ptr().cast::<ImageFont<'a>>(), count) })
}

/// Visit the FOCA faces in one snapshot of the session font catalog.
pub fn visit_public_fonts<'a>(
    mut records: &'a [u8],
    mut visit: impl FnMut(ImageFont<'a>) -> dcpu32_gpi::GpiResult<()>,
) -> dcpu32_gpi::GpiResult<()> {
    use dcpu32_user::ninep::{FontRecordHeader, FONT_RECORD_BYTES};

    let invalid = GpiError::INVALID_PARAMETER;
    while !records.is_empty() {
        let (header, body) = records.split_at_checked(FONT_RECORD_BYTES).ok_or(invalid)?;
        let header = FontRecordHeader::decode(header.try_into().map_err(|_| invalid)?);
        if header.id == 0 || header.loads == 0 || header.name_bytes == 0 {
            return Err(invalid);
        }
        let (_, data) = body.split_at_checked(header.name_bytes as usize).ok_or(invalid)?;
        let (module, remaining) = data.split_at_checked(header.module_bytes as usize).ok_or(invalid)?;
        dcpu32_gpi::font::visit_image_fonts(module, |mut font| {
            font.set_public_module(header.id, retain_public_font);
            visit(font)
        })?;
        records = remaining;
    }
    Ok(())
}

fn retain_public_font(id: u32) -> dcpu32_gpi::GpiResult<dcpu32_gpi::font::FontModuleRef> {
    use dcpu32_user::{ninep::GPI_FONT_REFERENCE_PATH, O_CLOEXEC, O_RDONLY};

    let mut digits = [0; 20];
    let id = crate::io::number(u64::from(id), &mut digits);
    let prefix = GPI_FONT_REFERENCE_PATH.len();
    let mut path = [0; GPI_FONT_REFERENCE_PATH.len() + 1 + 10];
    path[..prefix].copy_from_slice(GPI_FONT_REFERENCE_PATH);
    path[prefix] = b'/';
    path[prefix + 1..prefix + 1 + id.len()].copy_from_slice(id);
    let fd = dcpu32_user::open(&path[..prefix + 1 + id.len()], O_RDONLY | O_CLOEXEC)
        .map_err(|error| match error {
            dcpu32_user::ENOSPC | dcpu32_user::EMFILE => GpiError::CAPACITY,
            _ => GpiError::INVALID_HANDLE,
        })?;
    Ok(dcpu32_gpi::font::FontModuleRef::new(fd, |fd| {
        let _ = dcpu32_user::close(fd);
    }))
}

pub fn load_metafile<'a>(path: &[u8], buf: &'a mut [u8]) -> Result<Metafile<'a>, FileError> {
    Metafile::load(load(path, buf)?).map_err(FileError::Graphics)
}

pub fn save_metafile(path: &[u8], handle: &mut Option<Metafile<'_>>) -> Result<(), FileError> {
    let metafile = handle.as_ref().ok_or(FileError::Graphics(GpiError::INVALID_HANDLE))?;
    crate::gdi_files::save_file(path, metafile.bytes()).map_err(FileError::Posix)?;
    dcpu32_gpi::metafile::delete_metafile(handle).map_err(FileError::Graphics)
}

pub fn query_font_file_descriptions(
    path: &[u8],
    buf: &mut [u8],
    out: &mut [dcpu32_gpi::font::FontFileDescription],
) -> Result<(usize, usize), FileError> {
    dcpu32_gpi::font::query_font_file_descriptions(load(path, buf)?, out)
        .map_err(FileError::Graphics)
}

pub fn query_font_file_descriptions_by_name(
    name: &[u8], libpath: &[u8], buf: &mut [u8], out: &mut [dcpu32_gpi::font::FontFileDescription],
) -> Result<(usize, usize), FileError> {
    dcpu32_gpi::font::query_font_file_descriptions(load_module(name, libpath, buf)?, out)
        .map_err(FileError::Graphics)
}

#[path = "gpi_files_native.rs"]
mod native;
pub use native::{NativeModule, SegmentAllocation};
pub(crate) use native::{bit_blt, bitmap_scans_for, region_operation, set_bitmap};
