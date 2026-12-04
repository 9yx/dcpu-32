use core::num::NonZeroU32;
use dcpu32_gdi::{BackgroundMode, ColorRef, DcHandle, Gdi};

use crate::{
    rects::SystemFrameStyle, draw_text, Class, ClassHandle, Error, Message,
    Name, Point, Rect, TextAlignment, TextFormat, User, WindowHandle,
    HTTRANSPARENT, MAX_CLASS_NAME_BYTES, WM_NCHITTEST,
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

impl StaticColor {
    pub(crate) fn system_color(self) -> i32 {
        match self {
            Self::Black => crate::COLOR_WINDOWFRAME,
            Self::Gray => crate::COLOR_BACKGROUND,
            Self::White => crate::COLOR_WINDOW,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaticKind {
    Text(TextAlignment),
    Icon(Option<crate::IconHandle>),
    Filled(StaticColor),
    Frame(StaticColor),
    UserItem,
}

const KINDS: [StaticKind; 11] = [
    StaticKind::Text(TextAlignment::Left),
    StaticKind::Text(TextAlignment::Center),
    StaticKind::Text(TextAlignment::Right),
    StaticKind::Icon(None),
    StaticKind::Filled(StaticColor::Black),
    StaticKind::Filled(StaticColor::Gray),
    StaticKind::Filled(StaticColor::White),
    StaticKind::Frame(StaticColor::Black),
    StaticKind::Frame(StaticColor::Gray),
    StaticKind::Frame(StaticColor::White),
    StaticKind::UserItem,
];

impl StaticKind {
    pub(crate) fn from_style(style: u32, icon: Option<crate::IconHandle>) -> Result<Self, Error> {
        match KINDS.get((style & 0x1f) as usize) {
            Some(Self::Icon(_)) => Ok(Self::Icon(icon)),
            Some(&kind) => Ok(kind),
            None => Err(Error::Unsupported),
        }
    }

    pub(crate) fn style(self) -> u32 {
        let kind = if matches!(self, Self::Icon(_)) { Self::Icon(None) } else { self };
        KINDS.iter().position(|&entry| entry == kind).expect("known STATIC type") as u32
    }
}

/// Typed inputs to the CompuData USER.476 GrayString output procedure.
pub enum StaticOutput<'a> {
    Text { bounds: Rect, title: &'a [u8], alignment: TextAlignment },
    Icon(crate::IconHandle),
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
        self.create_static_with_control_id(spec, None)
    }

    pub(crate) fn create_static_with_control_id(
        &mut self,
        spec: StaticSpec<'_>,
        control_id: Option<u32>,
    ) -> Result<WindowHandle, Error> {
        let handle = self.insert_static(spec, control_id)?;
        self.finish_control_creation(handle, spec.text, spec.visible, &[])
    }

    pub(crate) fn insert_static(
        &mut self,
        spec: StaticSpec<'_>,
        control_id: Option<u32>,
    ) -> Result<WindowHandle, Error> {
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let title = Name::new(spec.text)?;
        let handle =
            self.insert_window(Some(ClassHandle::STATIC), spec.parent, spec.rect, title)?;
        let window = self.window_mut(handle)?;
        window.static_kind = Some(spec.kind);
        if let StaticKind::Icon(icon) = spec.kind {
            window.static_icon = icon;
        }
        window.control_id = control_id;
        Ok(handle)
    }

    pub fn draw_static_output(
        &self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        output: StaticOutput<'_>,
    ) -> Result<bool, dcpu32_gdi::Error> {
        match output {
            StaticOutput::Text { bounds, title, alignment } => {
                let end = title.iter().position(|&byte| byte == 0).unwrap_or(title.len());
                draw_text(gdi, dc, bounds, &title[..end], TextFormat {
                    horizontal: alignment,
                    word_break: true,
                    tab_columns: NonZeroU32::new(crate::DEFAULT_TAB_COLUMNS),
                    clip: false,
                    ..TextFormat::default()
                })?;
                Ok(true)
            }
            StaticOutput::Icon(icon) => {
                self.draw_icon(icon, gdi, dc, Point::default()).map_err(|error| match error {
                    Error::Graphics(error) => error,
                    _ => dcpu32_gdi::Error::InvalidParameter,
                })?;
                Ok(false)
            }
        }
    }

    pub(crate) fn render_static(
        &self,
        handle: WindowHandle,
        kind: StaticKind,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        colors: crate::control_color::ControlPaint,
    ) -> Result<(), dcpu32_gdi::Error> {
        match kind {
            StaticKind::Text(horizontal) => {
                let text = self.caption_name(self.window(handle).unwrap()).as_bytes();
                let ink = if self.is_input_enabled(handle) {
                    colors.text
                } else {
                    ColorRef::rgb(85, 85, 85)
                };
                colors.erase(gdi, dc, bounds)?;
                gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
                gdi.set_text_color(dc, ink)?;
                self.draw_static_output(gdi, dc, StaticOutput::Text {
                    bounds, title: text, alignment: horizontal,
                }).map(|_| ())
            }
            StaticKind::Icon(icon) => {
                colors.erase(gdi, dc, bounds)?;
                if let Some(icon) = icon {
                    self.draw_static_output(gdi, dc, StaticOutput::Icon(icon))?;
                }
                Ok(())
            }
            StaticKind::Filled(color) => {
                let origin = gdi.brush_origin(dc)?;
                gdi.fill_device_brush_rect(dc, bounds, self.get_sys_color(color.system_color()), origin)
            }
            StaticKind::Frame(color) => {
                self.draw_system_frame(gdi, dc, bounds, SystemFrameStyle::Static(color))
            }
            StaticKind::UserItem => Ok(()),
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
