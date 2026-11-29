use dcpu32_gdi::{BackgroundMode, BrushHandle, ColorRef, DcHandle, Gdi, PenHandle, Rop3};

use crate::{
    Class, ClassHandle, Error, Message, Name, Point, Rect, User, WindowHandle, GRAY_PATTERN,
    MAX_CLASS_NAME_BYTES, WM_ENABLE, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETFOCUS, WM_USER,
};

pub const BM_GETCHECK: u32 = WM_USER;
pub const BM_SETCHECK: u32 = WM_USER + 1;
pub const BM_GETSTATE: u32 = WM_USER + 2;
pub const BM_SETSTATE: u32 = WM_USER + 3;
pub const BN_CLICKED: i32 = 0;
const VK_SPACE: u32 = 0x20;

pub(crate) const BUTTON_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"BUTTON"),
    Class {
        procedure: button_window_proc,
    },
);

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ButtonKind {
    Push,
    DefaultPush,
    Check,
    AutoCheck,
    Radio,
    ThreeState,
    AutoThreeState,
}

impl ButtonKind {
    fn max_check(self) -> u32 {
        match self {
            Self::Push | Self::DefaultPush => 0,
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
}

impl User {
    pub fn create_button(&mut self, spec: ButtonSpec<'_>) -> Result<WindowHandle, Error> {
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
        });
        if spec.visible {
            self.show_window(handle, true)?;
        }
        Ok(handle)
    }

    fn button_mut(&mut self, handle: WindowHandle) -> Result<&mut Button, Error> {
        self.window_mut(handle)?
            .button
            .as_mut()
            .ok_or(Error::InvalidWindow)
    }

    fn set_button_pressed(&mut self, handle: WindowHandle, pressed: bool) -> Result<(), Error> {
        let button = self.button_mut(handle)?;
        if button.pressed != pressed {
            button.pressed = pressed;
            self.invalidate_rect(handle, None, true)?;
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

    fn finish_button_press(&mut self, handle: WindowHandle, activate: bool) -> Result<(), Error> {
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
        self.set_button_pressed(handle, false)?;
        if press == Some(Press::Mouse) && self.get_capture() == Some(handle) {
            self.release_capture();
        }
        if activate {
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
        let focused = self.get_focus() == Some(handle);
        let available = self.is_window_enabled(handle) && self.is_window_visible(handle);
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
                    && self.is_window_enabled(handle)
                    && self.is_window_visible(handle)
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
    ) -> Result<(), dcpu32_gdi::Error> {
        let window = self.window(handle).unwrap();
        let button = window.button.unwrap();
        let text = window.title.as_bytes();
        let enabled = self.is_window_enabled(handle);
        gdi.set_background_mode(dc, BackgroundMode::Transparent)?;
        let extent = gdi.text_extent(dc, text)?;
        let y = bounds.bottom.saturating_sub(extent.y).max(0) / 2;
        let x = if button.kind.max_check() == 0 {
            let width = if button.kind == ButtonKind::DefaultPush {
                2
            } else {
                1
            };
            frame_button(gdi, dc, bounds, width, button.pressed)?;
            bounds.right.saturating_sub(extent.x).max(0) / 2
        } else {
            gdi.pat_blt(dc, bounds, Rop3::WHITENESS)?;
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
                frame_button(gdi, dc, marker, 1, button.pressed)?;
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
            ColorRef::WHITE
        } else {
            ColorRef::BLACK
        };
        gdi.set_text_color(dc, color)?;
        if !text.is_empty() {
            gdi.text_out(dc, Point::new(x, y), text)?;
        }
        let underline = y.saturating_add(extent.y);
        if self.get_focus() == Some(handle) && underline < bounds.bottom - 1 {
            let end = x.saturating_add(extent.x).min(bounds.right);
            gdi.pat_blt(
                dc,
                Rect::new(x, underline, end, underline + 1),
                if color == ColorRef::WHITE {
                    Rop3::WHITENESS
                } else {
                    Rop3::BLACKNESS
                },
            )?;
        }
        Ok(())
    }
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
) -> Result<(), dcpu32_gdi::Error> {
    gdi.pat_blt(dc, rect, Rop3::BLACKNESS)?;
    let inside = inset(rect, width);
    if !pressed && !inside.is_empty() {
        gdi.pat_blt(dc, inside, Rop3::WHITENESS)?;
    }
    Ok(())
}
