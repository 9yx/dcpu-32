use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi, Rop3};

use crate::{
    CaretShape, Class, ClassHandle, Error, Message, Name, Point, Rect, User, WindowHandle,
    MAX_CLASS_NAME_BYTES, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_SETFOCUS, WM_USER,
};

pub const EM_GETSEL: u32 = WM_USER;
pub const EM_SETSEL: u32 = WM_USER + 1;
pub const EM_GETMODIFY: u32 = WM_USER + 8;
pub const EM_SETMODIFY: u32 = WM_USER + 9;
pub const EM_LIMITTEXT: u32 = WM_USER + 21;
pub const EN_SETFOCUS: i32 = 0x0100;
pub const EN_KILLFOCUS: i32 = 0x0200;
pub const EN_CHANGE: i32 = 0x0300;
pub const EN_ERRSPACE: i32 = 0x0500;
pub const MAX_EDIT_BYTES: usize = 512;
const INSET: i32 = 2;

pub(crate) const EDIT_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"EDIT"),
    Class {
        procedure: edit_window_proc,
    },
);

#[derive(Clone, Copy)]
pub struct EditSpec<'a> {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub text: &'a [u8],
    pub visible: bool,
    pub id: u32,
}

pub(crate) struct Edit {
    pub(crate) text: Name<MAX_EDIT_BYTES>,
    id: u32,
    anchor: usize,
    cursor: usize,
    first: usize,
    cell: i32,
    limit: usize,
    modified: bool,
}

impl Edit {
    fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }

    fn x_at(&self, index: usize) -> i32 {
        INSET + (index as i32 - self.first as i32) * self.cell
    }

    fn index_at(&self, x: i32) -> usize {
        let distance = x.saturating_sub(INSET).saturating_add(self.cell / 2);
        (self.first as i32)
            .saturating_add(distance / self.cell)
            .clamp(0, self.text.len as i32) as usize
    }
}

impl User {
    pub fn create_edit(&mut self, spec: EditSpec<'_>) -> Result<WindowHandle, Error> {
        if !valid_text(spec.text) {
            return Err(Error::InvalidParameter);
        }
        if spec.text.len() > MAX_EDIT_BYTES {
            return Err(Error::Capacity);
        }
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let edit = Edit {
            text: Name::new(spec.text)?,
            id: spec.id,
            anchor: 0,
            cursor: 0,
            first: 0,
            cell: 8,
            limit: MAX_EDIT_BYTES,
            modified: false,
        };
        let handle =
            self.insert_window(Some(ClassHandle::EDIT), spec.parent, spec.rect, Name::EMPTY)?;
        self.window_mut(handle)?.edit = Some(edit);
        if spec.visible {
            self.show_window(handle, true)?;
        }
        Ok(handle)
    }

    fn edit(&self, handle: WindowHandle) -> Result<&Edit, Error> {
        self.window(handle)?
            .edit
            .as_ref()
            .ok_or(Error::InvalidWindow)
    }

    fn edit_mut(&mut self, handle: WindowHandle) -> Result<&mut Edit, Error> {
        self.window_mut(handle)?
            .edit
            .as_mut()
            .ok_or(Error::InvalidWindow)
    }

    pub(crate) fn set_edit_text(&mut self, handle: WindowHandle, text: &[u8]) -> Result<(), Error> {
        if !valid_text(text) {
            return Err(Error::InvalidParameter);
        }
        if text.len() > MAX_EDIT_BYTES {
            return Err(Error::Capacity);
        }
        let edit = self.edit_mut(handle)?;
        edit.text = Name::new(text)?;
        edit.anchor = 0;
        edit.cursor = 0;
        edit.first = 0;
        edit.modified = false;
        self.invalidate_rect(handle, None, true)
    }

    pub fn get_edit_selection(&self, handle: WindowHandle) -> Result<(u32, u32), Error> {
        let (start, end) = self.edit(handle)?.selection();
        Ok((start as u32, end as u32))
    }

    pub fn set_edit_selection(
        &mut self,
        handle: WindowHandle,
        anchor: u32,
        cursor: u32,
    ) -> Result<(), Error> {
        let edit = self.edit_mut(handle)?;
        let anchor = (anchor as usize).min(edit.text.len);
        let cursor = (cursor as usize).min(edit.text.len);
        if (edit.anchor, edit.cursor) != (anchor, cursor) {
            edit.anchor = anchor;
            edit.cursor = cursor;
            self.invalidate_rect(handle, None, true)?;
        }
        Ok(())
    }

    /// The safe native equivalent to sending EM_REPLACESEL with a string.
    pub fn replace_edit_selection(
        &mut self,
        handle: WindowHandle,
        text: &[u8],
    ) -> Result<bool, Error> {
        let (start, end) = self.edit(handle)?.selection();
        self.replace_edit_range(handle, start, end, text, false)
    }

    fn replace_edit_range(
        &mut self,
        handle: WindowHandle,
        start: usize,
        end: usize,
        text: &[u8],
        from_keyboard: bool,
    ) -> Result<bool, Error> {
        if !valid_text(text) {
            return Err(Error::InvalidParameter);
        }
        if start == end && text.is_empty() {
            return Ok(false);
        }
        let edit = self.edit_mut(handle)?;
        let old_len = edit.text.len;
        let remaining = old_len - (end - start);
        if text.len() > MAX_EDIT_BYTES - remaining {
            self.notify_edit(handle, EN_ERRSPACE);
            return Err(Error::Capacity);
        }
        let new_len = remaining + text.len();
        if from_keyboard && new_len > edit.limit && new_len > old_len {
            return Ok(false);
        }
        edit.text
            .bytes
            .copy_within(end..old_len, start + text.len());
        edit.text.bytes[start..start + text.len()].copy_from_slice(text);
        edit.text.len = new_len;
        edit.anchor = start + text.len();
        edit.cursor = edit.anchor;
        edit.modified = true;
        self.invalidate_rect(handle, None, true)?;
        self.notify_edit(handle, EN_CHANGE);
        Ok(true)
    }

    fn notify_edit(&mut self, handle: WindowHandle, notification: i32) {
        if let Ok(edit) = self.edit(handle) {
            self.notify_control(handle, edit.id, notification);
        }
    }

    fn dispatch_edit_message(
        &mut self,
        handle: WindowHandle,
        message: Message,
    ) -> Result<Option<i32>, Error> {
        let edit = self.edit(handle)?;
        let (start, end) = edit.selection();
        let cursor = edit.cursor;
        let len = edit.text.len;
        match message.id {
            EM_GETSEL => return Ok(Some((start | (end << 16)) as i32)),
            EM_SETSEL => {
                let packed = message.lparam as u32;
                if packed & 0xffff == 0xffff {
                    self.set_edit_selection(handle, cursor as u32, cursor as u32)?;
                } else {
                    self.set_edit_selection(handle, packed & 0xffff, packed >> 16)?;
                }
            }
            EM_GETMODIFY => return Ok(Some(i32::from(edit.modified))),
            EM_SETMODIFY => self.edit_mut(handle)?.modified = message.wparam != 0,
            EM_LIMITTEXT => {
                self.edit_mut(handle)?.limit = if message.wparam == 0 {
                    MAX_EDIT_BYTES
                } else {
                    (message.wparam as usize).min(MAX_EDIT_BYTES)
                }
            }
            WM_SETFOCUS | WM_KILLFOCUS => {
                if message.id == WM_KILLFOCUS {
                    self.destroy_owned_caret(handle);
                    if self.get_capture() == Some(handle) {
                        self.release_capture();
                    }
                }
                self.invalidate_rect(handle, None, true)?;
                self.notify_edit(
                    handle,
                    if message.id == WM_SETFOCUS {
                        EN_SETFOCUS
                    } else {
                        EN_KILLFOCUS
                    },
                );
            }
            WM_CHAR if self.is_window_enabled(handle) => match message.wparam {
                8 => {
                    let from = if start == end {
                        start.saturating_sub(1)
                    } else {
                        start
                    };
                    self.replace_edit_range(handle, from, end, b"", true)?;
                }
                0x20..=0xff if message.wparam != 0x7f => {
                    self.replace_edit_range(handle, start, end, &[message.wparam as u8], true)?;
                }
                _ => {}
            },
            WM_KEYDOWN if self.is_window_enabled(handle) => {
                let extend = message.modifiers.shift;
                let next = match message.wparam {
                    0x23 => len,
                    0x24 => 0,
                    0x25 if !extend && start != end => start,
                    0x25 => cursor.saturating_sub(1),
                    0x27 if !extend && start != end => end,
                    0x27 => (cursor + 1).min(len),
                    0x2e => {
                        let to = if start == end {
                            (end + 1).min(len)
                        } else {
                            end
                        };
                        self.replace_edit_range(handle, start, to, b"", true)?;
                        return Ok(Some(0));
                    }
                    _ => return Ok(None),
                };
                let anchor = if extend { edit.anchor } else { next };
                self.set_edit_selection(handle, anchor as u32, next as u32)?;
            }
            WM_LBUTTONDOWN if self.is_window_enabled(handle) => {
                let index = edit.index_at(message.client_point.x) as u32;
                self.set_focus(Some(handle))?;
                if self.is_window(handle) && self.get_focus() == Some(handle) {
                    self.set_capture(handle)?;
                    self.set_edit_selection(handle, index, index)?;
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if self.get_capture() == Some(handle) => {
                let index = edit.index_at(message.client_point.x) as u32;
                let anchor = edit.anchor as u32;
                self.set_edit_selection(handle, anchor, index)?;
                if message.id == WM_LBUTTONUP {
                    self.release_capture();
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    #[inline(never)]
    pub(crate) fn prepare_edit_paint(
        &mut self,
        handle: WindowHandle,
        gdi: &Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let font = gdi.text_metrics(dc)?;
        let cell = font.average_width.clamp(1, 4096) as i32;
        let width = self.get_client_rect(handle)?.right;
        let visible = ((width - 2 * INSET - 1) / cell).max(1) as usize;
        let edit = self.edit_mut(handle)?;
        edit.cell = cell;
        edit.first = edit
            .first
            .min(edit.cursor)
            .min(edit.text.len.saturating_sub(visible))
            .max(edit.cursor.saturating_sub(visible));
        let position = Point::new(edit.x_at(edit.cursor), INSET);
        if edit.anchor == edit.cursor && self.get_focus() == Some(handle) {
            let shape = CaretShape::Solid {
                width: 1,
                height: edit_height(font.height),
            };
            if self.caret_shape(handle) != Some(shape) {
                self.create_caret(handle, shape, gdi)?;
                self.show_caret(Some(handle));
            }
            self.set_caret_pos(position)?;
        } else {
            self.destroy_owned_caret(handle);
        }
        Ok(())
    }

    pub(crate) fn render_edit(
        &self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        damage: Rect,
    ) -> Result<(), dcpu32_gdi::Error> {
        let edit = self
            .window(handle)
            .ok()
            .and_then(|window| window.edit.as_ref())
            .unwrap();
        let text = edit.text.as_bytes();
        gdi.pat_blt(dc, damage, Rop3::WHITENESS)?;
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        let first = edit.first.min(text.len());
        let (mut start, mut end) = edit.selection();
        if self.get_focus() != Some(handle) {
            start = first;
            end = first;
        }
        start = start.max(first);
        end = end.max(start);
        for (from, until, selected) in [
            (first, start, false),
            (start, end, true),
            (end, text.len(), false),
        ] {
            if from < until {
                let x = edit.x_at(from);
                if selected {
                    let height = edit_height(gdi.text_metrics(dc)?.height);
                    gdi.pat_blt(
                        dc,
                        Rect::new(x, INSET, edit.x_at(until), INSET + height),
                        Rop3::BLACKNESS,
                    )?;
                }
                gdi.set_text_color(
                    dc,
                    if selected {
                        ColorRef::WHITE
                    } else {
                        ColorRef::BLACK
                    },
                )?;
                gdi.text_out(dc, Point::new(x, INSET), &text[from..until])?;
            }
        }
        Ok(())
    }
}

fn edit_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(handle) = message.window else {
        return 0;
    };
    match user.dispatch_edit_message(handle, message) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => 0,
    }
}

fn valid_text(text: &[u8]) -> bool {
    text.iter().all(|&byte| byte >= 0x20 && byte != 0x7f)
}

fn edit_height(height: u32) -> i32 {
    height.clamp(1, (i32::MAX - INSET) as u32) as i32
}
