use dcpu32_gdi::{DcHandle, Gdi, Rop3};

use crate::{
    messages::CONTROL_REPEAT_TIMER, rects::frame_edges, Class, ClassHandle, Error, Message,
    Name, Point, Rect, User, Window, WindowHandle, GRAY_PATTERN, MAX_CLASS_NAME_BYTES,
    WM_HSCROLL, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_SETFOCUS, WM_TIMER, WM_USER, WM_VSCROLL,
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
pub(crate) const STANDARD_THICKNESS: i32 = 12;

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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollBarTarget {
    Control,
    Window(ScrollOrientation),
}

pub(crate) struct ScrollFrame {
    pub(crate) bars: [Rect; 2],
    pub(crate) corner: Rect,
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
    pub(crate) const BOTH: [Self; 2] = [Self::Horizontal, Self::Vertical];

    pub(crate) fn index(self) -> usize {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
        }
    }

    fn style(self) -> u32 {
        match self {
            Self::Horizontal => crate::WS_HSCROLL,
            Self::Vertical => crate::WS_VSCROLL,
        }
    }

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

impl Window {
    pub(crate) fn reserve_scrollbars(&self, mut client: Rect) -> Rect {
        if self.frame_style & crate::WS_HSCROLL != 0 {
            client.bottom -= STANDARD_THICKNESS.min(client.bottom - client.top);
        }
        if self.frame_style & crate::WS_VSCROLL != 0 {
            client.right -= STANDARD_THICKNESS.min(client.right - client.left);
        }
        client
    }

    pub(crate) fn scroll_frame(&self, bounds: Rect) -> ScrollFrame {
        let inner = self.frame_body(bounds);
        let client = self.reserve_scrollbars(inner);
        ScrollFrame {
            bars: [
                Rect::new(inner.left, client.bottom, client.right, inner.bottom),
                Rect::new(client.right, inner.top, inner.right, client.bottom),
            ],
            corner: Rect::new(client.right, client.bottom, inner.right, inner.bottom),
        }
    }

    pub(crate) fn sync_frame_scrollbars(&mut self) {
        for orientation in ScrollOrientation::BOTH {
            let slot = &mut self.frame_scrollbars[orientation.index()];
            if self.frame_style & orientation.style() != 0
                && !slot.is_some_and(ScrollBar::is_active)
            {
                *slot = Some(ScrollBar::new(orientation, 100));
            }
        }
    }

    pub(crate) fn has_hidden_scroll_press(&self) -> bool {
        ScrollOrientation::BOTH.into_iter().any(|orientation| {
            self.frame_style & orientation.style() == 0
                && self.frame_scrollbars[orientation.index()]
                    .is_some_and(|bar| bar.press.is_some())
        })
    }

    fn scrollbar_slot(&mut self, target: ScrollBarTarget) -> &mut Option<ScrollBar> {
        match target {
            ScrollBarTarget::Control => &mut self.scrollbar,
            ScrollBarTarget::Window(orientation) => {
                &mut self.frame_scrollbars[orientation.index()]
            }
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
        let offset =
            (i64::from(along) - i64::from(grab) - i64::from(self.arrow)).clamp(0, travel);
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
        user: &User,
        bounds: Rect,
        focused: bool,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        colors: crate::control_color::ControlPaint,
    ) -> Result<(), dcpu32_gdi::Error> {
        let background = colors.background;
        let frame = user.get_sys_color(crate::COLOR_WINDOWFRAME);
        let track = user.get_sys_color(crate::COLOR_SCROLLBAR);
        gdi.fill_solid_rect(dc, bounds, background)?;
        if self.min == self.max {
            return Ok(());
        }
        let position = match self.press {
            Some(Press::Thumb { position, .. }) => position,
            _ => self.position,
        };
        let layout = Layout::with_position(self, bounds, position);
        let far = layout.length - layout.arrow;
        let track_bounds = layout.strip(layout.arrow, far);
        if colors.brush.is_some() {
            colors.erase(gdi, dc, track_bounds)?;
        } else if track == crate::system_colors::OEM_COLORS[crate::COLOR_SCROLLBAR as usize]
            && gdi.get_nearest_color(dc, track)? != track
        {
            gdi.set_brush_origin(dc, Point::new(0, 0))?;
            gdi.pattern_mask_blt(dc, track_bounds, GRAY_PATTERN, Rop3::PATCOPY)?;
        } else {
            gdi.fill_solid_rect(dc, track_bounds, track)?;
        }
        let thumb = layout.strip(layout.thumb, layout.thumb + layout.extent);
        gdi.fill_solid_rect(dc, thumb, background)?;
        for rect in [
            layout.strip(0, layout.arrow),
            layout.strip(far, layout.length),
            thumb,
        ] {
            for edge in frame_edges(rect) {
                gdi.fill_solid_rect(dc, edge, frame)?;
            }
        }
        if focused && layout.extent > 4 && layout.thickness > 4 {
            let center = layout.thumb + layout.extent / 2;
            let mark = self
                .orientation
                .rect(center, 2, center + 1, layout.thickness - 2);
            gdi.fill_solid_rect(dc, mark, frame)?;
        }
        if layout.arrow >= 3 {
            let radius = ((layout.arrow - 2) / 3).min(4);
            let cross = layout.thickness / 2;
            for row in 0..=radius {
                let start = layout.arrow / 2 - radius / 2 + row;
                let end = layout.length - 1 - start;
                for along in [start, end] {
                    let ink =
                        self.orientation
                            .rect(along, cross - row, along + 1, cross + row + 1);
                    gdi.fill_solid_rect(dc, ink, frame)?;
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

    fn scrollbar(
        &self,
        window: WindowHandle,
        target: ScrollBarTarget,
    ) -> Result<ScrollBar, Error> {
        let node = self.window(window)?;
        match target {
            ScrollBarTarget::Control => node.scrollbar,
            ScrollBarTarget::Window(orientation) => Some(
                node.frame_scrollbars[orientation.index()]
                    .unwrap_or_else(|| ScrollBar::new(orientation, 0)),
            ),
        }
        .ok_or(Error::InvalidClass)
    }

    pub fn get_scroll_pos(&self, window: WindowHandle) -> Result<i32, Error> {
        self.get_scroll_pos_for(window, ScrollBarTarget::Control)
    }

    pub fn get_scroll_pos_for(
        &self,
        window: WindowHandle,
        target: ScrollBarTarget,
    ) -> Result<i32, Error> {
        Ok(self.scrollbar(window, target)?.position)
    }

    pub fn get_scroll_range(&self, window: WindowHandle) -> Result<(i32, i32), Error> {
        self.get_scroll_range_for(window, ScrollBarTarget::Control)
    }

    pub fn get_scroll_range_for(
        &self,
        window: WindowHandle,
        target: ScrollBarTarget,
    ) -> Result<(i32, i32), Error> {
        let bar = self.scrollbar(window, target)?;
        Ok((bar.min, bar.max))
    }

    pub fn set_scroll_pos(
        &mut self,
        window: WindowHandle,
        position: i32,
        redraw: bool,
    ) -> Result<i32, Error> {
        self.set_scroll_pos_for(window, ScrollBarTarget::Control, position, redraw)
    }

    pub fn set_scroll_pos_for(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        position: i32,
        redraw: bool,
    ) -> Result<i32, Error> {
        let node = self.window_mut(window)?;
        if let ScrollBarTarget::Window(axis) = target {
            if node.frame_style & axis.style() == 0 {
                return Ok(0);
            }
        }
        let bar = node
            .scrollbar_slot(target)
            .as_mut()
            .ok_or(Error::InvalidClass)?;
        let old = core::mem::replace(&mut bar.position, position.clamp(bar.min, bar.max));
        if redraw && old != bar.position {
            self.invalidate_scrollbar(window, target)?;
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
        self.set_scroll_range_for(window, ScrollBarTarget::Control, min, max, redraw)
    }

    pub fn set_scroll_range_for(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        min: i32,
        max: i32,
        redraw: bool,
    ) -> Result<(), Error> {
        if min > max {
            return Err(Error::InvalidParameter);
        }
        let node = self.window_mut(window)?;
        let old_style = node.frame_style;
        if let ScrollBarTarget::Window(axis) = target {
            if min == max {
                return self.set_window_frame(window, old_style & !axis.style());
            }
        }
        let slot = node.scrollbar_slot(target);
        let previous = *slot;
        let mut bar = match (previous, target) {
            (Some(bar), _) => bar,
            (None, ScrollBarTarget::Window(axis)) => ScrollBar::new(axis, 100),
            _ => return Err(Error::InvalidClass),
        };
        let was_collapsed = bar.min == bar.max;
        bar.min = min;
        bar.max = max;
        bar.position = bar.position.clamp(min, max);
        if let Some(Press::Thumb { position, .. }) = &mut bar.press {
            *position = (*position).clamp(min, max);
        }
        let should_release = min == max && bar.press.is_some();
        *slot = Some(bar);
        if let ScrollBarTarget::Window(axis) = target {
            let style = old_style | axis.style();
            if let Err(error) = self.set_window_frame(window, style) {
                *self.window_mut(window)?.scrollbar_slot(target) = previous;
                return Err(error);
            }
            if style != old_style {
                return Ok(());
            }
        }
        if should_release && self.get_capture() == Some(window) {
            self.release_capture();
        }
        if redraw || was_collapsed != (min == max) {
            match target {
                ScrollBarTarget::Control => self.invalidate_rect(window, None, true)?,
                _ => self.invalidate_scrollbar(window, target)?,
            }
        }
        Ok(())
    }

    fn invalidate_scrollbar(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
    ) -> Result<(), Error> {
        match target {
            ScrollBarTarget::Control => self.invalidate_rect(window, None, false),
            ScrollBarTarget::Window(axis) => {
                let node = self.window_mut(window)?;
                if node.frame_style & axis.style() != 0 && node.icon_rect.is_none() {
                    node.non_client_dirty = true;
                    self.new_message = true;
                }
                Ok(())
            }
        }
    }

    pub(crate) fn scrollbar_capture_lost(&mut self, window: WindowHandle) {
        use ScrollBarTarget::{Control, Window as Frame};
        for target in [
            Control,
            Frame(ScrollOrientation::Horizontal),
            Frame(ScrollOrientation::Vertical),
        ] {
            if let Ok(node) = self.window_mut(window) {
                if node
                    .scrollbar_slot(target)
                    .as_mut()
                    .is_some_and(|bar| bar.press.take().is_some())
                {
                    let _ = self.cancel_window_timer(window, CONTROL_REPEAT_TIMER);
                    let _ = self.invalidate_scrollbar(window, target);
                }
            }
        }
    }

    fn notify_scroll(
        &mut self,
        window: WindowHandle,
        bar_target: ScrollBarTarget,
        code: u32,
        position: i32,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let orientation = match bar_target {
            ScrollBarTarget::Control => self.scrollbar(window, bar_target)?.orientation,
            ScrollBarTarget::Window(orientation) => orientation,
        };
        let id = match orientation {
            ScrollOrientation::Horizontal => WM_HSCROLL,
            ScrollOrientation::Vertical => WM_VSCROLL,
        };
        let attached = bar_target != ScrollBarTarget::Control
            || node.class != Some(ClassHandle::SCROLLBAR);
        let target = if attached { window } else { node.parent };
        let mut message = Message::window(target, id, code, position);
        message.source_window = (!attached).then_some(window);
        self.dispatch_message(self.stamp(message))?;
        Ok(())
    }

    fn press_scrollbar(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        point: Point,
    ) -> Result<(), Error> {
        if target == ScrollBarTarget::Control {
            self.set_focus(Some(window))?;
        }
        if (target == ScrollBarTarget::Control && self.get_focus() != Some(window))
            || !self.is_window_enabled(window)
            || !self.is_window_visible(window)
        {
            return Ok(());
        }
        let bar = self.scrollbar(window, target)?;
        if bar.min == bar.max || bar.press.is_some() {
            return Ok(());
        }
        let (layout, point) = self.scrollbar_layout(window, target, bar, point)?;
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
        self.window_mut(window)?
            .scrollbar_slot(target)
            .as_mut()
            .unwrap()
            .press = Some(press);
        self.invalidate_scrollbar(window, target)?;
        if let Press::Request(code) = press {
            let _ = self.arm_window_timer(window, CONTROL_REPEAT_TIMER, REPEAT_DELAY_MS);
            self.notify_scroll(window, target, code, 0)?;
        }
        Ok(())
    }

    fn scrollbar_layout(
        &self,
        window: WindowHandle,
        target: ScrollBarTarget,
        bar: ScrollBar,
        point: Point,
    ) -> Result<(Layout, Point), Error> {
        if let ScrollBarTarget::Window(axis) = target {
            let rect = self
                .window(window)?
                .scroll_frame(self.get_window_rect(window)?)
                .bars[axis.index()];
            let local = Point::new(
                point.x.saturating_sub(rect.left),
                point.y.saturating_sub(rect.top),
            );
            let bounds = Rect::new(0, 0, rect.right - rect.left, rect.bottom - rect.top);
            return Ok((Layout::with_position(bar, bounds, bar.position), local));
        }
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
            self.dispatch_scrollbar(window, ScrollBarTarget::Control, message)?;
        }
        Ok(process)
    }

    pub(crate) fn press_frame_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
    ) -> Result<(), Error> {
        let axis = if message.wparam as i32 == crate::HTHSCROLL {
            ScrollOrientation::Horizontal
        } else {
            ScrollOrientation::Vertical
        };
        if self.get_capture().is_none() && self.window(window)?.frame_style & axis.style() != 0
        {
            self.press_scrollbar(window, ScrollBarTarget::Window(axis), message.screen_point)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn dispatch_frame_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
    ) -> Result<bool, Error> {
        if self.get_capture() != Some(window)
            || !(matches!(
                message.id,
                WM_MOUSEMOVE | WM_LBUTTONUP | crate::WM_NCMOUSEMOVE | crate::WM_NCLBUTTONUP
            ) || message.id == WM_TIMER && message.wparam == CONTROL_REPEAT_TIMER)
        {
            return Ok(false);
        }
        let node = self.window(window)?;
        let axis = ScrollOrientation::BOTH.into_iter().find(|axis| {
            node.frame_scrollbars[axis.index()].is_some_and(|bar| bar.press.is_some())
        });
        if let Some(axis) = axis {
            self.dispatch_scrollbar(window, ScrollBarTarget::Window(axis), message)?;
        }
        Ok(axis.is_some())
    }

    #[inline(never)]
    fn dispatch_scrollbar(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        message: Message,
    ) -> Result<Option<i32>, Error> {
        let bar = self.scrollbar(window, target)?;
        let point = if target == ScrollBarTarget::Control {
            message.client_point
        } else {
            message.screen_point
        };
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
                self.notify_scroll(window, target, code, 0)?;
            }
            WM_LBUTTONDOWN | crate::WM_LBUTTONDBLCLK => {
                self.press_scrollbar(window, target, point)?
            }
            WM_MOUSEMOVE | WM_LBUTTONUP | crate::WM_NCMOUSEMOVE | crate::WM_NCLBUTTONUP
                if bar.press.is_some() =>
            {
                let release = matches!(message.id, WM_LBUTTONUP | crate::WM_NCLBUTTONUP);
                if let Some(Press::Thumb {
                    grab,
                    along,
                    position,
                }) = bar.press
                {
                    let (layout, point) = self.scrollbar_layout(window, target, bar, point)?;
                    let pointer = bar.orientation.axes(point).0;
                    let next = if pointer == along {
                        position
                    } else {
                        layout.position(bar, point, grab, position)
                    };
                    if release {
                        self.release_capture();
                        self.notify_scroll(window, target, SB_THUMBPOSITION, next)?;
                    } else if next != position {
                        self.window_mut(window)?
                            .scrollbar_slot(target)
                            .as_mut()
                            .unwrap()
                            .press = Some(Press::Thumb {
                            grab,
                            along: pointer,
                            position: next,
                        });
                        self.invalidate_scrollbar(window, target)?;
                        self.notify_scroll(window, target, SB_THUMBTRACK, next)?;
                    }
                } else if release {
                    self.release_capture();
                }
                if release && self.is_window(window) {
                    self.notify_scroll(window, target, SB_ENDSCROLL, 0)?;
                }
            }
            WM_TIMER if message.wparam == CONTROL_REPEAT_TIMER => {
                if let Some(Press::Request(code)) = bar.press {
                    let _ =
                        self.arm_window_timer(window, CONTROL_REPEAT_TIMER, REPEAT_PERIOD_MS);
                    let point = self.get_cursor_pos();
                    let point = if target == ScrollBarTarget::Control {
                        self.screen_to_client(window, point)?
                    } else {
                        point
                    };
                    let (layout, point) = self.scrollbar_layout(window, target, bar, point)?;
                    if layout.part(point) == Some(code) {
                        self.notify_scroll(window, target, code, 0)?;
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
    match user.dispatch_scrollbar(window, ScrollBarTarget::Control, message) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => -1,
    }
}
