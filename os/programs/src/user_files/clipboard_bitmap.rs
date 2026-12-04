use dcpu32_gdi::{decode_bitmap_packet, BitmapHandle, Gdi, Object};
use dcpu32_user::{EINVAL, ENOSPC};
use dcpu32_win_user::{Message, User, WM_RENDERFORMAT};

use super::{clipboard::gdi_errno, set_rendered_clipboard_data, OpenClipboard};

pub const CF_BITMAP: u32 = 2;
pub const CF_DSPBITMAP: u32 = 0x82;

impl OpenClipboard {
    /// Publish an unselected bitmap. The source handle is released on success.
    pub fn set_clipboard_bitmap(
        &mut self, gdi: &mut Gdi<'_>, bitmap: BitmapHandle, scratch: &mut [u8],
    ) -> Result<(), u32> {
        self.set_clipboard_bitmap_format(CF_BITMAP, gdi, bitmap, scratch)
    }

    /// Publish an unselected bitmap as CF_BITMAP or CF_DSPBITMAP.
    pub fn set_clipboard_bitmap_format(
        &mut self, format: u32, gdi: &mut Gdi<'_>, bitmap: BitmapHandle, scratch: &mut [u8],
    ) -> Result<(), u32> {
        if !is_bitmap_format(format) {
            return Err(EINVAL);
        }
        self.set_clipboard_data(format, bitmap_packet(gdi, bitmap, scratch)?)?;
        gdi.delete_object(Object::Bitmap(bitmap)).map_err(gdi_errno)
    }

    /// Create a caller-owned bitmap in the receiving GDI arena.
    pub fn get_clipboard_bitmap<'a>(
        &mut self, user: &mut User, gdi: &mut Gdi<'a>, storage: &'a mut [u8],
    ) -> Result<BitmapHandle, u32> {
        self.get_clipboard_bitmap_format(user, CF_BITMAP, gdi, storage)
    }

    /// Create a caller-owned bitmap from CF_BITMAP or CF_DSPBITMAP.
    pub fn get_clipboard_bitmap_format<'a>(
        &mut self, user: &mut User, format: u32, gdi: &mut Gdi<'a>, storage: &'a mut [u8],
    ) -> Result<BitmapHandle, u32> {
        if !is_bitmap_format(format) {
            return Err(EINVAL);
        }
        let length = self.get_clipboard_data(user, format, storage)?;
        let packet = storage.get_mut(..length).ok_or(ENOSPC)?;
        let (info, bits) = decode_bitmap_packet(packet).map_err(gdi_errno)?;
        let offset = length - bits.len();
        gdi.create_packed_bitmap_indirect(info, &mut packet[offset..]).map_err(gdi_errno)
    }
}

/// Publish the bitmap requested by WM_RENDERFORMAT and release it on success.
pub fn set_rendered_clipboard_bitmap(
    user: &mut User, message: Message, gdi: &mut Gdi<'_>, bitmap: BitmapHandle, scratch: &mut [u8],
) -> Result<(), u32> {
    if message.id != WM_RENDERFORMAT || !is_bitmap_format(message.wparam) {
        return Err(EINVAL);
    }
    set_rendered_clipboard_data(user, message, bitmap_packet(gdi, bitmap, scratch)?)?;
    gdi.delete_object(Object::Bitmap(bitmap)).map_err(gdi_errno)
}

fn is_bitmap_format(format: u32) -> bool {
    matches!(format, CF_BITMAP | CF_DSPBITMAP)
}

fn bitmap_packet<'a>(gdi: &Gdi<'_>, bitmap: BitmapHandle, scratch: &'a mut [u8]) -> Result<&'a [u8], u32> {
    gdi.bitmap_for_transfer(bitmap).map_err(gdi_errno)?;
    gdi.encode_bitmap_packet(bitmap, scratch).map_err(gdi_errno)
}
