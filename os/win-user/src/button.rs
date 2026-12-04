use dcpu32_gdi::{BackgroundMode, BrushHandle, ColorRef, DcHandle, Gdi, PenHandle, Rop3};

use crate::{
    rects::frame_edges, Class, ClassHandle, Error, Message, Name, Point, Rect, User,
    WindowHandle, GRAY_PATTERN, HTTRANSPARENT, MAX_CLASS_NAME_BYTES, WM_ENABLE, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCHITTEST,
    WM_PAINT, WM_SETFOCUS, WM_USER,
};

pub const BM_GETCHECK: u32 = WM_USER;
pub const BM_SETCHECK: u32 = WM_USER + 1;
pub const BM_GETSTATE: u32 = WM_USER + 2;
pub const BM_SETSTATE: u32 = WM_USER + 3;
pub const BN_CLICKED: i32 = 0;
pub const BN_PAINT: i32 = 1;
pub const BN_HILITE: i32 = 2;
pub const BN_UNHILITE: i32 = 3;
pub const BN_DISABLE: i32 = 4;
const VK_SPACE: u32 = 0x20;

pub(crate) const BUTTON_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"BUTTON"),
    Class {
        procedure: |user, message| user.dispatch_builtin_class(ClassHandle::BUTTON, button_window_proc, message),
    },
);

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonKind {
    Push = 0,
    DefaultPush = 1,
    Check = 2,
    AutoCheck = 3,
    Radio = 4,
    ThreeState = 5,
    AutoThreeState = 6,
    GroupBox = 7,
    UserDefined = 8,
}

impl ButtonKind {
    pub(crate) fn from_style(style: u32) -> Result<Self, Error> {
        Ok(match style & 0xf {
            0 => Self::Push,
            1 => Self::DefaultPush,
            2 => Self::Check,
            3 => Self::AutoCheck,
            4 => Self::Radio,
            5 => Self::ThreeState,
            6 => Self::AutoThreeState,
            7 => Self::GroupBox,
            8 => Self::UserDefined,
            _ => return Err(Error::Unsupported),
        })
    }

    fn max_check(self) -> u32 {
        match self {
            Self::Push | Self::DefaultPush | Self::GroupBox | Self::UserDefined => 0,
            Self::Check | Self::AutoCheck | Self::Radio => 1,
            Self::ThreeState | Self::AutoThreeState => 2,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ButtonSpec<'a> {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub text: &'a [u8],
    pub visible: bool,
    pub id: u32,
    pub kind: ButtonKind,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Press {
    Mouse,
    Space,
}

#[derive(Clone, Copy)]
pub(crate) struct Button {
    pub(crate) kind: ButtonKind,
    checked: u32,
    pressed: bool,
    press: Option<Press>,
    caption_height: i32,
    notifying_paint: bool,
}

impl Button {
    /// The caption and border are opaque. The area below the caption and
    /// inside the border is left to the dialog and its other controls.
    pub(crate) fn group_coverage(self, rect: Rect) -> Option<[Rect; 4]> {
        if self.kind != ButtonKind::GroupBox {
            return None;
        }
        let split = rect
            .top
            .saturating_add(self.caption_height)
            .min(rect.bottom);
        Some([
            Rect::new(rect.left, rect.top, rect.right, split),
            Rect::new(rect.left, split, rect.left + 1, rect.bottom),
            Rect::new(rect.right - 1, split, rect.right, rect.bottom),
            Rect::new(rect.left, rect.bottom - 1, rect.right, rect.bottom),
        ])
    }
}

impl User {
    pub fn create_button(&mut self, spec: ButtonSpec<'_>) -> Result<WindowHandle, Error> {
        let handle = self.insert_button(spec)?;
        self.finish_control_creation(handle, spec.text, spec.visible, &[])
    }

    pub(crate) fn insert_button(&mut self, spec: ButtonSpec<'_>) -> Result<WindowHandle, Error> {
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let title = Name::new(spec.text)?;
        let handle =
            self.insert_window(Some(ClassHandle::BUTTON), spec.parent, spec.rect, title)?;
        let window = self.window_mut(handle)?;
        window.control_id = Some(spec.id);
        window.button = Some(Button {
            kind: spec.kind,
            checked: 0,
            pressed: false,
            press: None,
            caption_height: 14,
            notifying_paint: false,
        });
        Ok(handle)
    }

    pub(crate) fn change_button_kind(&mut self, handle: WindowHandle, kind: ButtonKind) -> Result<(), Error> {
        self.button_mut(handle)?.kind = kind;
        if kind == ButtonKind::GroupBox {
            self.finish_button_press(handle, false)?;
        }
        self.invalidate_desktop();
        Ok(())
    }

    fn button_mut(&mut self, handle: WindowHandle) -> Result<&mut Button, Error> {
        self.window_mut(handle)?
            .button
            .as_mut()
            .ok_or(Error::InvalidWindow)
    }

    fn set_button_pressed(
        &mut self,
        handle: WindowHandle,
        pressed: bool,
    ) -> Result<(), Error> {
        let node = self.window_mut(handle)?;
        let button = node.button.as_mut().ok_or(Error::InvalidWindow)?;
        if button.pressed != pressed {
            button.pressed = pressed;
            let notify = button.kind == ButtonKind::UserDefined && !node.destroying;
            self.invalidate_rect(handle, None, true)?;
            if notify {
                self.notify_control(handle, if pressed { BN_HILITE } else { BN_UNHILITE });
            }
        }
        Ok(())
    }

    fn notify_user_button_paint(&mut self, handle: WindowHandle) -> Result<(), Error> {
        if !self.is_window_content_displayed(handle) || self.button_mut(handle)?.notifying_paint {
            return Ok(());
        }
        self.button_mut(handle)?.notifying_paint = true;
        self.notify_control(handle, BN_PAINT);
        if self.is_window_content_displayed(handle) && self.button_mut(handle)?.pressed {
            self.notify_control(handle, BN_HILITE);
        }
        if self.is_window_content_displayed(handle) && !self.is_input_enabled(handle) {
            self.notify_control(handle, BN_DISABLE);
        }
        if let Ok(button) = self.button_mut(handle) {
            button.notifying_paint = false;
        }
        Ok(())
    }

    pub(crate) fn button_capture_lost(&mut self, handle: WindowHandle) {
        if let Ok(button) = self.button_mut(handle) {
            if button.press == Some(Press::Mouse) {
                button.press = None;
                let _ = self.set_button_pressed(handle, false);
            }
        }
    }

    fn finish_button_press(
        &mut self,
        handle: WindowHandle,
        activate: bool,
    ) -> Result<(), Error> {
        let button = self.button_mut(handle)?;
        let press = button.press.take();
        if activate {
            let states = match button.kind {
                ButtonKind::AutoCheck => 2,
                ButtonKind::AutoThreeState => 3,
                _ => 0,
            };
            if states != 0 {
                button.checked = (button.checked + 1) % states;
            }
        }
        if press == Some(Press::Mouse) && self.get_capture() == Some(handle) {
            self.release_capture();
        }
        self.set_button_pressed(handle, false)?;
        if activate && self.is_input_enabled(handle) && self.is_window_content_displayed(handle) {
            self.invalidate_rect(handle, None, true)?;
            self.notify_control(handle, BN_CLICKED);
        }
        Ok(())
    }

    fn dispatch_button(
        &mut self,
        handle: WindowHandle,
        msg: Message,
    ) -> Result<Option<i32>, Error> {
        let button = self.window(handle)?.button.ok_or(Error::InvalidWindow)?;
        if button.kind == ButtonKind::GroupBox {
            return Ok(match msg.id {
                WM_NCHITTEST => Some(HTTRANSPARENT),
                BM_GETCHECK | BM_SETCHECK | BM_GETSTATE | BM_SETSTATE => Some(0),
                _ => None,
            });
        }
        let focused = self.get_focus() == Some(handle);
        let available = self.is_input_enabled(handle) && self.is_window_content_displayed(handle);
        match msg.id {
            BM_GETCHECK => return Ok(Some(button.checked as i32)),
            BM_SETCHECK => {
                let checked = msg.wparam.min(button.kind.max_check());
                if checked != button.checked {
                    self.button_mut(handle)?.checked = checked;
                    self.invalidate_rect(handle, None, true)?;
                }
            }
            BM_GETSTATE => {
                return Ok(Some(
                    button.checked as i32
                        | (i32::from(button.pressed) << 2)
                        | (i32::from(focused) << 3),
                ));
            }
            BM_SETSTATE => self.set_button_pressed(handle, msg.wparam != 0)?,
            WM_PAINT if button.kind == ButtonKind::UserDefined => {
                self.notify_user_button_paint(handle)?;
            }
            WM_SETFOCUS => self.invalidate_rect(handle, None, true)?,
            WM_KILLFOCUS | WM_ENABLE if msg.id == WM_KILLFOCUS || !available => {
                self.finish_button_press(handle, false)?;
                self.invalidate_rect(handle, None, true)?;
            }
            WM_LBUTTONDOWN if available && button.press.is_none() => {
                if !self.get_client_rect(handle)?.contains(msg.client_point) {
                    return Ok(Some(0));
                }
                self.set_focus(Some(handle))?;
                if self.get_focus() == Some(handle)
                    && self.is_input_enabled(handle)
                    && self.is_window_content_displayed(handle)
                {
                    self.set_capture(handle)?;
                    self.button_mut(handle)?.press = Some(Press::Mouse);
                    self.set_button_pressed(handle, true)?;
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if button.press == Some(Press::Mouse) => {
                let inside = self.get_client_rect(handle)?.contains(msg.client_point);
                if msg.id == WM_LBUTTONUP {
                    self.finish_button_press(handle, available && inside)?;
                } else {
                    self.set_button_pressed(handle, available && inside)?;
                }
            }
            WM_KEYDOWN if msg.wparam == VK_SPACE && available && focused => {
                if button.press.is_none() {
                    self.button_mut(handle)?.press = Some(Press::Space);
                    self.set_button_pressed(handle, true)?;
                }
            }
            WM_KEYUP if msg.wparam == VK_SPACE && button.press == Some(Press::Space) => {
                self.finish_button_press(handle, available && focused)?;
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    pub(crate) fn render_button(
        &self,
        handle: WindowHandle,
        bounds: Rect,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        colors: crate::control_color::ControlPaint,
    ) -> Result<(), dcpu32_gdi::Error> {
        let window = self.window(handle).unwrap();
        let button = window.button.unwrap();
        let text = self.caption_name(window).as_bytes();
        let enabled = self.is_input_enabled(handle);
        if let Some([caption, ..]) = button.group_coverage(bounds) {
            return render_group_box(bounds, caption, text, enabled, gdi, dc, colors);
        }
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        let extent = crate::buffered_text_extent(gdi, dc, text)?;
        let y = bounds.bottom.saturating_sub(extent.y).max(0) / 2;
        let x = if button.kind.max_check() == 0 {
            let width = if button.kind == ButtonKind::DefaultPush {
                2
            } else {
                1
            };
            frame_button(gdi, dc, bounds, width, button.pressed, colors)?;
            bounds.right.saturating_sub(extent.x).max(0) / 2
        } else {
            colors.erase(gdi, dc, bounds)?;
            let side = bounds.right.min(bounds.bottom).min(12);
            let top = (bounds.bottom - side) / 2;
            let marker = Rect::new(0, top, side, top + side);
            if button.kind == ButtonKind::Radio && side >= 4 {
                gdi.select_pen(dc, PenHandle::BLACK)?;
                gdi.select_brush(dc, BrushHandle::WHITE)?;
                gdi.ellipse(dc, marker)?;
                if button.checked != 0 || button.pressed {
                    gdi.select_brush(dc, BrushHandle::BLACK)?;
                    gdi.ellipse(dc, inset(marker, 2))?;
                }
            } else {
                frame_button(gdi, dc, marker, 1, button.pressed, colors)?;
                let check = inset(marker, 3);
                if button.checked == 1 && !check.is_empty() {
                    gdi.pat_blt(
                        dc,
                        check,
                        if button.pressed {
                            Rop3::WHITENESS
                        } else {
                            Rop3::BLACKNESS
                        },
                    )?;
                } else if button.checked == 2 && !check.is_empty() {
                    gdi.set_brush_origin(dc, Point::new(0, 0))?;
                    gdi.pattern_mask_blt(dc, check, GRAY_PATTERN, Rop3::PATINVERT)?;
                }
            }
            side + 4
        };
        let color = if !enabled {
            ColorRef::rgb(85, 85, 85)
        } else if button.kind.max_check() == 0 && button.pressed {
            colors.background
        } else {
            colors.text
        };
        gdi.set_text_color(dc, color)?;
        if !text.is_empty() {
            crate::buffered_text_out(gdi, dc, Point::new(x, y), text)?;
        }
        let underline = y.saturating_add(extent.y);
        if self.get_focus() == Some(handle) && underline < bounds.bottom - 1 {
            let end = x.saturating_add(extent.x).min(bounds.right);
            gdi.fill_solid_rect(dc, Rect::new(x, underline, end, underline + 1), color)?;
        }
        Ok(())
    }

    pub(crate) fn prepare_group_box_paint(
        &mut self,
        handle: WindowHandle,
        gdi: &Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), Error> {
        let button = self.button_mut(handle)?;
        if button.kind == ButtonKind::GroupBox {
            let height = gdi.text_metrics(dc)?.height.clamp(1, i32::MAX as u32) as i32;
            if height != button.caption_height {
                button.caption_height = height;
                self.invalidate_desktop();
            }
        }
        Ok(())
    }
}

fn render_group_box(
    bounds: Rect,
    caption: Rect,
    text: &[u8],
    enabled: bool,
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    colors: crate::control_color::ControlPaint,
) -> Result<(), dcpu32_gdi::Error> {
    let line = caption.top + (caption.bottom - caption.top) / 2;
    let frame = Rect::new(bounds.left, line, bounds.right, bounds.bottom);
    colors.erase(gdi, dc, caption)?;
    for edge in frame_edges(frame) {
        if !edge.is_empty() {
            gdi.pat_blt(dc, edge, Rop3::BLACKNESS)?;
        }
    }
    if !text.is_empty() && caption.right - caption.left > 2 {
        let extent = crate::buffered_text_extent(gdi, dc, text)?;
        let x = (caption.left + 6).min(caption.right - 2);
        let left = (x - 2).max(caption.left + 1);
        let right = x
            .saturating_add(extent.x)
            .saturating_add(2)
            .min(caption.right - 1);
        colors.erase(gdi, dc, Rect::new(left, line, right, line + 1))?;
        gdi.intersect_clip_rect(
            dc,
            Rect::new(
                caption.left + 1,
                caption.top,
                caption.right - 1,
                caption.bottom,
            ),
        )?;
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        gdi.set_text_color(
            dc,
            if enabled {
                colors.text
            } else {
                ColorRef::rgb(85, 85, 85)
            },
        )?;
        crate::buffered_text_out(gdi, dc, Point::new(x, caption.top), text)?;
    }
    Ok(())
}

fn button_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(handle) = message.window else {
        return 0;
    };
    match user.dispatch_button(handle, message) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => 0,
    }
}

fn inset(rect: Rect, width: i32) -> Rect {
    Rect::new(
        rect.left + width,
        rect.top + width,
        rect.right - width,
        rect.bottom - width,
    )
}

fn frame_button(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    rect: Rect,
    width: i32,
    pressed: bool,
    colors: crate::control_color::ControlPaint,
) -> Result<(), dcpu32_gdi::Error> {
    let inside = inset(rect, width);
    if pressed || inside.is_empty() {
        return gdi.fill_solid_rect(dc, rect, ColorRef::BLACK);
    }
    for edge in [
        Rect::new(rect.left, rect.top, rect.right, inside.top),
        Rect::new(rect.left, inside.bottom, rect.right, rect.bottom),
        Rect::new(rect.left, inside.top, inside.left, inside.bottom),
        Rect::new(inside.right, inside.top, rect.right, inside.bottom),
    ] {
        gdi.fill_solid_rect(dc, edge, ColorRef::BLACK)?;
    }
    colors.erase(gdi, dc, inside)
}
