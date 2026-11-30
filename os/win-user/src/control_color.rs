use dcpu32_gdi::{BrushHandle, ColorRef, DcHandle, Gdi};

use crate::{
    ClassHandle, Error, Message, Rect, User, WindowHandle, COLOR_WINDOW, COLOR_WINDOWTEXT,
    WM_CTLCOLOR,
};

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
}

#[derive(Clone, Copy)]
pub(crate) struct ColorRequest {
    window: WindowHandle,
    dc: u32,
    colors: Option<(ColorRef, ColorRef)>,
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
        let (brush, colors) = self.request_control_color(window, kind, dc)?;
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
        let (brush, colors) = self.request_control_color(window, kind, dc)?;
        let mut paint = self.default_control_paint();
        paint.brush = gdi.brush_from_raw(brush).ok();
        if let Some((text, background)) = colors {
            paint.text = text;
            paint.background = background;
        }
        Ok(paint)
    }

    fn request_control_color(
        &mut self,
        window: WindowHandle,
        kind: ControlColor,
        dc: DcHandle,
    ) -> Result<(u32, Option<(ColorRef, ColorRef)>), Error> {
        self.check_application_window(window)?;
        let node = self.window(window)?;
        if node.destroying {
            return Err(Error::InvalidWindow);
        }
        let recipient = if node.popup {
            node.owner.unwrap_or(window)
        } else {
            node.parent
        };
        let mut msg = Message::window(recipient, WM_CTLCOLOR, dc.raw(), kind as i32);
        msg.source_window = Some(window);
        let previous = self.control_color_request.replace(ColorRequest {
            window,
            dc: dc.raw(),
            colors: None,
        });
        let result = self.dispatch_message(self.stamp(msg));
        let colors = core::mem::replace(&mut self.control_color_request, previous)
            .and_then(|request| request.colors);
        Ok((result? as u32, colors))
    }
}
