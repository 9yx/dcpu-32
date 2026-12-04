use dcpu32_gdi::{metafile::MetafileHandle, Gdi};
use dcpu32_user::ninep::{USER_CLIPBOARD_PAINT_MAX, USER_CLIPBOARD_SCROLL_BYTES, USER_CLIPBOARD_SIZE_BYTES};
use dcpu32_win_user::{Error, PaintSession, User, WM_PAINTCLIPBOARD};

use super::{clipboard::clipboard_display_header, sent_messages};

/// Ask the owner to draw into an active viewer paint session.
pub fn paint_clipboard_display(
    user: &mut User, paint: &PaintSession, gdi: &mut Gdi<'_>, output: &mut [u8], scratch: &mut [u32],
) -> Result<(), Error> {
    if !user.is_paint_active(paint) {
        return Err(Error::InvalidParameter);
    }
    let viewer = user.session_window(paint.window())?;
    let capacity = output.len().min(USER_CLIPBOARD_PAINT_MAX);
    let mut request = [0; USER_CLIPBOARD_SIZE_BYTES];
    let (header, rectangle) = request.split_at_mut(USER_CLIPBOARD_SCROLL_BYTES);
    let parameter = (capacity as u32) << 1 | u32::from(paint.erase_background);
    header.copy_from_slice(&clipboard_display_header(viewer.id, WM_PAINTCLIPBOARD, parameter));
    let bounds = paint.rect;
    for (field, value) in rectangle.chunks_exact_mut(4).zip([bounds.left, bounds.top, bounds.right, bounds.bottom]) {
        field.copy_from_slice(&value.to_le_bytes());
    }
    let length = sent_messages::call_clipboard_paint(user, &request, &mut output[..capacity])?;
    if !user.is_paint_active(paint) {
        return Err(Error::InvalidParameter);
    }
    if length != 0 {
        gdi.play_metafile_bytes(paint.dc(), &output[..length], scratch)?;
    }
    Ok(())
}

/// Stage a drawing from the active WM_PAINTCLIPBOARD before returning or replying.
pub fn submit_clipboard_paint(user: &User, gdi: &Gdi<'_>, metafile: MetafileHandle) -> Result<(), Error> {
    let token = user.clipboard_paint_request().ok_or(Error::InvalidParameter)?;
    sent_messages::write_clipboard_paint(token, gdi.metafile_bytes(metafile)?)
}
