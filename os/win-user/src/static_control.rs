use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi, Rop3};

use crate::{
    text_layout::draw_text_contents, Class, ClassHandle, Error, Message, Name, Point, Rect,
    TextAlignment, TextFormat, User, WindowHandle, GRAY_PATTERN, HTTRANSPARENT,
    MAX_CLASS_NAME_BYTES, WM_NCHITTEST,
};

pub(crate) const STATIC_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"STATIC"),
    Class {
        procedure: static_window_proc,
    },
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticColor {
    Black,
    Gray,
    White,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticKind {
    Text(TextAlignment),
    Filled(StaticColor),
    Frame(StaticColor),
}

#[derive(Clone, Copy)]
pub struct StaticSpec<'a> {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub text: &'a [u8],
    pub visible: bool,
    pub kind: StaticKind,
}

impl User {
    pub fn create_static(&mut self, spec: StaticSpec<'_>) -> Result<WindowHandle, Error> {
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let title = Name::new(spec.text)?;
        let handle =
            self.insert_window(Some(ClassHandle::STATIC), spec.parent, spec.rect, title)?;
        self.window_mut(handle)?.static_kind = Some(spec.kind);
        if spec.visible {
            self.show_window(handle, true)?;
        }
        Ok(handle)
    }

    pub(crate) fn render_static(
        &self,
        handle: WindowHandle,
        kind: StaticKind,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        match kind {
            StaticKind::Text(horizontal) => {
                let text = self.window(handle).unwrap().title.as_bytes();
                let ink = if self.is_window_enabled(handle) {
                    ColorRef::BLACK
                } else {
                    ColorRef::rgb(85, 85, 85)
                };
                gdi.pat_blt(dc, bounds, Rop3::WHITENESS)?;
                gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
                gdi.set_text_color(dc, ink)?;
                draw_text_contents(
                    gdi,
                    dc,
                    bounds,
                    text,
                    TextFormat {
                        horizontal,
                        word_break: true,
                        ..TextFormat::default()
                    },
                )
            }
            StaticKind::Filled(color) => fill_static(gdi, dc, bounds, color),
            StaticKind::Frame(color) => {
                for edge in frame_edges(bounds) {
                    fill_static(gdi, dc, edge, color)?;
                }
                Ok(())
            }
        }
    }
}

fn static_window_proc(user: &mut User, message: Message) -> i32 {
    if message.id == WM_NCHITTEST {
        HTTRANSPARENT
    } else {
        user.def_window_proc(message)
    }
}

pub(crate) fn frame_edges(rect: Rect) -> [Rect; 4] {
    if rect.is_empty() {
        return [Rect::default(); 4];
    }
    [
        Rect::new(rect.left, rect.top, rect.right, rect.top + 1),
        Rect::new(rect.left, rect.bottom - 1, rect.right, rect.bottom),
        Rect::new(rect.left, rect.top + 1, rect.left + 1, rect.bottom - 1),
        Rect::new(rect.right - 1, rect.top + 1, rect.right, rect.bottom - 1),
    ]
}

fn fill_static(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    color: StaticColor,
) -> Result<(), dcpu32_gdi::Error> {
    if rect.is_empty() {
        return Ok(());
    }
    match color {
        StaticColor::Black => gdi.pat_blt(dc, rect, Rop3::BLACKNESS),
        StaticColor::Gray => {
            gdi.set_brush_origin(dc, Point::new(0, 0))?;
            gdi.pattern_mask_blt(dc, rect, GRAY_PATTERN, Rop3::PATCOPY)
        }
        StaticColor::White => gdi.pat_blt(dc, rect, Rop3::WHITENESS),
    }
}
