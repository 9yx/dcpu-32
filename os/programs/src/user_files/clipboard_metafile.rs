use dcpu32_gdi::{metafile::MetafileHandle, Gdi, MapMode};
use dcpu32_user::{EINVAL, ENOSPC};
use dcpu32_win_user::{Message, User, WM_RENDERFORMAT};

use super::{clipboard::gdi_errno, set_rendered_clipboard_data, OpenClipboard};

pub const CF_METAFILEPICT: u32 = 3;
pub const CF_DSPMETAFILEPICT: u32 = 0x83;
const SIGNATURE: &[u8; 4] = b"D32M";
const HEADER_BYTES: usize = SIGNATURE.len() + 3 * 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MetafilePicture {
    pub mapping_mode: MapMode,
    pub x_extent: i32,
    pub y_extent: i32,
    pub metafile: MetafileHandle,
}

impl OpenClipboard {
    /// Publish a metafile picture and return its source buffer on success.
    pub fn set_clipboard_metafile<'a>(
        &mut self, format: u32, gdi: &mut Gdi<'a>, picture: MetafilePicture, scratch: &mut [u8],
    ) -> Result<&'a mut [u8], u32> {
        check_format(format)?;
        self.set_clipboard_data(format, picture_packet(gdi, picture, scratch)?)?;
        gdi.delete_metafile(picture.metafile).map_err(gdi_errno)
    }

    /// Import the picture into the receiving GDI arena using caller-owned storage.
    pub fn get_clipboard_metafile<'a>(
        &mut self, user: &mut User, format: u32, gdi: &mut Gdi<'a>, storage: &'a mut [u8],
    ) -> Result<MetafilePicture, u32> {
        check_format(format)?;
        let length = self.get_clipboard_data(user, format, storage)?;
        let packet = storage.get_mut(..length).ok_or(ENOSPC)?;
        let (header, bits) = packet.split_at_mut_checked(HEADER_BYTES).ok_or(EINVAL)?;
        let (signature, fields) = header.split_at(SIGNATURE.len());
        if signature != SIGNATURE {
            return Err(EINVAL);
        }
        let mapping_mode = MapMode::from_code(u32::from_le_bytes(fields[..4].try_into().unwrap()))
            .map_err(gdi_errno)?;
        let x_extent = i32::from_le_bytes(fields[4..8].try_into().unwrap());
        let y_extent = i32::from_le_bytes(fields[8..].try_into().unwrap());
        let length = bits.len();
        let metafile = gdi.get_metafile(bits, length).map_err(gdi_errno)?;
        Ok(MetafilePicture { mapping_mode, x_extent, y_extent, metafile })
    }
}

/// Publish the requested picture from WM_RENDERFORMAT and recover its source buffer.
pub fn set_rendered_clipboard_metafile<'a>(
    user: &mut User, message: Message, gdi: &mut Gdi<'a>, picture: MetafilePicture, scratch: &mut [u8],
) -> Result<&'a mut [u8], u32> {
    if message.id != WM_RENDERFORMAT {
        return Err(EINVAL);
    }
    check_format(message.wparam)?;
    set_rendered_clipboard_data(user, message, picture_packet(gdi, picture, scratch)?)?;
    gdi.delete_metafile(picture.metafile).map_err(gdi_errno)
}

fn check_format(format: u32) -> Result<(), u32> {
    matches!(format, CF_METAFILEPICT | CF_DSPMETAFILEPICT).then_some(()).ok_or(EINVAL)
}

fn picture_packet<'a>(
    gdi: &Gdi<'_>, picture: MetafilePicture, scratch: &'a mut [u8],
) -> Result<&'a [u8], u32> {
    let bits = gdi.metafile_bytes(picture.metafile).map_err(gdi_errno)?;
    let (header, body) = scratch.split_at_mut_checked(HEADER_BYTES).ok_or(ENOSPC)?;
    let output = body.get_mut(..bits.len()).ok_or(ENOSPC)?;
    header[..4].copy_from_slice(SIGNATURE);
    header[4..8].copy_from_slice(&(picture.mapping_mode as u32).to_le_bytes());
    header[8..12].copy_from_slice(&picture.x_extent.to_le_bytes());
    header[12..].copy_from_slice(&picture.y_extent.to_le_bytes());
    output.copy_from_slice(bits);
    Ok(&scratch[..HEADER_BYTES + bits.len()])
}
