use dcpu32_gdi::{BitmapHandle, BitmapInfo, Error, Gdi, Object};
use dcpu32_user::{EBADF, EBUSY, EINVAL, EIO, ENOSPC, EOVERFLOW};
use dcpu32_win_user::{Message, User, WM_RENDERFORMAT};

use super::{set_rendered_clipboard_data, OpenClipboard};

pub const CF_BITMAP: u32 = 2;
const SIGNATURE: &[u8; 4] = b"D32B";
const HEADER_BYTES: usize = SIGNATURE.len() + 6 * 4;

impl OpenClipboard {
    /// Publish an unselected bitmap. The source handle is released on success.
    pub fn set_clipboard_bitmap(
        &mut self, gdi: &mut Gdi<'_>, bitmap: BitmapHandle, scratch: &mut [u8],
    ) -> Result<(), u32> {
        self.set_clipboard_data(CF_BITMAP, bitmap_packet(gdi, bitmap, scratch)?)?;
        gdi.delete_object(Object::Bitmap(bitmap)).map_err(gdi_errno)
    }

    /// Create a caller-owned bitmap in the receiving GDI arena.
    pub fn get_clipboard_bitmap<'a>(
        &mut self, user: &mut User, gdi: &mut Gdi<'a>, storage: &'a mut [u8],
    ) -> Result<BitmapHandle, u32> {
        let length = self.get_clipboard_data(user, CF_BITMAP, storage)?;
        let packet = storage.get_mut(..length).ok_or(ENOSPC)?;
        let (header, pixels) = packet.split_at_mut_checked(HEADER_BYTES).ok_or(EINVAL)?;
        if &header[..SIGNATURE.len()] != SIGNATURE {
            return Err(EINVAL);
        }
        let [bitmap_type, width, height, width_bytes, planes, bits_per_pixel] = core::array::from_fn(|i| {
            let start = SIGNATURE.len() + i * 4;
            u32::from_le_bytes(header[start..start + 4].try_into().unwrap())
        });
        let info = BitmapInfo { bitmap_type, width, height, width_bytes, planes, bits_per_pixel };
        if info.packed_len().map_err(gdi_errno)? != pixels.len() {
            return Err(EINVAL);
        }
        gdi.create_packed_bitmap_indirect(info, pixels).map_err(gdi_errno)
    }
}

pub fn set_rendered_clipboard_bitmap(
    user: &mut User, message: Message, gdi: &mut Gdi<'_>, bitmap: BitmapHandle, scratch: &mut [u8],
) -> Result<(), u32> {
    if message.id != WM_RENDERFORMAT || message.wparam != CF_BITMAP {
        return Err(EINVAL);
    }
    set_rendered_clipboard_data(user, message, bitmap_packet(gdi, bitmap, scratch)?)?;
    gdi.delete_object(Object::Bitmap(bitmap)).map_err(gdi_errno)
}

fn bitmap_packet<'a>(gdi: &Gdi<'_>, bitmap: BitmapHandle, scratch: &'a mut [u8]) -> Result<&'a [u8], u32> {
    let info = gdi.bitmap_for_transfer(bitmap).map_err(gdi_errno)?;
    let length = HEADER_BYTES.checked_add(info.packed_len().map_err(gdi_errno)?).ok_or(EOVERFLOW)?;
    let packet = scratch.get_mut(..length).ok_or(ENOSPC)?;
    let (header, pixels) = packet.split_at_mut(HEADER_BYTES);
    header[..SIGNATURE.len()].copy_from_slice(SIGNATURE);
    gdi.get_object_bytes(Object::Bitmap(bitmap), &mut header[SIGNATURE.len()..]).map_err(gdi_errno)?;
    gdi.get_bitmap_bits(bitmap, pixels).map_err(gdi_errno)?;
    Ok(packet)
}

fn gdi_errno(error: Error) -> u32 {
    match error {
        Error::InvalidHandle => EBADF,
        Error::InvalidParameter => EINVAL,
        Error::InUse => EBUSY,
        Error::Capacity | Error::ScratchTooSmall => ENOSPC,
        Error::Overflow => EOVERFLOW,
        Error::Aborted => EIO,
    }
}
