use dcpu32_gdi::{BrushHandle, ColorRef, DcHandle, Gdi, Object};

use crate::{
    rects::fill_rect, ClassHandle, Error, Message, Point, Rect, User, WindowHandle,
    COLOR_CAPTIONTEXT, COLOR_SCROLLBAR, COLOR_WINDOW, COLOR_WINDOWFRAME, COLOR_WINDOWTEXT,
    WM_CTLCOLOR,
};

// GDI reserves this handle value. DefWindowProc uses it only during a
// PaintRect request, where USER can resolve the system brush using the DC.
const SYSTEM_BRUSH_REPLY: i32 = -1;

/// The control category carried in the native WM_CTLCOLOR lParam.
#[repr(i32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControlColor {
    MessageBox = 0,
    Edit = 1,
    ListBox = 2,
    Button = 3,
    Dialog = 4,
    ScrollBar = 5,
    Static = 6,
    /// Selector accepted by CompuData OEM with no documented control type.
    Reserved = 7,
}

/// Paint with an existing GDI brush or ask a window for one via WM_CTLCOLOR.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaintBrush {
    Brush(BrushHandle),
    Control(ControlColor),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum DefaultBrushRequest {
    Disabled,
    Pending,
    Returned,
    Edit(ColorRef),
}

#[derive(Clone, Copy)]
pub(crate) struct ColorRequest {
    recipient: WindowHandle,
    window: WindowHandle,
    dc: u32,
    colors: Option<(ColorRef, ColorRef)>,
    default_brush: DefaultBrushRequest,
}

struct ColorReply {
    brush: u32,
    colors: Option<(ColorRef, ColorRef)>,
    edit_background: Option<ColorRef>,
}

#[derive(Clone, Copy)]
pub(crate) struct ControlPaint {
    pub(crate) text: ColorRef,
    pub(crate) background: ColorRef,
    pub(crate) brush: Option<BrushHandle>,
}

impl ControlPaint {
    pub(crate) fn erase(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        rect: Rect,
    ) -> Result<(), dcpu32_gdi::Error> {
        if rect.is_empty() {
            return Ok(());
        }
        if let Some(brush) = self.brush {
            gdi.set_background_color(dc, self.background)?;
            gdi.erase_client_background(dc, rect, brush)?;
        } else {
            gdi.fill_solid_rect(dc, rect, self.background)?;
        }
        Ok(())
    }
}

impl User {
    pub(crate) fn control_color_kind(&self, window: WindowHandle) -> Option<ControlColor> {
        let node = self.window(window).ok()?;
        if node.message_box.is_some() {
            return Some(ControlColor::MessageBox);
        }
        match node.class? {
            ClassHandle::EDIT => Some(ControlColor::Edit),
            ClassHandle::LISTBOX => Some(ControlColor::ListBox),
            ClassHandle::BUTTON => Some(ControlColor::Button),
            ClassHandle::DIALOG => Some(ControlColor::Dialog),
            ClassHandle::SCROLLBAR => Some(ControlColor::ScrollBar),
            ClassHandle::STATIC => Some(ControlColor::Static),
            _ => None,
        }
    }

    pub(crate) fn default_control_paint(&self) -> ControlPaint {
        ControlPaint {
            text: self.get_sys_color(COLOR_WINDOWTEXT),
            background: self.get_sys_color(COLOR_WINDOW),
            brush: None,
        }
    }

    /// Set colors for the current WM_CTLCOLOR message without borrowing the GDI service.
    pub fn set_control_colors(
        &mut self,
        child: WindowHandle,
        dc: u32,
        text: ColorRef,
        background: ColorRef,
    ) -> Result<(), Error> {
        let request = self
            .control_color_request
            .as_mut()
            .filter(|request| request.window == child && request.dc == dc)
            .ok_or(Error::InvalidParameter)?;
        request.colors = Some((text, background));
        Ok(())
    }

    /// Ask the recipient of WM_CTLCOLOR for a borrowed GDI brush. Zero selects the system colors.
    pub fn get_control_brush(
        &mut self,
        window: WindowHandle,
        kind: ControlColor,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<Option<BrushHandle>, Error> {
        let _ = gdi.dc_from_raw(dc.raw())?;
        let ColorReply { brush, colors, .. } = self.request_control_color(window, kind, dc)?;
        let brush = if brush == 0 {
            None
        } else {
            Some(gdi.brush_from_raw(brush)?)
        };
        let default = self.default_control_paint();
        let (text, background) = colors.unwrap_or((default.text, default.background));
        gdi.set_text_color(dc, text)?;
        gdi.set_background_color(dc, background)?;
        Ok(brush)
    }

    pub(crate) fn control_paint(
        &mut self,
        window: WindowHandle,
        kind: ControlColor,
        gdi: &Gdi<'_>,
        dc: DcHandle,
    ) -> Result<ControlPaint, Error> {
        let ColorReply { brush, colors, .. } = self.request_control_color(window, kind, dc)?;
        let mut paint = self.default_control_paint();
        paint.brush = gdi.brush_from_raw(brush).ok();
        if let Some((text, background)) = colors {
            paint.text = text;
            paint.background = background;
        }
        Ok(paint)
    }

    pub(crate) fn listbox_paint_brush(
        &mut self,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(ControlPaint, Option<BrushHandle>), Error> {
        self.check_color_source(window)?;
        let recipient = self.get_parent(window)?.unwrap_or(window);
        let kind = ControlColor::ListBox;
        let reply = self.request_control_color_from(recipient, window, kind, dc, DefaultBrushRequest::Pending)?;
        let mut paint = self.default_control_paint();
        if !self.is_window_content_displayed(window) || !self.listbox_redraw(window) {
            return Ok((paint, None));
        }
        self.check_color_source(window)?;
        if reply.brush == SYSTEM_BRUSH_REPLY as u32 {
            let (brush, text, background) = self.realize_system_control_brush(recipient, kind, reply, gdi, dc)?;
            paint.brush = Some(brush);
            paint.text = text;
            paint.background = background;
            return Ok((paint, Some(brush)));
        }
        paint.brush = gdi.brush_from_raw(reply.brush).ok();
        if let Some((text, background)) = reply.colors {
            paint.text = text;
            paint.background = background;
        }
        Ok((paint, None))
    }

    pub(crate) fn erase_dialog_background(
        &mut self,
        dialog: WindowHandle,
        dc: DcHandle,
        rect: Rect,
        gdi: &mut Gdi<'_>,
    ) -> Result<(), Error> {
        let ColorReply { brush, colors, .. } = self.request_control_color_from(
            dialog, dialog, ControlColor::Dialog, dc, DefaultBrushRequest::Disabled,
        )?;
        self.check_color_source(dialog)?;
        let default = self.default_control_paint();
        let (text, background) = colors.unwrap_or((default.text, default.background));
        gdi.set_text_color(dc, text)?;
        gdi.set_background_color(dc, background)?;
        if let Ok(brush) = gdi.brush_from_raw(brush) {
            gdi.erase_client_background(dc, rect, brush)?;
        } else {
            gdi.erase_client_background_color(dc, rect, background)?;
        }
        Ok(())
    }

    /// Paint the target's client rectangle in the supplied DC. With no
    /// explicit recipient, the target receives the control-color request.
    pub fn fill_window(
        &mut self,
        recipient: Option<WindowHandle>,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        brush: PaintBrush,
    ) -> Result<(), Error> {
        let rect = self.get_client_rect(window)?;
        self.paint_rect(recipient.unwrap_or(window), window, gdi, dc, rect, brush)
    }

    /// Paint a logical rectangle using the caller's DC. A direct brush
    /// requires no window notification. USER borrows both DC and brush.
    pub fn paint_rect(
        &mut self,
        recipient: WindowHandle,
        window: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        rect: Rect,
        brush: PaintBrush,
    ) -> Result<(), Error> {
        let kind = match brush {
            PaintBrush::Brush(brush) => return fill_rect(gdi, dc, rect, brush),
            PaintBrush::Control(kind) => kind,
        };
        gdi.dc_from_raw(dc.raw())?;
        self.check_color_source(window)?;
        let reply = self.request_control_color_from(recipient, window, kind, dc, DefaultBrushRequest::Pending)?;
        self.check_color_source(window)?;
        if reply.brush == SYSTEM_BRUSH_REPLY as u32 {
            let (brush, _, _) = self.realize_system_control_brush(recipient, kind, reply, gdi, dc)?;
            let draw = fill_rect(gdi, dc, rect, brush);
            return draw.and(gdi.delete_object(Object::Brush(brush)).map_err(Error::from));
        }
        let brush = gdi.brush_from_raw(reply.brush)?;
        if let Some((text, background)) = reply.colors {
            gdi.set_text_color(dc, text)?;
            gdi.set_background_color(dc, background)?;
        }
        fill_rect(gdi, dc, rect, brush)
    }

    fn realize_system_control_brush(
        &self,
        recipient: WindowHandle,
        kind: ControlColor,
        reply: ColorReply,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(BrushHandle, ColorRef, ColorRef), Error> {
        let (brush, text, background) = if kind == ControlColor::ScrollBar {
            (COLOR_SCROLLBAR, COLOR_WINDOWFRAME, COLOR_CAPTIONTEXT)
        } else {
            (COLOR_WINDOW, COLOR_WINDOWTEXT, COLOR_WINDOW)
        };
        let (text, background) = reply.colors
            .unwrap_or_else(|| (self.get_sys_color(text), self.get_sys_color(background)));
        let origin = self.client_to_screen(recipient, Point::default())?;
        gdi.set_text_color(dc, text)?;
        gdi.set_background_color(dc, background)?;
        gdi.set_brush_origin(dc, origin)?;
        let brush = gdi.create_solid_brush(reply.edit_background.unwrap_or_else(|| self.get_sys_color(brush)))?;
        Ok((brush, text, background))
    }

    pub(crate) fn def_control_color(&mut self, message: Message) -> i32 {
        let Some(request) = self.control_color_request.as_mut().filter(|request| {
            request.default_brush != DefaultBrushRequest::Disabled
                && message.window == Some(request.recipient)
                && message.source_window == Some(request.window)
                && message.wparam == request.dc
        }) else {
            return 0;
        };
        request.default_brush = DefaultBrushRequest::Returned;
        SYSTEM_BRUSH_REPLY
    }

    pub(crate) fn reply_edit_control_color(
        &mut self, window: WindowHandle, dc: u32, text: ColorRef, background: ColorRef,
    ) -> Option<i32> {
        let request = self.control_color_request.as_mut()
            .filter(|request| request.window == window && request.dc == dc)?;
        request.colors = Some((text, background));
        if request.default_brush == DefaultBrushRequest::Disabled {
            return Some(0);
        }
        request.default_brush = DefaultBrushRequest::Edit(background);
        Some(SYSTEM_BRUSH_REPLY)
    }

    fn check_color_source(&self, window: WindowHandle) -> Result<(), Error> {
        self.check_application_window(window)?;
        if self.window(window)?.destroying {
            return Err(Error::InvalidWindow);
        }
        Ok(())
    }

    fn request_control_color(
        &mut self,
        window: WindowHandle,
        kind: ControlColor,
        dc: DcHandle,
    ) -> Result<ColorReply, Error> {
        self.check_color_source(window)?;
        let node = self.window(window)?;
        let recipient = if node.popup {
            node.owner.unwrap_or(window)
        } else {
            node.parent
        };
        self.request_control_color_from(recipient, window, kind, dc, DefaultBrushRequest::Disabled)
    }

    fn request_control_color_from(
        &mut self,
        recipient: WindowHandle,
        window: WindowHandle,
        kind: ControlColor,
        dc: DcHandle,
        default_brush: DefaultBrushRequest,
    ) -> Result<ColorReply, Error> {
        let mut msg = Message::window(recipient, WM_CTLCOLOR, dc.raw(), kind as i32);
        msg.source_window = Some(window);
        let previous = self.control_color_request.replace(ColorRequest {
            recipient,
            window,
            dc: dc.raw(),
            colors: None,
            default_brush,
        });
        let result = self.dispatch_message(self.stamp(msg));
        let request = core::mem::replace(&mut self.control_color_request, previous);
        let reply = result?;
        let default = request.map(|request| request.default_brush);
        if default_brush == DefaultBrushRequest::Pending
            && reply == SYSTEM_BRUSH_REPLY
            && !matches!(default, Some(DefaultBrushRequest::Returned | DefaultBrushRequest::Edit(_)))
        {
            return Err(dcpu32_gdi::Error::InvalidHandle.into());
        }
        let colors = request.and_then(|request| request.colors).or_else(|| {
            if kind == ControlColor::Edit { self.edit_control_colors(window) } else { None }
        });
        let edit_background = match default {
            Some(DefaultBrushRequest::Edit(color)) => Some(color),
            _ => None,
        };
        Ok(ColorReply { brush: reply as u32, colors, edit_background })
    }
}
