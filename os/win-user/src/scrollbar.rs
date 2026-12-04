use dcpu32_gdi::{DcHandle, Gdi, Rop3};

use crate::{
    rects::frame_edges, Class, ClassHandle, Error, Message,
    Name, Point, Rect, User, Window, WindowHandle, GRAY_PATTERN, MAX_CLASS_NAME_BYTES,
    WM_HSCROLL, WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE,
    WM_SETFOCUS, WM_USER, WM_VSCROLL,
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
pub const SBS_SIZEBOX: u32 = 8;
pub(crate) const SBS_ALIGN: u32 = 6;
pub(crate) const SBS_STYLES: u32 = 1 | SBS_ALIGN | SBS_SIZEBOX;

const SCROLL_REPEAT_TIMER: u32 = 0xfffe;
static SCROLL_REPEAT_PROC: crate::WindowProc = User::cont_scroll;
const REPEAT_DELAY_MS: u32 = 200;
const REPEAT_PERIOD_MS: u32 = 50;
pub(crate) const STANDARD_THICKNESS: i32 = 12;

pub(crate) const SCROLLBAR_CLASS: (Name<MAX_CLASS_NAME_BYTES>, Class) = (
    Name::literal(b"SCROLLBAR"),
    Class {
        procedure: |user, message| user.dispatch_builtin_class(ClassHandle::SCROLLBAR, scrollbar_window_proc, message),
    },
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScrollOrientation {
    Horizontal,
    Vertical,
}

impl ScrollOrientation {
    pub const fn notification_message(self) -> u32 {
        match self {
            Self::Horizontal => WM_HSCROLL,
            Self::Vertical => WM_VSCROLL,
        }
    }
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
    Request { code: u32, bounds: Rect, inside: bool, interval: u32, armed: bool },
    Thumb {
        grab: i32,
        origin: i32,
        pixel: i32,
        bounds: Rect,
        position: i32,
    },
}

#[derive(Clone, Copy)]
pub(crate) struct ScrollBar {
    orientation: ScrollOrientation,
    size_box: bool,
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

    fn from_style(style: u32) -> Self {
        if style & 1 == 0 { Self::Horizontal } else { Self::Vertical }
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

    pub(crate) fn scroll_frame(&self, bounds: Rect, menus: &crate::menus::Menus) -> ScrollFrame {
        let inner = self.frame_body(bounds, menus);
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
        if self.frame_style & (crate::WS_HSCROLL | crate::WS_VSCROLL) != 0 {
            for orientation in ScrollOrientation::BOTH {
                self.frame_scrollbars[orientation.index()]
                    .get_or_insert_with(|| ScrollBar::new(orientation, 100));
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

    fn position(&self, bar: ScrollBar, pixel: i32, previous: i32) -> i32 {
        let travel = i64::from(self.length - 2 * self.arrow - self.extent);
        if travel == 0 {
            return previous;
        }
        let offset = (i64::from(pixel) - i64::from(self.arrow)).clamp(0, travel);
        let range = i64::from(bar.max) - i64::from(bar.min);
        (i64::from(bar.min) + (offset * range + travel / 2) / travel) as i32
    }

    fn request_bounds(&self, code: u32) -> Rect {
        let far = self.length - self.arrow;
        let (start, end) = match code {
            SB_LINEUP => (1, self.arrow - 1),
            SB_LINEDOWN => (far + 1, self.length - 1),
            SB_PAGEUP => (self.arrow, self.thumb),
            _ => (self.thumb + self.extent, far),
        };
        self.orientation.rect(start, 1, end, self.thickness - 1)
    }

    fn strip(&self, start: i32, end: i32) -> Rect {
        self.orientation.rect(start, 0, end, self.thickness)
    }
}

impl ScrollBar {
    pub(crate) fn style(self) -> u32 {
        u32::from(self.orientation == ScrollOrientation::Vertical)
            | if self.size_box { SBS_SIZEBOX } else { 0 }
    }

    pub(crate) const fn new(orientation: ScrollOrientation, max: i32) -> Self {
        Self {
            orientation,
            size_box: false,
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
        if self.size_box {
            let corner = Rect::new(
                bounds.right.saturating_sub(STANDARD_THICKNESS),
                bounds.bottom.saturating_sub(STANDARD_THICKNESS),
                bounds.right,
                bounds.bottom,
            );
            return draw_scroll_corner(gdi, dc, corner, colors, true);
        }
        let background = colors.background;
        let frame = user.get_sys_color(crate::COLOR_WINDOWFRAME);
        let track = user.get_sys_color(crate::COLOR_SCROLLBAR);
        gdi.fill_solid_rect(dc, bounds, background)?;
        if self.min == self.max {
            return Ok(());
        }
        let layout = Layout::with_position(self, bounds, self.position);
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
        if let Some(Press::Request { bounds, inside: true, .. }) = self.press {
            gdi.pat_blt(dc, bounds, Rop3::DSTINVERT)?;
        } else if let Some(Press::Thumb { pixel, .. }) = self.press {
            let outline = layout.strip(pixel, pixel.saturating_add(layout.extent));
            user.draw_system_frame(gdi, dc, outline, crate::rects::SystemFrameStyle::Tracking)?;
        }
        Ok(())
    }
}

impl User {
    pub fn create_scrollbar(&mut self, spec: ScrollBarSpec) -> Result<WindowHandle, Error> {
        let window = self.insert_scrollbar(spec)?;
        self.finish_control_creation(window, b"", spec.visible, &[])
    }

    pub(crate) fn insert_scrollbar(&mut self, spec: ScrollBarSpec) -> Result<WindowHandle, Error> {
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
        Ok(window)
    }

    pub(crate) fn insert_styled_scrollbar(
        &mut self, parent: WindowHandle, rect: Rect, id: u32, style: u32, visible: bool,
    ) -> Result<WindowHandle, Error> {
        let rect = scrollbar_control_rect(rect, style & 0xffff)?;
        let window = self.insert_scrollbar(ScrollBarSpec {
            parent, rect, id, visible, orientation: ScrollOrientation::from_style(style),
        })?;
        let node = self.window_mut(window)?;
        node.apply_creation_style(style & !0xffff);
        node.style_metadata |= style & SBS_ALIGN;
        if style & SBS_SIZEBOX != 0 {
            let bar = node.scrollbar.as_mut().unwrap();
            bar.size_box = true;
            bar.max = 0;
        }
        Ok(window)
    }

    pub(crate) fn change_scrollbar_kind(&mut self, window: WindowHandle, style: u32) -> Result<(), Error> {
        if self.get_capture() == Some(window) {
            self.release_capture();
        }
        if self.is_window(window) {
            let bar = self.window_mut(window)?.scrollbar.as_mut().ok_or(Error::InvalidClass)?;
            bar.orientation = ScrollOrientation::from_style(style);
            bar.size_box = style & SBS_SIZEBOX != 0;
            self.invalidate_rect(window, None, true)?;
        }
        Ok(())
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
            ScrollBarTarget::Control if self.window(window)?.class == Some(ClassHandle::LISTBOX) => {
                let strip = vertical_scrollbar_rect(self.get_client_rect(window)?);
                self.invalidate_rect_or_client(window, strip);
                Ok(())
            }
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
            let press = self.window_mut(window).ok()
                .and_then(|node| node.scrollbar_slot(target).as_mut())
                .and_then(|bar| bar.press.take());
            if let Some(press) = press {
                if matches!(press, Press::Request { armed: true, .. }) {
                    let _ = self.kill_system_timer(Some(window), SCROLL_REPEAT_TIMER);
                }
                let _ = self.invalidate_scrollbar(window, target);
            }
        }
    }

    fn notify_scroll(
        &mut self,
        window: WindowHandle,
        bar_target: ScrollBarTarget,
        code: u32,
        position: i32,
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let orientation = match bar_target {
            ScrollBarTarget::Control => self.scrollbar(window, bar_target)?.orientation,
            ScrollBarTarget::Window(orientation) => orientation,
        };
        let attached = bar_target != ScrollBarTarget::Control
            || node.class != Some(ClassHandle::SCROLLBAR);
        let target = if attached { window } else { node.parent };
        let mut message = Message::window(target, orientation.notification_message(), code, position);
        message.source_window = (!attached).then_some(window);
        let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
        self.dispatch_local_message(self.stamp(message), display)?;
        Ok(())
    }

    fn press_scrollbar(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        point: Point,
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        if target == ScrollBarTarget::Control && (node.class != Some(ClassHandle::SCROLLBAR) || node.dialog_tab) {
            self.set_focus(Some(window))?;
            if self.get_focus() != Some(window) {
                return Ok(());
            }
        }
        if !self.is_input_enabled(window) || !self.is_window_content_displayed(window) {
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
        let mut press = if code == SB_THUMBTRACK {
            let previous_capture = self.get_capture();
            self.notify_scroll(window, target, SB_THUMBTRACK, bar.position, display)?;
            // The synchronous owner callback can close the control or cancel tracking.
            if self.get_capture() != previous_capture
                || !self.is_input_enabled(window)
                || !self.is_window_content_displayed(window)
            {
                return Ok(());
            }
            if let ScrollBarTarget::Window(axis) = target {
                if self.window(window)?.frame_style & axis.style() == 0 {
                    return Ok(());
                }
            }
            let current = self.scrollbar(window, target)?;
            if current.min == current.max || current.press.is_some() {
                return Ok(());
            }
            let along = bar.orientation.axes(point).0;
            let strip = layout.strip(0, layout.length);
            let bounds = Rect::new(-8, -4, strip.right.saturating_add(8), strip.bottom.saturating_add(4));
            Press::Thumb {
                grab: along - layout.thumb,
                origin: layout.thumb,
                pixel: layout.thumb,
                bounds,
                position: bar.position.clamp(current.min, current.max),
            }
        } else {
            let bounds = layout.request_bounds(code);
            Press::Request { code, bounds, inside: bounds.contains(point), interval: REPEAT_DELAY_MS, armed: false }
        };
        self.set_capture(window)?;
        if let Press::Request { inside: true, armed, .. } = &mut press {
            *armed = self.arm_scroll_repeat(window, REPEAT_DELAY_MS);
        }
        self.window_mut(window)?
            .scrollbar_slot(target)
            .as_mut()
            .unwrap()
            .press = Some(press);
        self.invalidate_scrollbar(window, target)?;
        if let Press::Request { code, inside: true, .. } = press {
            self.notify_scroll(window, target, code, 0, display)?;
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
                .scroll_frame(self.get_window_rect(window)?, &self.menus)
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
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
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
            _ => false,
        };
        if process {
            self.dispatch_scrollbar(window, ScrollBarTarget::Control, message, display)?;
        }
        Ok(process)
    }

    pub(crate) fn press_frame_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let axis = if message.wparam as i32 == crate::HTHSCROLL {
            ScrollOrientation::Horizontal
        } else {
            ScrollOrientation::Vertical
        };
        if self.get_capture().is_none() && self.window(window)?.frame_style & axis.style() != 0
        {
            self.press_scrollbar(window, ScrollBarTarget::Window(axis), message.screen_point, &mut display)?;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn dispatch_frame_scrollbar(
        &mut self,
        window: WindowHandle,
        message: Message,
        mut display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        if self.get_capture() != Some(window)
            || !matches!(
                message.id,
                WM_MOUSEMOVE | WM_LBUTTONUP | crate::WM_NCMOUSEMOVE | crate::WM_NCLBUTTONUP
            )
        {
            return Ok(false);
        }
        let node = self.window(window)?;
        let axis = ScrollOrientation::BOTH.into_iter().find(|axis| {
            node.frame_scrollbars[axis.index()].is_some_and(|bar| bar.press.is_some())
        });
        if let Some(axis) = axis {
            self.dispatch_scrollbar(window, ScrollBarTarget::Window(axis), message, &mut display)?;
        }
        Ok(axis.is_some())
    }

    fn arm_scroll_repeat(&mut self, window: WindowHandle, interval: u32) -> bool {
        self.set_system_timer(Some(window), SCROLL_REPEAT_TIMER, interval, Some(SCROLL_REPEAT_PROC)).is_ok()
    }

    pub(crate) fn dispatch_scroll_repeat_on_display(
        &mut self, message: Message, gdi: &mut Gdi<'_>, dc: DcHandle,
    ) -> Option<i32> {
        if message.id == crate::WM_SYSTIMER && message.wparam == SCROLL_REPEAT_TIMER
            && message.timer_proc == Some(crate::TimerProc(SCROLL_REPEAT_PROC))
        {
            Some(self.repeat_scroll(message, Some((gdi, dc))))
        } else {
            None
        }
    }

    fn cont_scroll(&mut self, message: Message) -> i32 {
        self.repeat_scroll(message, None)
    }

    fn repeat_scroll(&mut self, message: Message, mut display: Option<(&mut Gdi<'_>, DcHandle)>) -> i32 {
        let Some(window) = message.window.filter(|&window| self.get_capture() == Some(window)) else {
            return 0;
        };
        use ScrollBarTarget::{Control, Window as Frame};
        for target in [Control, Frame(ScrollOrientation::Horizontal), Frame(ScrollOrientation::Vertical)] {
            if let Ok(bar) = self.scrollbar(window, target) {
                if matches!(bar.press, Some(Press::Request { armed: true, .. })) {
                    let point = self.get_message_pos();
                    let point = if target == Control { self.screen_to_client(window, point) } else { Ok(point) };
                    if let Ok(point) = point {
                        let _ = self.track_scroll_request(window, target, bar, point, false, true, &mut display);
                    }
                    break;
                }
            }
        }
        0
    }

    fn track_scroll_request(
        &mut self, window: WindowHandle, target: ScrollBarTarget, bar: ScrollBar,
        point: Point, release: bool, timer: bool,
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let Some(Press::Request { code, bounds, inside, interval, armed }) = bar.press else {
            return Ok(());
        };
        let (_, point) = self.scrollbar_layout(window, target, bar, point)?;
        let hit = bounds.contains(point);
        if release {
            self.release_capture();
            return self.notify_scroll(window, target, SB_ENDSCROLL, i32::from(hit), display);
        }
        let interval = if timer { REPEAT_PERIOD_MS } else { interval };
        if hit != inside || timer {
            let armed = if hit { self.arm_scroll_repeat(window, interval) } else { armed };
            self.window_mut(window)?.scrollbar_slot(target).as_mut().unwrap().press =
                Some(Press::Request { code, bounds, inside: hit, interval, armed });
            if hit != inside {
                self.invalidate_scrollbar(window, target)?;
            }
            if hit {
                self.notify_scroll(window, target, code, 0, display)?;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn dispatch_scrollbar(
        &mut self,
        window: WindowHandle,
        target: ScrollBarTarget,
        message: Message,
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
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
            WM_LBUTTONDOWN | crate::WM_LBUTTONDBLCLK if bar.size_box => {
                if self.is_input_enabled(window) {
                    self.send_size_box_command(window, point, message.id == crate::WM_LBUTTONDBLCLK, display)?;
                }
            }
            _ if bar.min == bar.max || !self.is_input_enabled(window) => return Ok(None),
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
                self.notify_scroll(window, target, code, 0, display)?;
            }
            WM_LBUTTONDOWN | crate::WM_LBUTTONDBLCLK => {
                self.press_scrollbar(window, target, point, display)?
            }
            WM_MOUSEMOVE | WM_LBUTTONUP | crate::WM_NCMOUSEMOVE | crate::WM_NCLBUTTONUP
                if bar.press.is_some() =>
            {
                let release = matches!(message.id, WM_LBUTTONUP | crate::WM_NCLBUTTONUP);
                if let Some(Press::Thumb { grab, origin, pixel, bounds, position }) = bar.press {
                    let (layout, point) = self.scrollbar_layout(window, target, bar, point)?;
                    let next_pixel = if bounds.contains(point) {
                        let along = bar.orientation.axes(point).0;
                        along.saturating_sub(grab).clamp(layout.arrow, layout.length - layout.arrow - layout.extent)
                    } else {
                        origin
                    };
                    let mut next = position;
                    if next_pixel != pixel {
                        next = layout.position(bar, next_pixel, position);
                        self.window_mut(window)?
                            .scrollbar_slot(target)
                            .as_mut()
                            .unwrap()
                            .press = Some(Press::Thumb { grab, origin, bounds, pixel: next_pixel, position: next });
                        self.invalidate_scrollbar(window, target)?;
                        if next != position {
                            self.notify_scroll(window, target, SB_THUMBTRACK, next, display)?;
                        }
                    }
                    if release && self.get_capture() == Some(window)
                        && self.scrollbar(window, target)?.press.is_some_and(|press| matches!(press, Press::Thumb { .. }))
                    {
                        self.release_capture();
                        self.notify_scroll(window, target, SB_THUMBPOSITION, next, display)?;
                    }
                } else {
                    self.track_scroll_request(window, target, bar, point, release, false, display)?;
                }
            }
            _ => return Ok(None),
        }
        Ok(Some(0))
    }

    fn send_size_box_command(
        &mut self,
        window: WindowHandle,
        point: Point,
        double_click: bool,
        display: &mut Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let point = self.client_to_screen(window, point)?;
        let code = (if double_click { crate::SC_ZOOM } else { crate::SC_SIZE }) | crate::HTGROWBOX as u32;
        let node = self.window(window)?;
        if let Some(parent) = node.session_parent {
            let session = self.window_session.ok_or(Error::Unsupported)?;
            let source = self.session_window(window)?;
            return (session.send_size_box_command)(self, source, parent.window, code, point);
        }
        let mut message = self.stamp(Message::window(node.parent, crate::WM_SYSCOMMAND, code, 0));
        message.source_window = Some(window);
        message.screen_point = point;
        let display = display.as_mut().map(|(gdi, dc)| (&mut **gdi, *dc));
        self.dispatch_local_message(message, display)?;
        Ok(())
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

pub(crate) fn scroll_style_is_valid(style: u32) -> bool {
    style & !SBS_STYLES == 0 && style & SBS_ALIGN != SBS_ALIGN
}

fn scrollbar_control_rect(rect: Rect, style: u32) -> Result<Rect, Error> {
    if !scroll_style_is_valid(style) {
        return Err(Error::Unsupported);
    }
    let align = style & SBS_ALIGN;
    if style & SBS_SIZEBOX != 0 && align != 0 {
        let side = STANDARD_THICKNESS;
        return match align {
            2 => Ok(Rect::new(rect.left, rect.top,
                rect.left.checked_add(side).ok_or(Error::InvalidParameter)?,
                rect.top.checked_add(side).ok_or(Error::InvalidParameter)?)),
            _ => Ok(Rect::new(
                rect.right.checked_sub(side).ok_or(Error::InvalidParameter)?,
                rect.bottom.checked_sub(side).ok_or(Error::InvalidParameter)?,
                rect.right, rect.bottom)),
        };
    }
    let mut rect = rect;
    match (ScrollOrientation::from_style(style), align) {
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
    Ok(rect)
}

pub(crate) fn draw_scroll_corner(
    gdi: &mut Gdi<'_>, dc: DcHandle, bounds: Rect,
    colors: crate::control_color::ControlPaint, glyph: bool,
) -> Result<(), dcpu32_gdi::Error> {
    gdi.fill_solid_rect(dc, bounds, colors.background)?;
    if glyph && bounds.right - bounds.left > 4 && bounds.bottom - bounds.top > 4 {
        let glyph = Rect::new(bounds.left + 2, bounds.top + 2, bounds.right - 2, bounds.bottom - 2);
        for edge in frame_edges(glyph) {
            gdi.fill_solid_rect(dc, edge, colors.text)?;
        }
    }
    Ok(())
}

fn scrollbar_window_proc(user: &mut User, message: Message) -> i32 {
    let Some(window) = message.window else {
        return -1;
    };
    match user.dispatch_scrollbar(window, ScrollBarTarget::Control, message, &mut None) {
        Ok(Some(value)) => value,
        Ok(None) => user.def_window_proc(message),
        Err(_) => -1,
    }
}
