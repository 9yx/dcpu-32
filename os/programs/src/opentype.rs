//! POSIX font loading and locale decoding for the GPI OpenType renderer.

extern crate alloc;

#[cfg(any(target_arch = "dcpu32", test))]
use alloc::string::String;
use alloc::vec::Vec;
use dcpu32_gdi::{ColorRef, DcHandle, Gdi, Point};
#[cfg(target_arch = "dcpu32")]
use dcpu32_gpi::Gpi;
use dcpu32_gpi::{opentype, GpiError};
#[cfg(any(target_arch = "dcpu32", test))]
use dcpu32_user::encoding::conversion::LocaleCodeset;

const MAX_FILE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    File(u32),
    InvalidFont,
    InvalidSize,
    Outline,
    Bounds,
    Memory,
    Gdi(dcpu32_gdi::Error),
    Gpi(GpiError),
    Encoding,
}

impl From<opentype::Error> for Error {
    fn from(error: opentype::Error) -> Self {
        match error {
            opentype::Error::InvalidFont => Self::InvalidFont,
            opentype::Error::InvalidSize => Self::InvalidSize,
            opentype::Error::Outline => Self::Outline,
            opentype::Error::Bounds => Self::Bounds,
            opentype::Error::Memory => Self::Memory,
        }
    }
}

pub struct OpenTypeFace {
    bytes: Vec<u8>,
    index: u32,
}

impl OpenTypeFace {
    pub fn from_bytes(bytes: Vec<u8>, index: u32) -> Result<Self, Error> {
        if bytes.len() > MAX_FILE_BYTES {
            return Err(Error::Bounds);
        }
        opentype::OpenTypeFace::from_bytes(&bytes, index)?;
        Ok(Self { bytes, index })
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn open(path: &[u8], index: u32) -> Result<Self, Error> {
        Self::from_bytes(read_asset(path, MAX_FILE_BYTES)?, index)
    }

    /// Draw unshaped Unicode text on a GDI surface and return the final x position.
    pub fn draw_text(
        &self, gdi: &mut Gdi<'_>, dc: DcHandle, baseline: Point, text: &str,
        pixels_per_em: u16, color: ColorRef,
    ) -> Result<i32, Error> {
        let font = self.face()?;
        let advance = font.rasterize::<Error>(text, pixels_per_em, |pel| {
            let x = baseline.x.checked_add(pel.x).ok_or(Error::Bounds)?;
            // GDI's destination rows grow downwards.
            let y = baseline.y.checked_sub(pel.y + 1).ok_or(Error::Bounds)?;
            gdi.draw_pixel_clipped(dc, Point::new(x, y), color).map_err(Error::Gdi)
        })?;
        baseline.x.checked_add(advance).ok_or(Error::Bounds)
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn draw_gpi_locale_text(
        &self, ps: &mut Gpi<'_>, baseline: dcpu32_gpi::Point, text: &[u8], pixels_per_em: u16,
    ) -> Result<i32, Error> {
        let text = decode(text, dcpu32_user::ffi::ctype_codeset())?;
        let font = self.face()?;
        ps.draw_device_opentype(&font, baseline, &text, pixels_per_em).map_err(Error::Gpi)
    }

    fn face(&self) -> Result<opentype::OpenTypeFace<'_>, opentype::Error> {
        opentype::OpenTypeFace::from_bytes(&self.bytes, self.index)
    }
}

#[cfg(target_arch = "dcpu32")]
fn read_asset(path: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    use dcpu32_user::{close, fstat, open, O_CLOEXEC, O_RDONLY};

    let fd = open(path, O_RDONLY | O_CLOEXEC).map_err(Error::File)?;
    let result = (|| {
        let length = usize::try_from(fstat(fd).map_err(Error::File)?.st_size)
            .map_err(|_| Error::Bounds)?;
        if !(1..=limit).contains(&length) {
            return Err(Error::Bounds);
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(length).map_err(|_| Error::Memory)?;
        bytes.resize(length, 0);
        let received = crate::io::read_bounded(fd, &mut bytes).map_err(Error::File)?
            .ok_or(Error::Bounds)?;
        bytes.truncate(received);
        Ok(bytes)
    })();
    let closed = close(fd).map_err(Error::File);
    result.and_then(|bytes| closed.map(|()| bytes))
}

#[cfg(target_arch = "dcpu32")]
pub(crate) struct SystemText {
    face: &'static opentype::OpenTypeFace<'static>,
    codeset: LocaleCodeset,
}

#[cfg(target_arch = "dcpu32")]
impl SystemText {
    const SIZE: u16 = opentype::SYSTEM_FONT_PPEM;

    pub(crate) fn load() -> Option<Self> {
        use alloc::boxed::Box;
        use core::{ptr, sync::atomic::{AtomicPtr, Ordering}};
        static INITIALIZE: dcpu32_user::pthread::Once = dcpu32_user::pthread::Once::new();
        static FONT: AtomicPtr<opentype::OpenTypeFace<'static>> = AtomicPtr::new(ptr::null_mut());
        INITIALIZE.call(|| {
            if let Ok(font) = OpenTypeFace::open(b"/usr/share/fonts/pm-system.ttf", 0) {
                let font = Box::leak(Box::new(font));
                if let Ok(face) = font.face() {
                    let face = face.with_mono_cache(Self::SIZE);
                    if let Ok(masks) = read_asset(
                        b"/usr/share/fonts/pm-system.masks", opentype::MAX_PREPARED_MASK_BYTES,
                    ) {
                        face.seed_mono_cache(&masks);
                    }
                    FONT.store(Box::into_raw(Box::new(face)), Ordering::Release);
                }
            }
        }).ok()?;
        // The published face borrows process-lifetime font bytes.
        let face = unsafe { FONT.load(Ordering::Acquire).as_ref() }?;
        Some(Self { face, codeset: dcpu32_user::ffi::ctype_codeset() })
    }

    pub(crate) fn extent(&self, bytes: &[u8]) -> Result<(dcpu32_gpi::Rect, i32), GpiError> {
        self.face.line_extent(&decode(bytes, self.codeset).map_err(decode_error)?, Self::SIZE)
            .map_err(|_| GpiError::INVALID_PARAMETER)
    }

    pub(crate) fn mnemonic_span(&self, bytes: &[u8], at: usize) -> Option<(i32, i32)> {
        let (_, count) = self.codeset.decode_first(bytes.get(at..)?)?;
        let start = self.extent(bytes.get(..at)?).ok()?.0.right;
        let end = self.extent(bytes.get(..at.checked_add(count)?)?).ok()?.0.right;
        Some((start, end))
    }

    pub(crate) fn positions(&self, bytes: &[u8], masked: bool) -> Option<Vec<(usize, i32)>> {
        let mut positions = Vec::new();
        positions.try_reserve_exact(bytes.len().checked_add(1)?).ok()?;
        positions.push((0, 0));
        let mut offset = 0;
        let chars = core::iter::from_fn(|| {
            let (ch, consumed) = self.codeset.decode_first(&bytes[offset..])?;
            offset += consumed;
            Some((offset, if masked { '*' } else { ch }))
        });
        self.face.advances(chars, Self::SIZE, |offset, x| {
            positions.push((offset, x));
            Ok::<(), opentype::Error>(())
        }).ok()?;
        (offset == bytes.len()).then_some(positions)
    }

    pub(crate) fn paint(&self, ps: &mut Gpi<'_>, line: &dcpu32_gpi::font::FormattedText<'_>) -> Result<(), GpiError> {
        let text = decode(line.text, self.codeset).map_err(decode_error)?;
        let underline = match &line.underline {
            None => None,
            Some(range) if range.start == 0 && range.end == line.text.len() => Some(0..text.len()),
            Some(range) => {
                let start = decode(&line.text[..range.start], self.codeset).map_err(decode_error)?.len();
                let (character, _) = self.codeset.decode_first(&line.text[range.start..])
                    .ok_or(GpiError::INVALID_PARAMETER)?;
                Some(start..start + character.len_utf8())
            }
        };
        ps.paint_formatted_opentype(self.face, &dcpu32_gpi::font::FormattedText {
            text: text.as_bytes(), underline, ..*line
        }, Self::SIZE)
    }
}

#[cfg(target_arch = "dcpu32")]
fn decode_error(error: Error) -> GpiError {
    if error == Error::Memory { GpiError::CAPACITY } else { GpiError::INVALID_PARAMETER }
}

#[cfg(any(target_arch = "dcpu32", test))]
fn decode(mut input: &[u8], codeset: LocaleCodeset) -> Result<String, Error> {
    let mut text = String::new();
    while !input.is_empty() {
        let (ch, consumed) = codeset.decode_first(input).ok_or(Error::Encoding)?;
        text.try_reserve(ch.len_utf8()).map_err(|_| Error::Memory)?;
        text.push(ch);
        input = &input[consumed..];
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_text_decodes_using_the_selected_codeset() {
        assert_eq!(decode("Шрифт".as_bytes(), LocaleCodeset::UTF8).unwrap(), "Шрифт");
        let cp1251 = LocaleCodeset::named(b"CP1251").unwrap();
        assert_eq!(decode(b"\xd8\xf0\xe8\xf4\xf2", cp1251).unwrap(), "Шрифт");
        assert_eq!(decode(b"\xd8\xf0\xe8\xf4\xf2", LocaleCodeset::UTF8), Err(Error::Encoding));
    }
}
