use crate::io::read_bounded_file;
use dcpu32_gpi::{metafile::Metafile, GpiError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileError {
    Posix(u32),
    Graphics(GpiError),
    BufferTooSmall,
}

pub(crate) fn load<'a>(path: &[u8], buf: &'a mut [u8]) -> Result<&'a mut [u8], FileError> {
    let used = read_bounded_file(path, buf)
        .map_err(FileError::Posix)?
        .ok_or(FileError::BufferTooSmall)?;
    Ok(&mut buf[..used])
}

pub fn load_metafile<'a>(path: &[u8], buf: &'a mut [u8]) -> Result<Metafile<'a>, FileError> {
    Metafile::load(load(path, buf)?).map_err(FileError::Graphics)
}
