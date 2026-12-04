use dcpu32_gdi::{font::FontMetrics, BackgroundMode, BrushHandle, ColorRef, DcHandle, FontHandle, Gdi, MapMode, Rop3};

use crate::{
    CaretShape, Class, ClassHandle, Error, Message, Name, Point, Rect, ScrollOrientation, User, WindowHandle,
    MAX_CLASS_NAME_BYTES, WM_CHAR, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MOUSEMOVE, WM_RBUTTONUP, WM_SETFOCUS, WM_USER,
};
use crate::messages::ScrollKeyRepeat;

mod rows;
use rows::{EditRow, RowLayout, SOFT_BREAK};

pub const ES_AUTOVSCROLL: u32 = 0x40;
pub const ES_AUTOHSCROLL: u32 = 0x80;
pub const ES_MULTILINE: u32 = 4;
pub const ES_LEFT: u32 = 0;
pub const ES_CENTER: u32 = 1;
pub const ES_RIGHT: u32 = 2;
pub(crate) const ES_ALIGNMENT: u32 = ES_CENTER | ES_RIGHT;
pub const EM_LINELENGTH: u32 = WM_USER + 17;
pub const EM_SETFONT: u32 = WM_USER + 19;
pub const EM_GETLINECOUNT: u32 = WM_USER + 10;
pub const EM_LINEINDEX: u32 = WM_USER + 11;
pub const ES_NOHIDESEL: u32 = 0x0100;
pub(crate) const EDIT_WINDOW_STYLES: u32 =
    ES_ALIGNMENT | ES_MULTILINE | ES_AUTOVSCROLL | ES_AUTOHSCROLL | ES_NOHIDESEL;
pub const EM_GETSEL: u32 = WM_USER;
pub const EM_SETSEL: u32 = WM_USER + 1;
pub const EM_GETMODIFY: u32 = WM_USER + 8;
pub const EM_SETMODIFY: u32 = WM_USER + 9;
pub const EM_LIMITTEXT: u32 = WM_USER + 21;
pub const EM_CANUNDO: u32 = WM_USER + 22;
pub const EM_UNDO: u32 = WM_USER + 23;
pub const EM_FMTLINES: u32 = WM_USER + 24;
pub const EM_SETCOLOR: u32 = WM_USER + 25;
pub const EN_HSCROLL: i32 = 0x0601;
pub const EN_VSCROLL: i32 = 0x0602;
pub const EN_SETFOCUS: i32 = 0x0100;
pub const EN_KILLFOCUS: i32 = 0x0200;
pub const EN_CHANGE: i32 = 0x0300;
pub const EN_ERRSPACE: i32 = 0x0500;
pub const MAX_EDIT_BYTES: usize = 512;


pub(crate) const EDIT_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"EDIT"),
    Class {
        procedure: |user, message| user.dispatch_builtin_class(ClassHandle::EDIT, edit_window_proc, message),
    },
);

#[derive(Clone, Copy)]
pub struct EditClipboard {
    /// Transfer NUL-terminated ANSI text. Read returns the complete byte count.
    pub read: fn(&mut User, WindowHandle, &mut [u8]) -> Result<usize, Error>,
    pub write: fn(&mut User, WindowHandle, &[u8]) -> Result<(), Error>,
}

#[derive(Clone, Copy)]
pub struct EditSpec<'a> {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub text: &'a [u8],
    pub visible: bool,
    pub id: u32,
}

#[derive(Clone, Copy)]
struct EditUndo {
    start: usize,
    inserted: usize,
    removed: Name<MAX_EDIT_BYTES>,
}

#[derive(Clone, Copy)]
struct EditFormatting {
    rect: Rect,
    columns: usize,
    rows: i32,
}

pub(crate) struct Edit {
    pub(crate) text: Name<MAX_EDIT_BYTES>,
    undo: Option<EditUndo>,
    formatting: Option<EditFormatting>,
    font: FontHandle,
    resize_for_font: bool,
    text_color: Option<ColorRef>,
    background_color: Option<ColorRef>,
    anchor: usize,
    cursor: usize,
    first: usize,
    explicit_column_scroll: bool,
    top_line: usize,
    pub(crate) auto_vscroll: bool,
    pub(crate) auto_hscroll: bool,
    pub(crate) alignment: u32,
    cell: i32,
    line_height: i32,
    limit: usize,
    modified: bool,
    pub(crate) multiline: bool,
    pub(crate) no_hide_selection: bool,
    pub(crate) redraw: bool,
}

impl Edit {
    pub(crate) fn validate_style(&self, style: u32) -> Result<(), Error> {
        if style & ES_ALIGNMENT == ES_ALIGNMENT || !valid_text(self.text.as_bytes(), style & ES_MULTILINE != 0) {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    fn font_line_height(&self, font: FontMetrics) -> i32 {
        let leading = if self.multiline { font.external_leading } else { 0 };
        font.height.saturating_add(leading).clamp(1, i32::MAX as u32) as i32
    }

    fn layout(&self, rect: Rect, lead_bytes: crate::OemLeadBytes) -> RowLayout {
        RowLayout {
            columns: (self.multiline && !self.auto_hscroll).then(|| self.visible_columns(rect).max(1)),
            lead_bytes,
        }
    }

    fn lines(&self, layout: RowLayout) -> impl Iterator<Item = EditRow> + '_ {
        layout.rows(self.text.as_bytes())
    }

    fn line_number(&self, layout: RowLayout, index: usize) -> usize {
        self.lines(layout).take_while(|line| line.next <= index).count()
    }

    fn visible_top_line(&self, layout: RowLayout) -> usize {
        if layout.columns.is_some() {
            self.top_line.min(self.lines(layout).count().saturating_sub(1))
        } else {
            self.top_line
        }
    }

    fn character_width(&self, user: &User, index: usize) -> usize {
        1 + usize::from(user.is_two_byte_char_prefix(u32::from(self.text.as_bytes()[index])))
    }

    fn character_start(&self, user: &User, index: usize) -> usize {
        if !user.sys_has_kanji() { return index; }
        let bytes = self.text.as_bytes();
        let mut start = if self.multiline {
            bytes[..index].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1)
        } else { 0 };
        while start < index {
            let next = start + self.character_width(user, start);
            if next > index { break; }
            start = next;
        }
        start
    }

    fn previous_character(&self, user: &User, index: usize) -> usize {
        let before = &self.text.as_bytes()[..index];
        if self.multiline && before.ends_with(SOFT_BREAK) {
            index - SOFT_BREAK.len()
        } else if before.ends_with(b"\r\n") {
            index - 2
        } else {
            self.character_start(user, index.saturating_sub(1))
        }
    }

    fn next_character(&self, user: &User, index: usize) -> usize {
        let after = &self.text.as_bytes()[index..];
        if self.multiline && after.starts_with(SOFT_BREAK) {
            index + SOFT_BREAK.len()
        } else if after.starts_with(b"\r\n") {
            index + 2
        } else {
            if index == self.text.len { return index; }
            let start = self.character_start(user, index);
            let width = self.character_width(user, start);
            let after_first = &self.text.as_bytes()[start + 1..];
            if self.multiline && (after_first.starts_with(b"\r\n") || after_first.starts_with(SOFT_BREAK)) {
                start + 1
            } else {
                (start + width).min(self.text.len)
            }
        }
    }

    fn line_key_position(&self, layout: RowLayout, key: u32) -> usize {
        let row = self.line_number(layout, self.cursor);
        let line = self.lines(layout).nth(row).expect("caret belongs to a line");
        match key {
            0x23 => line.end,
            0x24 => line.start,
            _ => {
                let target = if key == 0x26 { row.saturating_sub(1) } else { row + 1 };
                let column = self.cursor.min(line.end) - line.start;
                self.lines(layout).nth(target).map_or(self.cursor, |next| {
                    (next.start + column).min(next.end)
                })
            }
        }
    }

    fn selection(&self) -> (usize, usize) {
        (self.anchor.min(self.cursor), self.anchor.max(self.cursor))
    }

    fn x_at(&self, index: usize) -> i32 {
        (index as i32 - self.first as i32) * self.cell
    }

    fn visible_columns(&self, rect: Rect) -> usize {
        if let Some(formatting) = self.formatting {
            return formatting.columns;
        }
        let width = i64::from(rect.right) - i64::from(rect.left) - 1;
        (width / i64::from(self.cell)).max(0) as usize
    }

    fn visible_rows(&self, rect: Rect) -> i32 {
        self.formatting.map_or_else(
            || (rect.bottom.saturating_sub(rect.top) / self.line_height).max(1),
            |formatting| formatting.rows,
        )
    }

    fn max_first_column(&self, layout: RowLayout) -> usize {
        let columns = if self.multiline {
            self.lines(layout).map(|line| line.len()).max().unwrap_or(0)
        } else {
            self.text.len
        };
        columns.saturating_sub(1)
    }

    fn scroll_origin(&self, axis: ScrollOrientation) -> usize {
        match axis {
            ScrollOrientation::Horizontal => self.first,
            ScrollOrientation::Vertical => self.top_line,
        }
    }

    fn reveal_column(&mut self, rect: Rect, layout: RowLayout, column: usize) {
        let visible = self.visible_columns(rect);
        let margin = visible / 3;
        // USER.495 and USER.496 keep a third of the width from the crossed edge.
        if column < self.first {
            self.first = column.saturating_sub(margin);
        } else if self.auto_hscroll && column - self.first > visible {
            self.first = column - (visible - margin);
        }
        self.first = self.first.min(self.max_first_column(layout));
    }

    fn row_origin(&self, rect: Rect, line: &EditRow) -> (usize, i32) {
        if self.alignment == ES_LEFT {
            return (line.start + self.first, rect.left);
        }
        // OEM 11:1140 measures through the next row start, including the delimiter
        // or the terminal NUL. Aligned drawing starts at the beginning of the row.
        let spare = rect.right.saturating_sub(rect.left).saturating_sub((line.next - line.start) as i32 * self.cell);
        let offset = if self.alignment == ES_CENTER { spare / 2 } else { spare };
        (line.start, rect.left.saturating_add(offset))
    }

    fn for_visible_rows(
        &self,
        rect: Rect,
        lead_bytes: crate::OemLeadBytes,
        mut visit: impl FnMut(usize, usize, Point) -> Result<(), dcpu32_gdi::Error>,
    ) -> Result<(), dcpu32_gdi::Error> {
        if !self.multiline {
            return visit(self.first.min(self.text.len), self.text.len, Point::new(rect.left, rect.top));
        }
        let layout = self.layout(rect, lead_bytes);
        for (start, end, origin) in self.multiline_display_rows(
            rect, layout, self.text.as_bytes(), self.visible_top_line(layout),
        ) {
            visit(start, end, origin)?;
        }
        Ok(())
    }

    fn multiline_display_rows<'a>(
        &'a self, rect: Rect, layout: RowLayout, text: &'a [u8], top: usize,
    ) -> impl Iterator<Item = (usize, usize, Point)> + 'a {
        let rows = self.formatting.map_or(usize::MAX, |formatting| formatting.rows as usize);
        layout.rows(text).skip(top).take(rows).enumerate()
            .map(move |(row, line)| {
                let (first, x) = self.row_origin(rect, &line);
                let y = rect.top.saturating_add((row as i32).saturating_mul(self.line_height));
                (first.min(line.end), line.end, Point::new(x, y))
            })
            .take_while(move |(_, _, origin)| origin.y < rect.bottom)
    }

    #[inline(never)]
    fn replacement_damage(
        &self, rect: Rect, layout: RowLayout, old_text: &[u8], old_selection: (usize, usize),
    ) -> Option<Rect> {
        let top = self.visible_top_line(layout);
        let mut before = self.multiline_display_rows(rect, layout, old_text, top);
        let mut after = self.multiline_display_rows(rect, layout, self.text.as_bytes(), top);
        let old_caret = (old_selection.0 == old_selection.1).then(|| {
            layout.rows(old_text).take_while(|row| row.next <= old_selection.0).count()
        });
        let selection = self.selection();
        let caret = (selection.0 == selection.1).then(|| self.line_number(layout, self.cursor));
        let mut damage: Option<Rect> = None;
        for row in top.. {
            let old = before.next();
            let new = after.next();
            let y = match (old, new) {
                (Some((from, end, origin)), Some((next_from, next_end, next_origin))) => {
                    if old_caret != Some(row) && caret != Some(row)
                        && origin == next_origin
                        && old_text[from..end] == self.text.as_bytes()[next_from..next_end]
                        && self.selection_rect(from, end, origin, old_selection)
                            == self.selection_rect(next_from, next_end, next_origin, selection)
                    {
                        continue;
                    }
                    origin.y
                }
                (Some((_, _, origin)), None) | (None, Some((_, _, origin))) => origin.y,
                (None, None) => break,
            };
            let bottom = y.saturating_add(self.line_height).min(rect.bottom);
            match damage.as_mut() {
                Some(bounds) => bounds.bottom = bottom,
                None => damage = Some(Rect::new(rect.left, y, rect.right, bottom)),
            }
        }
        damage
    }

    fn selection_rect(&self, from: usize, to: usize, origin: Point, selection: (usize, usize)) -> Rect {
        let x = |index: usize| origin.x.saturating_add((index.clamp(from, to) - from) as i32 * self.cell);
        Rect::new(x(selection.0), origin.y, x(selection.1), origin.y.saturating_add(self.line_height))
    }

    fn cursor_point(&self, rect: Rect, layout: RowLayout) -> Result<Point, Error> {
        if self.multiline {
            let row = self.line_number(layout, self.cursor);
            let line = self.lines(layout).nth(row).ok_or(Error::InvalidParameter)?;
            let (first, origin) = self.row_origin(rect, &line);
            let x = origin.saturating_add((self.cursor.min(line.end) as i32 - first as i32) * self.cell);
            Ok(Point::new(x,
                rect.top.saturating_add((row as i32 - self.visible_top_line(layout) as i32).saturating_mul(self.line_height))))
        } else {
            Ok(Point::new(rect.left + self.x_at(self.cursor), rect.top))
        }
    }

    fn index_at(&self, user: &User, point: Point, rect: Rect) -> usize {
        // USER.506 rounds to the nearest character boundary before mapping the point.
        let x = point.x.saturating_add(self.cell / 2);
        let index = if self.multiline {
            let layout = self.layout(rect, user.oem_lead_bytes);
            let row = point.y.saturating_sub(rect.top).div_euclid(self.line_height)
                .saturating_add(self.visible_top_line(layout) as i32);
            if row < 0 { return 0; }
            self.lines(layout).nth(row as usize).map_or(self.text.len, |line| {
                let (first, origin) = self.row_origin(rect, &line);
                (first + (x.saturating_sub(origin).max(0) / self.cell) as usize).min(line.end)
            })
        } else {
            (self.first as i32).saturating_add(x.saturating_sub(rect.left).div_euclid(self.cell))
                .clamp(0, self.text.len as i32) as usize
        };
        self.character_start(user, index)
    }
}

impl User {
    /// Install the application port that yields and imports posted input for EDIT.
    pub const fn with_edit_input_yield(mut self, yield_and_import: fn(&mut Self) -> Result<(), Error>) -> Self {
        self.edit_input_yield = Some(yield_and_import);
        self
    }

    pub const fn with_edit_clipboard(mut self, clipboard: EditClipboard) -> Self {
        self.edit_clipboard = Some(clipboard);
        self
    }

    #[inline(never)]
    fn edit_clipboard_message(
        &mut self, handle: WindowHandle, id: u32, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let clipboard = self.edit_clipboard.ok_or(Error::Unsupported)?;
        let edit = self.edit(handle)?;
        let before = edit.text;
        let selection = edit.selection();
        let (start, end) = selection;
        let mut bytes = [0; MAX_EDIT_BYTES + 1];
        let length = if id == crate::WM_PASTE {
            let size = (clipboard.read)(self, handle, &mut bytes)?;
            let data = bytes.get(..size).ok_or(Error::Capacity)?;
            data.iter().position(|&b| b == 0).ok_or(Error::InvalidParameter)?
        } else {
            bytes[..end - start].copy_from_slice(&before.as_bytes()[start..end]);
            (clipboard.write)(self, handle, &bytes[..end - start + 1])?;
            if id == crate::WM_COPY { return Ok(()); }
            0
        };

        // Rendering delayed data and notifying clipboard owners can call into EDIT.
        let edit = self.edit(handle)?;
        if edit.text.as_bytes() != before.as_bytes() || edit.selection() != selection {
            return Ok(());
        }
        if id == crate::WM_PASTE {
            let data = &bytes[..length];
            // CF_TEXT also accepts a bare LF as a line ending.
            let data = if edit.multiline { data } else { data.split(|&byte| byte == b'\n').next().unwrap_or_default() };
            self.replace_edit_selection_impl(handle, data, display)?;
        } else if !self.replace_edit_range(handle, start, end, &[], false, display)? {
            self.edit_mut(handle)?.modified = true;
        }
        Ok(())
    }

    pub fn create_edit(&mut self, spec: EditSpec<'_>) -> Result<WindowHandle, Error> {
        let handle = self.insert_edit(spec, ES_AUTOHSCROLL)?;
        self.finish_control_creation(handle, spec.text, spec.visible, &[])
    }

    pub(crate) fn insert_edit(&mut self, spec: EditSpec<'_>, styles: u32) -> Result<WindowHandle, Error> {
        let multiline = styles & ES_MULTILINE != 0;
        if !valid_text(spec.text, multiline) {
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
            undo: None,
            formatting: None,
            font: FontHandle::SYSTEM,
            resize_for_font: false,
            text_color: None,
            background_color: None,
            anchor: 0,
            cursor: 0,
            first: 0,
            explicit_column_scroll: false,
            top_line: 0,
            auto_vscroll: styles & ES_AUTOVSCROLL != 0,
            auto_hscroll: styles & ES_AUTOHSCROLL != 0,
            alignment: styles & ES_ALIGNMENT,
            cell: 8,
            line_height: 15,
            limit: MAX_EDIT_BYTES,
            modified: false,
            multiline,
            no_hide_selection: styles & ES_NOHIDESEL != 0,
            redraw: true,
        };
        let handle =
            self.insert_window(Some(ClassHandle::EDIT), spec.parent, spec.rect, Name::EMPTY)?;
        let default_procedure = self.builtin_class_procedure_override(ClassHandle::EDIT).is_none();
        let window = self.window_mut(handle)?;
        window.frame_style = styles & (crate::WS_BORDER | crate::WS_HSCROLL | crate::WS_VSCROLL);
        window.style_metadata = styles & crate::windows::WINDOW_CLIP_STYLES;
        window.sync_frame_scrollbars();
        window.control_id = Some(spec.id);
        window.edit = Some(edit);
        window.procedure_on_display = default_procedure.then_some(edit_window_proc_on_display);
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

    pub(crate) fn apply_edit_style(&mut self, handle: WindowHandle, style: u32) -> Result<(), Error> {
        let edit = self.edit_mut(handle)?;
        edit.alignment = style & ES_ALIGNMENT;
        edit.auto_vscroll = style & ES_AUTOVSCROLL != 0;
        edit.auto_hscroll = style & ES_AUTOHSCROLL != 0;
        edit.no_hide_selection = style & ES_NOHIDESEL != 0;
        let multiline = style & ES_MULTILINE != 0;
        if edit.multiline != multiline {
            edit.multiline = multiline;
            edit.formatting = None;
            edit.undo = None;
        }
        if !multiline {
            edit.top_line = 0;
        }
        if !edit.auto_hscroll || edit.alignment != ES_LEFT {
            edit.first = 0;
        }
        self.reveal_edit_cursor(handle)?;
        self.invalidate_rect(handle, None, true)
    }

    pub(crate) fn edit_control_colors(&self, handle: WindowHandle) -> Option<(ColorRef, ColorRef)> {
        let edit = self.edit(handle).ok()?;
        Some((
            edit.text_color.unwrap_or_else(|| self.get_sys_color(crate::COLOR_WINDOWTEXT)),
            edit.background_color.unwrap_or_else(|| self.get_sys_color(crate::COLOR_WINDOW)),
        ))
    }

    pub(crate) fn set_edit_text(&mut self, handle: WindowHandle, text: &[u8]) -> Result<(), Error> {
        if !valid_text(text, self.edit(handle)?.multiline) {
            return Err(Error::InvalidParameter);
        }
        if text.len() > MAX_EDIT_BYTES {
            return Err(Error::Capacity);
        }
        let edit = self.edit_mut(handle)?;
        edit.text = Name::new(text)?;
        edit.undo = None;
        if edit.multiline {
            RowLayout::remove_breaks(&mut edit.text);
        }
        edit.anchor = 0;
        edit.cursor = 0;
        edit.first = 0;
        edit.explicit_column_scroll = false;
        edit.top_line = 0;
        edit.modified = false;
        self.sync_edit_scroll_thumb(handle)?;
        self.invalidate_rect(handle, None, true)
    }

    fn format_edit_lines(&mut self, handle: WindowHandle, add: bool) -> Result<i32, Error> {
        let layout = self.edit_line_layout(handle)?;
        let edit = self.edit_mut(handle)?;
        let old_len = edit.text.len;
        if add {
            let Some(text) = layout.format_breaks(edit.text.as_bytes()) else {
                return Ok(0);
            };
            edit.text = text;
        } else {
            RowLayout::remove_breaks(&mut edit.text);
        }
        if edit.text.len != old_len {
            edit.undo = None;
            edit.anchor = edit.anchor.min(edit.text.len);
            edit.cursor = edit.cursor.min(edit.text.len);
            edit.top_line = edit.visible_top_line(layout);
            self.sync_edit_scroll_thumb(handle)?;
            self.invalidate_rect(handle, None, true)?;
        }
        Ok(i32::from(add))
    }

    /// Native EM_GETLINE. The output slice supplies the capacity in bytes.
    pub fn get_edit_line(&self, handle: WindowHandle, row: u32, output: &mut [u8]) -> Result<usize, Error> {
        let edit = self.edit(handle)?;
        if !edit.multiline { return Ok(0); }
        let Some(line) = edit.lines(self.edit_line_layout(handle)?).nth(row as usize) else { return Ok(0) };
        let count = line.len().min(output.len());
        output[..count].copy_from_slice(&edit.text.as_bytes()[line.start..line.start + count]);
        Ok(count)
    }

    /// Native EM_GETRECT in client coordinates, using the last selected display font.
    pub fn get_edit_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        let edit = self.edit(handle)?;
        if let Some(formatting) = edit.formatting {
            return Ok(formatting.rect);
        }
        self.default_edit_rect(handle)
    }

    fn default_edit_rect(&self, handle: WindowHandle) -> Result<Rect, Error> {
        let edit = self.edit(handle)?;
        let client = self.get_client_rect(handle)?;
        let (left, top) = if self.window(handle)?.frame_style & crate::WS_BORDER != 0 {
            (edit.cell / 2 - 1, edit.line_height / 4 - 1)
        } else {
            (0, 0)
        };
        let columns = client.right.saturating_sub(2 * left).max(0) / edit.cell;
        Ok(Rect::new(left, top, (columns * edit.cell).saturating_add(left).saturating_add(1),
            if edit.multiline { client.bottom.saturating_sub(top).max(top) } else { top.saturating_add(edit.line_height) }))
    }

    /// Native EM_SETRECT (show) or EM_SETRECTNP (geometry only).
    pub fn set_edit_rect(&mut self, handle: WindowHandle, rect: Rect, show: bool) -> Result<(), Error> {
        let previous = self.get_edit_rect(handle)?;
        let edit = self.edit_mut(handle)?;
        if !edit.multiline {
            return Err(Error::InvalidParameter);
        }
        // OEM 11:0279 copies the rectangle but retains the viewport dimensions from WM_SIZE.
        edit.formatting = Some(EditFormatting {
            rect,
            columns: edit.visible_columns(previous),
            rows: edit.visible_rows(previous),
        });
        edit.resize_for_font = false;
        if show {
            self.show_window(handle, true)?;
            if self.is_window(handle) {
                self.invalidate_rect(handle, None, true)?;
            }
        }
        Ok(())
    }

    fn edit_line_layout(&self, handle: WindowHandle) -> Result<RowLayout, Error> {
        Ok(self.edit(handle)?.layout(self.get_edit_rect(handle)?, self.oem_lead_bytes))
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
        self.set_edit_selection_impl(handle, anchor, cursor, true)
    }

    fn apply_edit_input_selection(
        &mut self,
        handle: WindowHandle,
        anchor: u32,
        cursor: u32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        if let Some((gdi, dc)) = display {
            self.set_edit_selection_on_display(handle, anchor, cursor, gdi, dc)
        } else {
            self.set_edit_selection(handle, anchor, cursor)
        }
    }

    /// Apply a selection and draw it before returning when the client can be painted.
    #[inline(never)]
    pub fn set_edit_selection_on_display(
        &mut self,
        handle: WindowHandle,
        anchor: u32,
        cursor: u32,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let edit = self.edit(handle)?;
        let before = (edit.anchor, edit.cursor);
        let previous_selection = edit.selection();
        let viewport = (edit.first, edit.top_line);
        let current_pixels = !self.window(handle)?.non_client_dirty
            && self.get_update_rect(handle)?.is_none();
        self.set_edit_selection(handle, anchor, cursor)?;
        let window = self.window(handle)?;
        let edit = self.edit(handle)?;
        if before != (edit.anchor, edit.cursor) && edit.redraw
            && window.paint_session.is_none() && !window.non_client_painting
            && self.is_window_content_displayed(handle)
        {
            let next_selection = edit.selection();
            let can_invert = current_pixels && (edit.first, edit.top_line) == viewport
                && !edit.resize_for_font
                && (self.get_focus() == Some(handle) || edit.no_hide_selection)
                && measure_edit_font(gdi, dc, edit.font).is_ok_and(|font| {
                    edit.cell == font.average_width.clamp(1, 4096) as i32
                        && edit.line_height == edit.font_line_height(font)
                });
            if can_invert && self.with_caret_hidden_on_display(handle, gdi, dc, |user, gdi, dc| {
                user.prepare_edit_caret(handle, gdi)?;
                user.invert_edit_selection_change(handle, previous_selection, next_selection, gdi, dc)
            }).is_ok()
            {
                self.validate_rect(handle, None)?;
            } else {
                self.paint(handle, gdi, dc, |_, _, _| Ok(()))?;
            }
            self.display_redraw = true;
        }
        Ok(())
    }

    // Keep the visible region workspace out of selection dispatch and caret preparation.
    #[inline(never)]
    fn invert_edit_selection_change(
        &self, handle: WindowHandle, before: (usize, usize), after: (usize, usize),
        gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<(), Error> {
        let edit = self.edit(handle)?;
        let rect = self.get_edit_rect(handle)?;
        let origin = self.client_to_screen(handle, Point::default())?;
        let visible = self.visible_region(handle)?;
        // Alternating intervals between sorted endpoints give the symmetric difference.
        let mut ends = [before.0, before.1, after.0, after.1];
        ends.sort_unstable();
        crate::paint::with_client_dc(gdi, dc, origin, &visible, |gdi, dc| {
            gdi.intersect_clip_rect(dc, rect)?;
            edit.for_visible_rows(rect, self.oem_lead_bytes, |from, to, origin| {
                for [start, end] in ends.as_chunks::<2>().0 {
                    let span = edit.selection_rect(from, to, origin, (*start, *end));
                    if !span.is_empty() {
                        gdi.pat_blt(dc, span, Rop3::DSTINVERT)?;
                    }
                }
                Ok(())
            })
        })?;
        Ok(())
    }

    fn set_edit_selection_impl(
        &mut self, handle: WindowHandle, anchor: u32, cursor: u32, reveal: bool,
    ) -> Result<(), Error> {
        let edit = self.edit_mut(handle)?;
        let anchor = (anchor as usize).min(edit.text.len);
        let cursor = (cursor as usize).min(edit.text.len);
        if (edit.anchor, edit.cursor) != (anchor, cursor) {
            edit.anchor = anchor;
            edit.cursor = cursor;
            if reveal {
                self.reveal_edit_cursor(handle)?;
            }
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
        self.replace_edit_selection_impl(handle, text, None)
    }

    pub fn replace_edit_selection_on_display(
        &mut self, handle: WindowHandle, text: &[u8], gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Result<bool, Error> {
        self.replace_edit_selection_impl(handle, text, Some((gdi, dc)))
    }

    #[inline(never)]
    fn replace_edit_selection_impl(
        &mut self, handle: WindowHandle, text: &[u8], display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if text.contains(&0) {
            return Err(Error::InvalidParameter);
        }
        let edit = self.edit(handle)?;
        let (start, end) = edit.selection();
        let text = if edit.multiline { text } else { text.split(|&byte| byte == b'\r').next().unwrap_or_default() };
        let remaining = edit.text.len - (end - start);
        let within_limit = edit.multiline || remaining.saturating_add(text.len()) <= edit.limit;
        if !within_limit {
            if let Some(beep) = self.message_beep {
                beep(0);
            }
        } else if self.replace_edit_range(handle, start, end, text, false, display)? {
            return Ok(true);
        }
        self.edit_mut(handle)?.modified = true;
        Ok(false)
    }

    fn replace_edit_range(
        &mut self,
        handle: WindowHandle,
        start: usize,
        end: usize,
        text: &[u8],
        from_keyboard: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if !valid_text(text, self.edit(handle)?.multiline) {
            return Err(Error::InvalidParameter);
        }
        if start == end && text.is_empty() {
            return Ok(false);
        }
        let layout = self.edit_line_layout(handle)?;
        let edit = self.edit(handle)?;
        let old_len = edit.text.len;
        let remaining = old_len - (end - start);
        if text.len() > MAX_EDIT_BYTES - remaining {
            self.notify_control(handle, EN_ERRSPACE);
            return Err(Error::Capacity);
        }
        let new_len = remaining + text.len();
        if from_keyboard && new_len > edit.limit && new_len > old_len {
            return Ok(false);
        }
        self.apply_edit_replacement(handle, layout, start..end, text, false, display)?;
        Ok(true)
    }

    #[inline(never)]
    fn apply_edit_replacement(
        &mut self,
        handle: WindowHandle,
        layout: RowLayout,
        range: core::ops::Range<usize>,
        text: &[u8],
        select_replacement: bool,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let edit = self.edit_mut(handle)?;
        let start = range.start;
        let multiline = edit.multiline;
        let before = multiline.then(|| (
            edit.text, edit.selection(), (edit.first, edit.visible_top_line(layout)),
        ));
        if multiline {
            edit.undo = Some(EditUndo {
                start,
                inserted: text.len(),
                removed: Name::new(&edit.text.as_bytes()[range.clone()])?,
            });
        }
        let old_len = edit.text.len;
        let replacement_end = start + text.len();
        edit.text
            .bytes
            .copy_within(range.end..old_len, replacement_end);
        edit.text.bytes[start..replacement_end].copy_from_slice(text);
        edit.text.len = old_len - range.len() + text.len();
        if multiline {
            edit.top_line = edit.top_line.min(edit.lines(layout).count().saturating_sub(2));
        }
        edit.cursor = replacement_end;
        edit.anchor = if select_replacement { start } else { edit.cursor };
        edit.modified = true;
        self.reveal_edit_cursor(handle)?;
        let edit = self.edit(handle)?;
        match before {
            Some((old_text, old_selection, viewport))
                if !edit.resize_for_font && viewport == (edit.first, edit.visible_top_line(layout)) =>
            {
                let rect = self.get_edit_rect(handle)?;
                if let Some(damage) = edit.replacement_damage(rect, layout, old_text.as_bytes(), old_selection) {
                    self.invalidate_rect_or_client(handle, damage);
                }
            }
            _ => self.invalidate_rect(handle, None, true)?,
        }
        self.notify_control(handle, EN_CHANGE);
        if let (true, Some((gdi, dc))) = (multiline, display) {
            self.paint_edit_replacement(handle, gdi, dc);
        }
        Ok(())
    }

    #[inline(never)]
    fn paint_edit_replacement(&mut self, handle: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle) {
        if self.edit(handle).is_ok_and(|edit| edit.redraw)
            && self.is_window_content_displayed(handle)
            && self.get_update_rect(handle).is_ok_and(|rect| rect.is_some())
            && self.window(handle).is_ok_and(|window| window.paint_session.is_none() && !window.non_client_painting)
            && self.with_caret_hidden_on_display(handle, gdi, dc, |user, gdi, dc| {
                user.paint(handle, gdi, dc, |_, _, _| Ok(()))
            }).is_ok()
        {
            self.display_redraw = true;
        }
    }

    #[inline(never)]
    fn undo_edit(&mut self, handle: WindowHandle, display: Option<(&mut Gdi<'_>, DcHandle)>) -> Result<i32, Error> {
        let Some(undo) = self.edit(handle)?.undo else {
            return Ok(0);
        };
        let layout = self.edit_line_layout(handle)?;
        let end = undo.start + undo.inserted;
        self.apply_edit_replacement(handle, layout, undo.start..end, undo.removed.as_bytes(), true, display)?;
        Ok(1)
    }

    #[inline(never)]
    fn insert_edit_dbcs(
        &mut self, handle: WindowHandle, lead: u8, display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        // A synchronous call from another process cannot retrieve local input.
        if self.sent_reply.is_some() {
            return Ok(());
        }
        let chars = crate::MessageFilter::from_oem_bounds(Some(handle), WM_CHAR, WM_CHAR);
        for attempt in 0..10 {
            if attempt != 0 {
                let Some(yield_and_import) = self.edit_input_yield else { break; };
                yield_and_import(self)?;
            }
            if let Some(message) = self.peek_message_checked(chars, true)? {
                if message.id == WM_CHAR && self.is_input_enabled(handle) {
                    if let Ok(trail) = u8::try_from(message.wparam) {
                        let (start, end) = self.edit(handle)?.selection();
                        self.replace_edit_range(handle, start, end, &[lead, trail], true, display)?;
                    }
                }
                break;
            }
        }
        Ok(())
    }

    fn reveal_edit_cursor(&mut self, handle: WindowHandle) -> Result<(), Error> {
        let rect = self.get_edit_rect(handle)?;
        let visible = self.is_window_visible(handle);
        let lead_bytes = self.oem_lead_bytes;
        let edit = self.edit_mut(handle)?;
        let layout = edit.layout(rect, lead_bytes);
        edit.explicit_column_scroll = false;
        if edit.multiline {
            let row = edit.line_number(layout, edit.cursor);
            if edit.auto_vscroll {
                let rows = edit.visible_rows(rect) as usize;
                edit.top_line = edit.top_line.clamp((row + 1).saturating_sub(rows), row);
            }
            if visible && edit.auto_hscroll && edit.alignment == ES_LEFT {
                let line = edit.lines(layout).nth(row).ok_or(Error::InvalidParameter)?;
                edit.reveal_column(rect, layout, edit.cursor.min(line.end) - line.start);
            }
        } else if visible {
            edit.reveal_column(rect, layout, edit.cursor);
        }
        edit.first = edit.first.min(edit.max_first_column(layout));
        self.sync_edit_scroll_thumb(handle)
    }

    pub(crate) fn sync_edit_scroll_thumb(&mut self, handle: WindowHandle) -> Result<(), Error> {
        use crate::{ScrollBarTarget::Window, ScrollOrientation::{Horizontal, Vertical}};
        let style = self.window(handle)?.frame_style;
        for (flag, axis) in [(crate::WS_HSCROLL, Horizontal), (crate::WS_VSCROLL, Vertical)] {
            if style & flag != 0 {
                let position = self.edit_scroll_percentage(handle, axis)?;
                self.set_scroll_pos_for(handle, Window(axis), position, true)?;
            }
        }
        Ok(())
    }

    fn edit_scroll_percentage(&self, handle: WindowHandle, axis: ScrollOrientation) -> Result<i32, Error> {
        let edit = self.edit(handle)?;
        let layout = self.edit_line_layout(handle)?;
        let (first, last) = match axis {
            ScrollOrientation::Horizontal => (edit.first, edit.max_first_column(layout)),
            ScrollOrientation::Vertical => {
                let lines = edit.lines(layout).count();
                // The OEM reports zero for fewer than three rows (13:0471).
                if lines < 3 { return Ok(0); }
                (if layout.columns.is_some() { edit.top_line.min(lines - 1) } else { edit.top_line }, lines - 2)
            }
        };
        if last == 0 { Ok(0) } else { crate::mul_div(first as i32, 100, last as i32) }
    }

    fn scroll_edit(
        &mut self, handle: WindowHandle, axis: ScrollOrientation, request: u32, position: i32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<i32, Error> {
        if request == WM_USER + 6 && position != 0 && self.sent_reply.is_none() {
            let key = match (axis, position > 0) {
                (ScrollOrientation::Horizontal, false) => 0x25,
                (ScrollOrientation::Horizontal, true) => 0x27,
                (ScrollOrientation::Vertical, false) => 0x26,
                (ScrollOrientation::Vertical, true) => 0x28,
            };
            if self.edit_scroll_arrow_held(handle, key) || self.edit_scroll_button_held(handle) {
                return self.scroll_edit_repeated(handle, axis, key, position, display);
            }
        }
        self.scroll_edit_step(handle, axis, request, position, display)
    }

    // Keep the repeat loop off the display stack for ordinary scroll commands.
    #[inline(never)]
    fn scroll_edit_repeated(
        &mut self, handle: WindowHandle, axis: ScrollOrientation, key: u32, position: i32,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<i32, Error> {
        // A caller can add input or change the text in a scroll notification.
        let mut repeats_left = self.queue_len + if self.edit_input_yield.is_some() { MAX_EDIT_BYTES } else { 0 };
        loop {
            let first = self.edit(handle)?.scroll_origin(axis);
            let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
            let reply = self.scroll_edit_step(handle, axis, WM_USER + 6, position, display)?;
            if repeats_left == 0 || !self.scroll_edit_repeat(handle, axis, key, first)? {
                return Ok(reply);
            }
            repeats_left -= 1;
        }
    }

    fn edit_scroll_button_held(&self, handle: WindowHandle) -> bool {
        self.get_capture() == Some(handle) && self.get_key_state(crate::VK_LBUTTON) < 0
    }

    fn edit_scroll_arrow_held(&self, handle: WindowHandle, key: u32) -> bool {
        self.get_focus() == Some(handle) && self.get_key_state(key) < 0
    }

    #[inline(never)]
    fn scroll_edit_repeat(
        &mut self, handle: WindowHandle, axis: ScrollOrientation, key: u32, previous_origin: usize,
    ) -> Result<bool, Error> {
        let mut yielded = false;
        let next = loop {
            if !self.is_input_enabled(handle) {
                return Ok(false);
            }
            // OEM 13:035C gives a held mouse button priority until pointer input is pending.
            if !self.edit_scroll_button_held(handle) || self.peek_message_checked(
                crate::MessageFilter::from_oem_bounds(None, WM_MOUSEMOVE, crate::WM_RBUTTONDBLCLK), false,
            )?.is_some() {
                if !self.edit_scroll_arrow_held(handle, key) || !self.is_input_enabled(handle) {
                    return Ok(false);
                }
                match self.take_scroll_key_repeat(handle, key) {
                    ScrollKeyRepeat::Taken(next) => break Some(next),
                    ScrollKeyRepeat::Blocked => return Ok(false),
                    ScrollKeyRepeat::Empty if yielded => {
                        if self.edit(handle)?.scroll_origin(axis) == previous_origin {
                            return Ok(false);
                        }
                        break None;
                    }
                    ScrollKeyRepeat::Empty => (),
                }
            }
            if yielded {
                // Return control to the application when there is no further displacement.
                return Ok(self.edit(handle)?.scroll_origin(axis) != previous_origin);
            }
            let Some(yield_and_import) = self.edit_input_yield else { return Ok(false); };
            if yield_and_import(self).is_err() {
                return Ok(false);
            }
            yielded = true;
        };
        if self.get_focus() != Some(handle) || !self.is_input_enabled(handle) {
            return Ok(false);
        }
        let rect = self.get_edit_rect(handle)?;
        let edit = self.edit(handle)?;
        let mut point = edit.cursor_point(rect, edit.layout(rect, self.oem_lead_bytes))?;
        match axis {
            ScrollOrientation::Horizontal => {
                if !edit.multiline || edit.alignment == ES_LEFT {
                    let columns = edit.first as i32 - previous_origin as i32;
                    point.x = point.x.saturating_add(columns.saturating_mul(edit.cell));
                }
            }
            ScrollOrientation::Vertical => {
                let rows = edit.top_line as i32 - previous_origin as i32;
                point.y = point.y.saturating_add(rows.saturating_mul(edit.line_height));
            }
        }
        let cursor = edit.index_at(self, point, rect) as u32;
        let anchor = if next.is_some_and(|key| key.modifiers.shift) || self.get_key_state(crate::VK_SHIFT) < 0 {
            edit.anchor as u32
        } else {
            cursor
        };
        self.set_edit_selection_impl(handle, anchor, cursor, !edit.multiline)?;
        Ok(true)
    }

    #[inline(never)]
    fn scroll_edit_step(
        &mut self, handle: WindowHandle, axis: ScrollOrientation, request: u32, position: i32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<i32, Error> {
        const MOVE: u32 = WM_USER + 6;
        const GET_PERCENTAGE: u32 = WM_USER + 14;
        if request == GET_PERCENTAGE {
            return Ok(0x10000 | self.edit_scroll_percentage(handle, axis)?);
        }
        let rect = self.get_edit_rect(handle)?;
        let lead_bytes = self.oem_lead_bytes;
        let edit = self.edit_mut(handle)?;
        let layout = edit.layout(rect, lead_bytes);
        let horizontal = axis == ScrollOrientation::Horizontal;
        // The OEM uses the visible row count for page requests on either axis.
        let page = edit.visible_rows(rect) - 1;
        let (old, last) = if horizontal {
            (edit.first as i32, edit.max_first_column(layout) as i32)
        } else {
            let last = edit.lines(layout).count() as i32 - 1;
            let top = edit.top_line as i32;
            (if layout.columns.is_some() { top.min(last) } else { top }, last)
        };
        let (first, reply) = if request == crate::SB_THUMBPOSITION {
            (crate::mul_div(last, position.clamp(0, 100), 100)?, 0)
        } else {
            let step = match request {
                crate::SB_LINEUP => -1,
                crate::SB_LINEDOWN => 1,
                crate::SB_PAGEUP => -page,
                crate::SB_PAGEDOWN => page,
                MOVE => position,
                _ => return Ok(0),
            };
            // OEM 13:00A3 and 13:016E cap vertical steps at the penultimate row.
            // The lower clamp changes the origin but not AX.
            let boundary = if horizontal { last } else { last - 1 };
            let step = if old.saturating_add(step) >= boundary { boundary - old } else { step };
            ((old + step).max(0), step)
        };
        if horizontal {
            edit.first = first as usize;
            edit.explicit_column_scroll = true;
        } else {
            edit.top_line = first as usize;
        }
        let redraw = edit.redraw;
        self.sync_edit_scroll_thumb(handle)?;
        if redraw {
            self.notify_control(handle, if horizontal { EN_HSCROLL } else { EN_VSCROLL });
        }
        if self.is_window(handle) && first != old {
            self.scroll_edit_pixels(handle, rect, axis, old - first, display)?;
        }
        Ok(0x10000 | i32::from(reply as u16))
    }

    #[inline(never)]
    fn scroll_edit_pixels(
        &mut self, handle: WindowHandle, rect: Rect, axis: ScrollOrientation, shift: i32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let Some((gdi, dc)) = display else {
            return self.invalidate_rect(handle, None, true);
        };
        let window = self.window(handle)?;
        let edit = self.edit(handle)?;
        if !edit.redraw || window.paint_session.is_some() || window.non_client_painting
            || !self.is_window_content_displayed(handle)
        {
            return self.invalidate_rect(handle, None, true);
        }
        let delta = match (axis, measure_edit_font(gdi, dc, edit.font)) {
            (ScrollOrientation::Horizontal, Ok(font))
                if (!edit.multiline || edit.alignment == ES_LEFT)
                    && font.average_width == font.max_width && font.average_width == edit.cell as u32 =>
            {
                Point::new(shift.saturating_mul(edit.cell), 0)
            }
            (ScrollOrientation::Vertical, Ok(font)) if edit.font_line_height(font) == edit.line_height => {
                Point::new(0, shift.saturating_mul(edit.line_height))
            }
            _ => Point::default(),
        };
        // OEM 13:01F8 checks for a popup before moving any pixels.
        let popup = self.any_popup() || self.session_popup_query.is_some_and(|query| query(self).unwrap_or(false));
        let spec = crate::ScrollWindowSpec { delta, area: Some(rect), clip: None };
        let result = self.with_caret_hidden_on_display(handle, gdi, dc, |user, gdi, dc| {
            if delta == Point::default() || user.get_edit_rect(handle)? != rect
                || user.scroll_window(handle, spec, gdi, dc).is_err()
            {
                user.invalidate_rect(handle, None, true)?;
            }
            if popup {
                user.update_window_on_display(handle, gdi, dc)
            } else {
                user.paint(handle, gdi, dc, |_, _, _| Ok(()))
            }
        });
        if result.is_err() && self.is_window(handle) {
            self.invalidate_rect(handle, None, true)?;
        }
        self.display_redraw = true;
        Ok(())
    }

    fn dispatch_edit_message(
        &mut self,
        handle: WindowHandle,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<Option<i32>, Error> {
        let edit = self.edit(handle)?;
        let (start, end) = edit.selection();
        let cursor = edit.cursor;
        let len = edit.text.len;
        let keyboard_input = message.id == WM_KEYDOWN && self.is_input_enabled(handle);
        let id = if keyboard_input {
            // CompuData OEM dispatch table at 0F:0853.
            match message.wparam {
                0x2d => crate::WM_PASTE,
                0x0c => crate::WM_CLEAR,
                0x2e if message.modifiers.shift => crate::WM_CLEAR,
                0x2e if self.edit_clipboard.is_some() => crate::WM_CUT,
                _ => message.id,
            }
        } else {
            message.id
        };
        match id {
            crate::WM_GETDLGCODE => return Ok(Some(crate::DLG_WANTARROWS | crate::DLG_HASSETSEL)),
            crate::WM_SIZE if edit.formatting.is_some() || edit.resize_for_font => {
                let edit = self.edit_mut(handle)?;
                edit.formatting = None;
                edit.resize_for_font = false;
                self.sync_edit_scroll_thumb(handle)?;
                self.invalidate_rect(handle, None, true)?;
            }
            crate::WM_HSCROLL => {
                return self.scroll_edit(handle, ScrollOrientation::Horizontal, message.wparam, message.lparam, display).map(Some);
            }
            crate::WM_VSCROLL if edit.multiline => {
                return self.scroll_edit(handle, ScrollOrientation::Vertical, message.wparam, message.lparam, display).map(Some);
            }
            EM_GETLINECOUNT if edit.multiline => {
                return Ok(Some(edit.lines(self.edit_line_layout(handle)?).count() as i32));
            }
            EM_FMTLINES if edit.multiline => {
                return self.format_edit_lines(handle, message.wparam != 0).map(Some);
            }
            EM_CANUNDO if edit.multiline => return Ok(Some(i32::from(edit.undo.is_some()))),
            EM_UNDO if edit.multiline => return self.undo_edit(handle, display).map(Some),
            EM_SETFONT => {
                if let Some(font) = FontHandle::from_stock_index(message.wparam) {
                    let edit = self.edit_mut(handle)?;
                    edit.font = font;
                    edit.resize_for_font = true;
                    self.invalidate_rect(handle, None, true)?;
                    if let Some((gdi, dc)) = display {
                        self.measure_edit_on_display(handle, gdi, dc)?;
                    }
                }
            }
            EM_SETCOLOR => {
                // OEM 0F:0473 stores the COLORREF. A nonzero high byte selects the system color.
                let raw = message.lparam as u32;
                let color = (raw >> 24 == 0).then(|| ColorRef::from_raw(raw));
                let edit = self.edit_mut(handle)?;
                if message.wparam == 0 {
                    edit.text_color = color;
                } else {
                    edit.background_color = color;
                }
            }
            crate::WM_CTLCOLOR => {
                let system = edit.background_color.is_none();
                if let Some((text, background)) = self.edit_control_colors(handle) {
                    if let Some(result) = self.reply_edit_control_color(handle, message.wparam, text, background) {
                        return Ok(Some(result));
                    }
                    if let Some((gdi, _)) = display {
                        let dc = gdi.dc_from_raw(message.wparam)?;
                        let origin = self.client_to_screen(handle, Point::default())?;
                        gdi.set_background_color(dc, background)?;
                        gdi.set_text_color(dc, text)?;
                        gdi.set_brush_origin(dc, origin)?;
                        // The caller can delete the returned brush. Deleting a stock brush is a no-op.
                        let brush = match (system, background) {
                            (true, ColorRef::WHITE) => BrushHandle::WHITE,
                            (true, ColorRef::BLACK) => BrushHandle::BLACK,
                            _ => gdi.create_solid_brush(background)?,
                        };
                        return Ok(Some(brush.raw() as i32));
                    }
                }
                return Ok(Some(0));
            }
            EM_LINELENGTH if edit.multiline => {
                let layout = self.edit_line_layout(handle)?;
                let index = message.wparam as usize;
                if !matches!(message.wparam, u32::MAX | 0xffff) {
                    let length = if index > len { 0 } else {
                        edit.lines(layout).nth(edit.line_number(layout, index)).map_or(0, |line| line.len())
                    };
                    return Ok(Some(length as i32));
                }
                let first = edit.lines(layout).nth(edit.line_number(layout, start)).unwrap();
                let last = edit.lines(layout).nth(edit.line_number(layout, end)).unwrap();
                let mut length = start as i32 - first.start as i32 + last.end as i32 - end as i32;
                if first.start != last.start {
                    // OEM 11:0BF2 counts two separator bytes against the first row's actual advance.
                    length += 2 - (first.next - first.end) as i32;
                }
                return Ok(Some(length));
            }
            EM_LINEINDEX if edit.multiline => {
                let layout = self.edit_line_layout(handle)?;
                let row = if message.wparam == u32::MAX || message.wparam == 0xffff {
                    edit.line_number(layout, start)
                } else {
                    message.wparam as usize
                };
                return Ok(Some(edit.lines(layout).nth(row).map_or(-1, |line| line.start as i32)));
            }
            crate::WM_COPY | crate::WM_CUT | crate::WM_PASTE => {
                self.edit_clipboard_message(handle, id, display)?;
            }
            crate::WM_CLEAR => {
                if start == end {
                    // OEM USER.491 sets the modified flag even for an empty selection.
                    self.edit_mut(handle)?.modified = true;
                } else {
                    self.replace_edit_range(handle, start, end, b"", false, display)?;
                }
            }
            EM_GETSEL => return Ok(Some((start | (end << 16)) as i32)),
            EM_SETSEL => {
                let packed = message.lparam as u32;
                let (anchor, cursor) = if packed & 0xffff == 0xffff {
                    (cursor as u32, cursor as u32)
                } else {
                    (packed & 0xffff, packed >> 16)
                };
                self.apply_edit_input_selection(handle, anchor, cursor, display)?;
            }
            crate::WM_SETREDRAW => {
                self.edit_mut(handle)?.redraw = message.wparam != 0;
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
                self.notify_control(
                    handle,
                    if message.id == WM_SETFOCUS {
                        EN_SETFOCUS
                    } else {
                        EN_KILLFOCUS
                    },
                );
            }
            WM_CHAR if self.is_input_enabled(handle) => match message.wparam {
                9 if edit.multiline => {
                    let layout = self.edit_line_layout(handle)?;
                    let row = edit.lines(layout).nth(edit.line_number(layout, start)).unwrap();
                    let spaces = 8 - (start - row.start) % 8;
                    self.replace_edit_range(handle, start, end, &b"        "[..spaces], true, display)?;
                }
                13 if edit.multiline => {
                    self.replace_edit_range(handle, start, end, b"\r\n", true, display)?;
                }
                8 => {
                    let from = if start == end {
                        edit.previous_character(self, start)
                    } else {
                        start
                    };
                    self.edit_mut(handle)?.undo = None;
                    self.replace_edit_range(handle, from, end, b"", true, display)?;
                }
                byte @ 0x20..=0xff if self.is_two_byte_char_prefix(byte) => {
                    self.insert_edit_dbcs(handle, byte as u8, display)?;
                }
                0x20..=0xff if message.wparam != 0x7f => {
                    self.replace_edit_range(handle, start, end, &[message.wparam as u8], true, display)?;
                }
                _ => {}
            },
            WM_KEYDOWN if keyboard_input => {
                let extend = message.modifiers.shift;
                let next = match message.wparam {
                    0x21 | 0x22 if edit.multiline && edit.auto_vscroll => {
                        let layout = self.edit_line_layout(handle)?;
                        let row = edit.line_number(layout, cursor);
                        let line = edit.lines(layout).nth(row).unwrap();
                        let column = cursor.min(line.end) - line.start;
                        let request = if message.wparam == 0x21 { crate::SB_PAGEUP } else { crate::SB_PAGEDOWN };
                        let previous = edit.visible_top_line(layout) as i32;
                        let mut display = display;
                        self.scroll_edit(
                            handle, ScrollOrientation::Vertical, request, 0,
                            display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc)),
                        )?;
                        let edit = self.edit(handle)?;
                        let layout = self.edit_line_layout(handle)?;
                        let target = (row as i32 + edit.visible_top_line(layout) as i32 - previous).max(0) as usize;
                        let next = edit
                            .lines(layout)
                            .nth(target)
                            .map_or(edit.text.len, |line| (line.start + column).min(line.end));
                        let next = edit.character_start(self, next);
                        let anchor = if extend { edit.anchor } else { next };
                        self.apply_edit_input_selection(handle, anchor as u32, next as u32, display)?;
                        return Ok(Some(0));
                    }
                    0x23 | 0x24 | 0x26 | 0x28 if edit.multiline && !message.modifiers.control => {
                        edit.line_key_position(self.edit_line_layout(handle)?, message.wparam)
                    }
                    0x23 => len,
                    0x24 => 0,
                    0x25 if !extend && start != end => start,
                    0x25 => edit.previous_character(self, cursor),
                    0x27 if !extend && start != end => end,
                    0x27 => edit.next_character(self, cursor),
                    0x2e => {
                        let to = if start == end {
                            edit.next_character(self, end)
                        } else {
                            end
                        };
                        self.replace_edit_range(handle, start, to, b"", true, display)?;
                        return Ok(Some(0));
                    }
                    _ => return Ok(None),
                };
                let next = edit.character_start(self, next);
                let anchor = if extend { edit.anchor } else { next };
                self.apply_edit_input_selection(handle, anchor as u32, next as u32, display)?;
            }
            WM_LBUTTONDOWN if self.is_input_enabled(handle) => {
                let index = edit.index_at(self, message.client_point, self.get_edit_rect(handle)?) as u32;
                self.set_focus(Some(handle))?;
                if self.is_window(handle) && self.get_focus() == Some(handle) {
                    self.set_capture(handle)?;
                    self.apply_edit_input_selection(handle, index, index, display)?;
                }
            }
            WM_MOUSEMOVE if self.get_capture() == Some(handle) => {
                let client = self.get_client_rect(handle)?;
                let point = Point::new(
                    message.client_point.x.max(client.left).min(client.right),
                    message.client_point.y.max(client.top).min(client.bottom),
                );
                let index = edit.index_at(self, point, self.get_edit_rect(handle)?) as u32;
                let anchor = edit.anchor as u32;
                self.apply_edit_input_selection(handle, anchor, index, display)?;
            }
            WM_LBUTTONUP | WM_RBUTTONUP if self.get_capture() == Some(handle) => {
                self.release_capture();
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    fn measure_edit_on_display(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let edit = self.edit(handle)?;
        let font = measure_edit_font(gdi, dc, edit.font)?;
        let size = if edit.resize_for_font {
            let rect = self.get_edit_rect(handle)?;
            Some((edit.visible_columns(rect), edit.visible_rows(rect)))
        } else {
            None
        };
        let edit = self.edit_mut(handle)?;
        edit.cell = font.average_width.clamp(1, 4096) as i32;
        // OEM 0F:01F8 uses the external leading only for multiline EDIT.
        edit.line_height = edit.font_line_height(font);
        edit.resize_for_font = false;
        if let Some((columns, rows)) = size {
            // OEM 0F:0240 rebuilds the formatting bounds with the existing cell counts.
            let rect = self.default_edit_rect(handle)?;
            let edit = self.edit_mut(handle)?;
            edit.formatting = Some(EditFormatting {
                rect: Rect::new(
                    rect.left,
                    rect.top,
                    rect.left.saturating_add((columns as i32).saturating_mul(edit.cell)).saturating_add(1),
                    rect.top.saturating_add(rows.saturating_mul(edit.line_height)),
                ),
                columns,
                rows,
            });
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn prepare_edit_paint(
        &mut self,
        handle: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let edit = self.edit(handle)?;
        let geometry = (edit.cell, edit.line_height);
        self.measure_edit_on_display(handle, gdi, dc)?;
        let edit = self.edit(handle)?;
        if edit.multiline && geometry != (edit.cell, edit.line_height) {
            self.invalidate_rect(handle, None, true)?;
        }
        self.prepare_edit_caret(handle, gdi)
    }

    #[inline(never)]
    fn prepare_edit_caret(&mut self, handle: WindowHandle, gdi: &Gdi<'_>) -> Result<(), Error> {
        let rect = self.get_edit_rect(handle)?;
        let visible = self.is_window_visible(handle);
        let lead_bytes = self.oem_lead_bytes;
        let edit = self.edit_mut(handle)?;
        let layout = edit.layout(rect, lead_bytes);
        if !edit.multiline && visible && !edit.explicit_column_scroll {
            edit.reveal_column(rect, layout, edit.cursor);
        }
        let mut position = edit.cursor_point(rect, layout)?;
        // OEM 11:1551 places an overflowing caret at the start of the next row.
        if layout.columns.is_some() && position.x > rect.right {
            position.x = rect.left;
            position.y = position.y.saturating_add(edit.line_height);
        }
        let height = edit.line_height;
        let caret_visible = (rect.left..rect.right).contains(&position.x)
            && (rect.top..rect.bottom).contains(&position.y);
        if edit.anchor == edit.cursor && caret_visible && self.get_focus() == Some(handle) {
            let shape = CaretShape::Solid {
                width: 1,
                height,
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
        colors: crate::control_color::ControlPaint,
    ) -> Result<(), dcpu32_gdi::Error> {
        let edit = self
            .window(handle)
            .ok()
            .and_then(|window| window.edit.as_ref())
            .unwrap();
        let text = edit.text.as_bytes();
        select_edit_font(gdi, dc, edit.font)?;
        colors.erase(gdi, dc, damage)?;
        let rect = self.get_edit_rect(handle).map_err(|_| dcpu32_gdi::Error::InvalidParameter)?;
        gdi.intersect_clip_rect(dc, rect)?;
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.set_text_color(dc, colors.text)?;
        let selection = edit.selection();
        let show_selection = self.get_focus() == Some(handle) || edit.no_hide_selection;
        edit.for_visible_rows(rect, self.oem_lead_bytes, |from, to, origin| {
            if from < to {
                gdi.text_out(dc, origin, &text[from..to])?;
            }
            if show_selection {
                let span = edit.selection_rect(from, to, origin, selection);
                if !span.is_empty() {
                    gdi.pat_blt(dc, span, Rop3::DSTINVERT)?;
                }
            }
            Ok(())
        })?;
        Ok(())
    }
}

fn select_edit_font(gdi: &mut Gdi<'_>, dc: DcHandle, font: FontHandle) -> Result<(), dcpu32_gdi::Error> {
    if font == FontHandle::SYSTEM {
        if gdi.has_system_font() {
            gdi.select_default_font(dc)?;
        }
    } else {
        match gdi.select_font(dc, font) {
            Ok(_) | Err(dcpu32_gdi::Error::InvalidHandle | dcpu32_gdi::Error::InvalidParameter) => (),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn measure_edit_font(gdi: &mut Gdi<'_>, dc: DcHandle, font: FontHandle) -> Result<FontMetrics, dcpu32_gdi::Error> {
    let saved = gdi.save_dc(dc)?;
    let metrics = (|| {
        gdi.set_map_mode(dc, MapMode::Text)?;
        select_edit_font(gdi, dc, font)?;
        gdi.text_metrics(dc)
    })();
    let restored = gdi.restore_dc(dc, saved);
    let metrics = metrics?;
    restored?;
    Ok(metrics)
}

fn edit_window_proc(user: &mut User, message: Message) -> i32 {
    dispatch_edit(user, message, None)
}

fn edit_window_proc_on_display(user: &mut User, message: Message, gdi: &mut Gdi<'_>, dc: DcHandle) -> i32 {
    if message.id == crate::WM_PAINT {
        return i32::from(message.window.is_some_and(|handle| user.paint(handle, gdi, dc, |_, _, _| Ok(())).is_ok()));
    }
    if matches!(message.id, crate::WM_HSCROLL | crate::WM_VSCROLL | crate::WM_CTLCOLOR | EM_SETFONT | EM_SETSEL
        | EM_UNDO | WM_CHAR | crate::WM_CUT | crate::WM_PASTE | crate::WM_CLEAR)
        || (message.id == WM_KEYDOWN && matches!(message.wparam, 0x0c | 0x21..=0x28 | 0x2d | 0x2e))
        || message.id == WM_LBUTTONDOWN
        || (message.id == WM_MOUSEMOVE && user.get_capture() == message.window)
    {
        dispatch_edit(user, message, Some((gdi, dc)))
    } else if matches!(message.id, crate::WM_NCLBUTTONDOWN | crate::WM_NCLBUTTONDBLCLK)
        && matches!(message.wparam as i32, crate::HTHSCROLL | crate::HTVSCROLL)
    {
        user.def_window_proc_on_display(message, gdi, dc)
    } else {
        user.dispatch_builtin_class(ClassHandle::EDIT, edit_window_proc, message)
    }
}

fn dispatch_edit(user: &mut User, message: Message, display: Option<(&mut Gdi<'_>, DcHandle)>) -> i32 {
    let Some(handle) = message.window else {
        return 0;
    };
    match user.dispatch_edit_message(handle, message, display) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => 0,
    }
}

fn valid_text(text: &[u8], multiline: bool) -> bool {
    text.iter().all(|&byte| (byte >= 0x20 && byte != 0x7f) || (multiline && matches!(byte, b'\r' | b'\n')))
}
