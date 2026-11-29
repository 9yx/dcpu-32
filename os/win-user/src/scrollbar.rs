use dcpu32_gdi::{DcHandle, Gdi, Rop3};

use crate::{
    messages::CONTROL_REPEAT_TIMER, static_control::frame_edges, Class, ClassHandle, Error,
    Message, Name, Point, Rect, User, WindowHandle, GRAY_PATTERN, MAX_CLASS_NAME_BYTES, WM_HSCROLL,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_SETFOCUS, WM_TIMER,
    WM_USER, WM_VSCROLL,
};

pub const SB_LINEUP: u32 = 0;
pub const SB_LINEDOWN: u32 = 1;
pub const SB_PAGEUP: u32 = 2;
pub const SB_PAGEDOWN: u32 = 3;
pub const SB_THUMBPOSITION: u32 = 4;
pub const SB_THUMBTRACK: u32 = 5;
pub const SB_TOP: u32 = 6;
pub const SB_BOTTOM: u32 = 7;
pub const SB_ENDSCROLL: u32 = 8;

pub const SBM_SETPOS: u32 = WM_USER;
pub const SBM_GETPOS: u32 = WM_USER + 1;
pub const SBM_SETRANGE: u32 = WM_USER + 2;

const REPEAT_DELAY_MS: u32 = 350;
const REPEAT_PERIOD_MS: u32 = 60;
const STANDARD_THICKNESS: i32 = 12;

pub(crate) const SCROLLBAR_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"SCROLLBAR"),
    Class {
        procedure: scrollbar_window_proc,
    },
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollOrientation {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy)]
pub struct ScrollBarSpec {
    pub parent: WindowHandle,
    pub rect: Rect,
    pub visible: bool,
    pub id: u32,
    pub orientation: ScrollOrientation,
}

#[derive(Clone, Copy)]
enum Press {
    Request(u32),
    Thumb {
        grab: i32,
        along: i32,
        position: i32,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollBar {
    orientation: ScrollOrientation,
    min: i32,
    max: i32,
    position: i32,
    press: Option<Press>,
}

impl ScrollOrientation {
    fn axes(self, point: Point) -> (i32, i32) {
        match self {
            Self::Horizontal => (point.x, point.y),
            Self::Vertical => (point.y, point.x),
        }
    }

    fn rect(self, start: i32, across: i32, end: i32, far: i32) -> Rect {
        match self {
            Self::Horizontal => Rect::new(start, across, end, far),
            Self::Vertical => Rect::new(across, start, far, end),
        }
    }
}

struct Layout {
    orientation: ScrollOrientation,
    length: i32,
    thickness: i32,
    arrow: i32,
    thumb: i32,
    extent: i32,
}

impl Layout {
    fn with_position(bar: ScrollBar, bounds: Rect, position: i32) -> Self {
        let (length, thickness) = bar
            .orientation
            .axes(Point::new(bounds.right, bounds.bottom));
        let arrow = thickness.min(length / 2);
        let track = length - 2 * arrow;
        let extent = thickness.min(track);
        let travel = i64::from(track - extent);
        let range = i64::from(bar.max) - i64::from(bar.min);
        let relative = i64::from(position) - i64::from(bar.min);
        let offset = if range == 0 {
            0
        } else {
            (relative * travel + range / 2) / range
        };
        Self {
            orientation: bar.orientation,
            length,
            thickness,
            arrow,
            thumb: arrow + offset as i32,
            extent,
        }
    }

    fn part(&self, point: Point) -> Option<u32> {
        let (along, across) = self.orientation.axes(point);
        if !(0..self.length).contains(&along) || !(0..self.thickness).contains(&across) {
            return None;
        }
        Some(if along < self.arrow {
            SB_LINEUP
        } else if along >= self.length - self.arrow {
            SB_LINEDOWN
        } else if along < self.thumb {
            SB_PAGEUP
        } else if along >= self.thumb + self.extent {
            SB_PAGEDOWN
        } else {
            SB_THUMBTRACK
        })
    }

    fn position(&self, bar: ScrollBar, point: Point, grab: i32, previous: i32) -> i32 {
        let travel = i64::from(self.length - 2 * self.arrow - self.extent);
        if travel == 0 {
            return previous;
        }
        let (along, _) = self.orientation.axes(point);
        let offset = (i64::from(along) - i64::from(grab) - i64::from(self.arrow)).clamp(0, travel);
        let range = i64::from(bar.max) - i64::from(bar.min);
        (i64::from(bar.min) + (offset * range + travel / 2) / travel) as i32
    }

    fn strip(&self, start: i32, end: i32) -> Rect {
        self.orientation.rect(start, 0, end, self.thickness)
    }
}

impl ScrollBar {
    pub(crate) const fn new(orientation: ScrollOrientation, max: i32) -> Self {
        Self {
            orientation,
            min: 0,
            max,
            position: 0,
            press: None,
        }
    }

    pub(crate) fn is_active(self) -> bool {
        self.min != self.max
    }

    pub(crate) fn render(
        self,
        bounds: Rect,
        focused: bool,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
    ) -> Result<(), dcpu32_gdi::Error> {
        gdi.pat_blt(dc, bounds, Rop3::WHITENESS)?;
        if self.min == self.max {
            return Ok(());
        }
        let position = match self.press {
            Some(Press::Thumb { position, .. }) => position,
            _ => self.position,
        };
        let layout = Layout::with_position(self, bounds, position);
        let far = layout.length - layout.arrow;
        gdi.set_brush_origin(dc, Point::new(0, 0))?;
        gdi.pattern_mask_blt(
            dc,
            layout.strip(layout.arrow, far),
            GRAY_PATTERN,
            Rop3::PATCOPY,
        )?;
        let thumb = layout.strip(layout.thumb, layout.thumb + layout.extent);
        gdi.pat_blt(dc, thumb, Rop3::WHITENESS)?;
        for rect in [
            layout.strip(0, layout.arrow),
            layout.strip(far, layout.length),
            thumb,
        ] {
            for edge in frame_edges(rect) {
                gdi.pat_blt(dc, edge, Rop3::BLACKNESS)?;
            }
        }
        if focused && layout.extent > 4 && layout.thickness > 4 {
            let center = layout.thumb + layout.extent / 2;
            let mark = self
                .orientation
                .rect(center, 2, center + 1, layout.thickness - 2);
            gdi.pat_blt(dc, mark, Rop3::BLACKNESS)?;
        }
        if layout.arrow >= 3 {
            let radius = ((layout.arrow - 2) / 3).min(4);
            let cross = layout.thickness / 2;
            for row in 0..=radius {
                let start = layout.arrow / 2 - radius / 2 + row;
                let end = layout.length - 1 - start;
                for along in [start, end] {
                    let ink = self
                        .orientation
                        .rect(along, cross - row, along + 1, cross + row + 1);
                    gdi.pat_blt(dc, ink, Rop3::BLACKNESS)?;
                }
            }
        }
        if let Some(Press::Request(code)) = self.press {
            let pressed = match code {
                SB_LINEUP => layout.strip(0, layout.arrow),
                SB_LINEDOWN => layout.strip(far, layout.length),
                SB_PAGEUP => layout.strip(layout.arrow, layout.thumb),
                _ => layout.strip(layout.thumb + layout.extent, far),
            };
            gdi.pat_blt(dc, pressed, Rop3::DSTINVERT)?;
        }
        Ok(())
    }
}

impl User {
    pub fn create_scrollbar(&mut self, spec: ScrollBarSpec) -> Result<WindowHandle, Error> {
        if self.window(spec.parent)?.class.is_none() {
            return Err(Error::InvalidWindow);
        }
        let window = self.insert_window(
            Some(ClassHandle::SCROLLBAR),
            spec.parent,
            spec.rect,
            Name::EMPTY,
        )?;
        let node = self.window_mut(window)?;
        node.control_id = Some(spec.id);
        node.scrollbar = Some(ScrollBar::new(spec.orientation, 100));
        if spec.visible {
            self.show_window(window, true)?;
        }
        Ok(window)
    }

    fn scrollbar(&self, window: WindowHandle) -> Result<ScrollBar, Error> {
        self.window(window)?.scrollbar.ok_or(Error::InvalidClass)
    }

    pub fn get_scroll_pos(&self, window: WindowHandle) -> Result<i32, Error> {
        Ok(self.scrollbar(window)?.position)
    }

    pub fn get_scroll_range(&self, window: WindowHandle) -> Result<(i32, i32), Error> {
        let bar = self.scrollbar(window)?;
        Ok((bar.min, bar.max))
    }

    pub fn set_scroll_pos(
        &mut self,
        window: WindowHandle,
        position: i32,
        redraw: bool,
    ) -> Result<i32, Error> {
        let bar = self
            .window_mut(window)?
            .scrollbar
            .as_mut()
            .ok_or(Error::InvalidClass)?;
        let old = core::mem::replace(&mut bar.position, position.clamp(bar.min, bar.max));
        if redraw && old != bar.position {
            self.invalidate_rect(window, None, false)?;
        }
        Ok(old)
    }

    pub fn set_scroll_range(
        &mut self,
        window: WindowHandle,
        min: i32,
        max: i32,
        redraw: bool,
    ) -> Result<(), Error> {
        if min > max {
            return Err(Error::InvalidParameter);
        }
        let bar = self
            .window_mut(window)?
            .scrollbar
            .as_mut()
            .ok_or(Error::InvalidClass)?;
        let was_collapsed = bar.min == bar.max;
        bar.min = min;
        bar.max = max;
        bar.position = bar.position.clamp(min, max);
        if let Some(Press::Thumb { position, .. }) = &mut bar.press {
            *position = (*position).clamp(min, max);
        }
        let should_release = min == max && bar.press.is_some();
        if should_release && self.get_capture() == Some(window) {
            self.release_capture();
        }
        if redraw || was_collapsed != (min == max) {
            self.invalidate_rect(window, None, true)?;
        }
        Ok(())
    }

    pub(crate) fn scrollbar_capture_lost(&mut self, window: WindowHandle) {
        if let Ok(node) = self.window_mut(window) {
            if node
                .scrollbar
                .as_mut()
                .is_some_and(|bar| bar.press.take().is_some())
            {
                let _ = self.cancel_window_timer(window, CONTROL_REPEAT_TIMER);
                let _ = self.invalidate_rect(window, None, false);
            }
        }
    }

    fn notify_scroll(
        &mut self,
        window: WindowHandle,
        code: u32,
        position: i32,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let orientation = node.scrollbar.ok_or(Error::InvalidClass)?.orientation;
        let id = match orientation {
            ScrollOrientation::Horizontal => WM_HSCROLL,
            ScrollOrientation::Vertical => WM_VSCROLL,
        };
        let attached = node.class != Some(ClassHandle::SCROLLBAR);
        let target = if attached { window } else { node.parent };
        let mut message = Message::window(target, id, code, position);
        message.source_window = (!attached).then_some(window);
        self.dispatch_message(self.stamp(message))?;
        Ok(())
    }

    fn press_scrollbar(&mut self, window: WindowHandle, point: Point) -> Result<(), Error> {
        self.set_focus(Some(window))?;
        if self.get_focus() != Some(window)
            || !self.is_window_enabled(window)
            || !self.is_window_visible(window)
        {
            return Ok(());
        }
        let bar = self.scrollbar(window)?;
        if bar.min == bar.max || bar.press.is_some() {
            return Ok(());
        }
        let (layout, point) = self.scrollbar_layout(window, bar, point)?;
        let Some(code) = layout.part(point) else {
            return Ok(());
        };
        let press = if code == SB_THUMBTRACK {
            let along = bar.orientation.axes(point).0;
            Press::Thumb {
                grab: along - layout.thumb,
                along,
                position: bar.position,
            }
        } else {
            Press::Request(code)
        };
        self.set_capture(window)?;
        self.window_mut(window)?.scrollbar.as_mut().unwrap().press = Some(press);
        self.invalidate_rect(window, None, false)?;
        if let Press::Request(code) = press {
            let _ = self.arm_window_timer(window, CONTROL_REPEAT_TIMER, REPEAT_DELAY_MS);
            self.notify_scroll(window, code, 0)?;
        }
        Ok(())
    }

    fn scrollbar_layout(
        &self,
        window: WindowHandle,
        bar: ScrollBar,
        point: Point,
    ) -> Result<(Layout, Point), Error> {
        let mut bounds = self.get_client_rect(window)?;
        let mut point = point;
        if self.window(window)?.class != Some(ClassHandle::SCROLLBAR) {
            let strip = vertical_scrollbar_rect(bounds);
            point.x = point.x.saturating_sub(strip.left);
            bounds.right -= strip.left;
        }
        Ok((Layout::with_position(bar, bounds, bar.position), point))
    }

    pub(crate) fn dispatch_embedded_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
    ) -> Result<bool, Error> {
        let node = self.window(window)?;
        let Some(bar) = node.scrollbar.filter(|bar| bar.is_active()) else {
            return Ok(false);
        };
        let process = match message.id {
            WM_LBUTTONDOWN | crate::WM_LBUTTONDBLCLK => {
                bar.press.is_some()
                    || (self.get_capture().is_none()
                        && vertical_scrollbar_rect(self.get_client_rect(window)?)
                            .contains(message.client_point))
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => bar.press.is_some(),
            WM_TIMER => bar.press.is_some() && message.wparam == CONTROL_REPEAT_TIMER,
            _ => false,
        };
        if process {
            self.dispatch_scrollbar(window, message)?;
        }
        Ok(process)
    }

    fn dispatch_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
    ) -> Result<Option<i32>, Error> {
        let bar = self.scrollbar(window)?;
        match message.id {
            crate::WM_GETDLGCODE => return Ok(Some(crate::DLG_WANTARROWS)),
            SBM_SETPOS => {
                return self
                    .set_scroll_pos(window, message.wparam as i32, message.lparam != 0)
                    .map(Some)
            }
            SBM_GETPOS => return Ok(Some(bar.position)),
            SBM_SETRANGE => {
                self.set_scroll_range(window, message.wparam as i32, message.lparam, true)?
            }
            WM_SETFOCUS | WM_KILLFOCUS => self.invalidate_rect(window, None, false)?,
            _ if bar.min == bar.max || !self.is_window_enabled(window) => return Ok(None),
            WM_KEYDOWN => {
                let code = match message.wparam {
                    0x21 => SB_PAGEUP,
                    0x22 => SB_PAGEDOWN,
                    0x23 => SB_BOTTOM,
                    0x24 => SB_TOP,
                    0x25 | 0x26 => SB_LINEUP,
                    0x27 | 0x28 => SB_LINEDOWN,
                    _ => return Ok(None),
                };
                self.notify_scroll(window, code, 0)?;
            }
            WM_LBUTTONDOWN | crate::WM_LBUTTONDBLCLK => {
                self.press_scrollbar(window, message.client_point)?
            }
            WM_MOUSEMOVE | WM_LBUTTONUP if bar.press.is_some() => {
                let release = message.id == WM_LBUTTONUP;
                if let Some(Press::Thumb {
                    grab,
                    along,
                    position,
                }) = bar.press
                {
                    let (layout, point) =
                        self.scrollbar_layout(window, bar, message.client_point)?;
                    let pointer = bar.orientation.axes(point).0;
                    let next = if pointer == along {
                        position
                    } else {
                        layout.position(bar, point, grab, position)
                    };
                    if release {
                        self.release_capture();
                        self.notify_scroll(window, SB_THUMBPOSITION, next)?;
                    } else if next != position {
                        self.window_mut(window)?.scrollbar.as_mut().unwrap().press =
                            Some(Press::Thumb {
                                grab,
                                along: pointer,
                                position: next,
                            });
                        self.invalidate_rect(window, None, false)?;
                        self.notify_scroll(window, SB_THUMBTRACK, next)?;
                    }
                } else if release {
                    self.release_capture();
                }
                if release && self.is_window(window) {
                    self.notify_scroll(window, SB_ENDSCROLL, 0)?;
                }
            }
            WM_TIMER if message.wparam == CONTROL_REPEAT_TIMER => {
                if let Some(Press::Request(code)) = bar.press {
                    let _ = self.arm_window_timer(window, CONTROL_REPEAT_TIMER, REPEAT_PERIOD_MS);
                    let point = self.screen_to_client(window, self.cursor)?;
                    let (layout, point) = self.scrollbar_layout(window, bar, point)?;
                    if layout.part(point) == Some(code) {
                        self.notify_scroll(window, code, 0)?;
                    }
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }
}

pub(crate) fn vertical_scrollbar_rect(bounds: Rect) -> Rect {
    Rect::new(
        (bounds.right - STANDARD_THICKNESS).max(bounds.left + 1),
        bounds.top,
        bounds.right,
        bounds.bottom,
    )
}

pub(crate) fn dialog_scrollbar_rect(
    rect: Rect,
    style: u32,
) -> Result<(Rect, ScrollOrientation), Error> {
    if style & !7 != 0 || style & 6 == 6 {
        return Err(Error::Unsupported);
    }
    let orientation = if style & 1 == 0 {
        ScrollOrientation::Horizontal
    } else {
        ScrollOrientation::Vertical
    };
    let mut rect = rect;
    match (orientation, style & 6) {
        (ScrollOrientation::Horizontal, 2) => {
            rect.bottom = rect
                .top
                .checked_add(STANDARD_THICKNESS)
                .ok_or(Error::InvalidParameter)?
        }
        (ScrollOrientation::Horizontal, 4) => {
            rect.top = rect
                .bottom
                .checked_sub(STANDARD_THICKNESS)
                .ok_or(Error::InvalidParameter)?
        }
        (ScrollOrientation::Vertical, 2) => {
            rect.right = rect
                .left
                .checked_add(STANDARD_THICKNESS)
                .ok_or(Error::InvalidParameter)?
        }
        (ScrollOrientation::Vertical, 4) => {
            rect.left = rect
                .right
                .checked_sub(STANDARD_THICKNESS)
                .ok_or(Error::InvalidParameter)?
        }
        _ => {}
    }
    Ok((rect, orientation))
}

fn scrollbar_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(window) = message.window else {
        return -1;
    };
    match user.dispatch_scrollbar(window, message) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => -1,
    }
}
