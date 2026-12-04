use dcpu32_gdi::{DcHandle, Gdi};

use crate::{
    messages::is_input,
    windows::{check_rect, translate_rect},
    Error, Message, Point, Rect, User, WindowHandle, HTGROWBOX, SC_SIZE, WM_KEYDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_NCLBUTTONUP, WM_NCMOUSEMOVE,
};

#[derive(Clone, Copy)]
enum Edge {
    Near,
    Far,
}

#[derive(Clone, Copy, Default)]
struct ResizeEdges {
    x: Option<Edge>,
    y: Option<Edge>,
}

#[derive(Clone, Copy)]
pub(crate) struct WindowMove {
    pub(crate) window: WindowHandle,
    original: Rect,
    anchor: Point,
    position: Point,
    resize: Option<ResizeEdges>,
    tiled: bool,
    pub(crate) iconic: bool,
}

impl WindowMove {
    fn managed(self) -> bool {
        self.resize.is_none() && (self.tiled || self.iconic)
    }

    fn offset(self, rect: Rect) -> Result<Rect, Error> {
        let dx = i64::from(self.position.x) - i64::from(self.anchor.x);
        let dy = i64::from(self.position.y) - i64::from(self.anchor.y);
        let Some(edges) = self.resize else {
            return translate_rect(rect, dx, dy);
        };
        let offset = |coordinate, delta| {
            i32::try_from(i64::from(coordinate) + delta).map_err(|_| Error::InvalidParameter)
        };
        let mut rect = rect;
        match edges.x {
            Some(Edge::Near) => rect.left = offset(rect.left, dx)?,
            Some(Edge::Far) => rect.right = offset(rect.right, dx)?,
            None => {}
        }
        match edges.y {
            Some(Edge::Near) => rect.top = offset(rect.top, dy)?,
            Some(Edge::Far) => rect.bottom = offset(rect.bottom, dy)?,
            None => {}
        }
        check_rect(rect)?;
        Ok(rect)
    }

    fn step(&mut self, step: Point, limits: Option<Rect>) {
        if let Some(edges) = &mut self.resize {
            let original = self.original;
            let direction = match (step.x, step.y) {
                (-1, _) => (
                    Edge::Near,
                    limits.is_none_or(|area| original.left > area.left),
                ),
                (1, _) => (
                    Edge::Far,
                    limits.is_none_or(|area| original.right < area.right),
                ),
                (_, -1) => (
                    Edge::Near,
                    limits.is_none_or(|area| original.top > area.top),
                ),
                _ => (
                    Edge::Far,
                    limits.is_none_or(|area| original.bottom < area.bottom),
                ),
            };
            let (edge, anchor, position) = if step.x != 0 {
                (&mut edges.x, &mut self.anchor.x, self.position.x)
            } else {
                (&mut edges.y, &mut self.anchor.y, self.position.y)
            };
            if edge.is_none() {
                if direction.1 {
                    *edge = Some(direction.0);
                    *anchor = position;
                }
                return;
            }
        }
        // CompuData USER's move and size displacement table at DS:02E8.
        self.position.x = self.position.x.saturating_add(step.x * 8);
        self.position.y = self.position.y.saturating_add(step.y * 8);
    }

    fn follow_pointer(&mut self, point: Point, bounds: Rect, limits: Option<Rect>) {
        self.position = point;
        if let Some(edges) = &mut self.resize {
            for (edge, anchor, position, near, far, movable_near, movable_far) in [
                (
                    &mut edges.x,
                    &mut self.anchor.x,
                    point.x,
                    bounds.left,
                    bounds.right,
                    limits.is_none_or(|area| bounds.left > area.left),
                    limits.is_none_or(|area| bounds.right < area.right),
                ),
                (
                    &mut edges.y,
                    &mut self.anchor.y,
                    point.y,
                    bounds.top,
                    bounds.bottom,
                    limits.is_none_or(|area| bounds.top > area.top),
                    limits.is_none_or(|area| bounds.bottom < area.bottom),
                ),
            ] {
                if edge.is_none() {
                    if movable_near && position < near {
                        *edge = Some(Edge::Near);
                        *anchor = near;
                    } else if movable_far && position > far {
                        *edge = Some(Edge::Far);
                        *anchor = far;
                    }
                }
            }
        }
    }
}

impl User {
    pub(crate) fn begin_window_move(
        &mut self,
        window: WindowHandle,
        anchor: Point,
        command: u32,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        let node = self.window(window)?;
        let sizing = command & !0xf == SC_SIZE;
        let tiled = node.tiled;
        let iconic = node.icon_rect.is_some();
        if node.class.is_none()
            || sizing && (iconic || tiled && node.rect == self.tiled_area())
            || (tiled || iconic) && self.visible_fullscreen_window().is_some()
            || self.is_fullscreen(window)
        {
            return Err(Error::Unsupported);
        }
        if self.capture.is_some() {
            return Err(Error::InvalidWindow);
        }
        let original = node.icon_rect.unwrap_or(node.rect);
        let anchor = if !sizing && (tiled || iconic) && command & 0xf == 0 {
            Point::new(
                original.left + (original.right - original.left) / 2,
                original.top + (original.bottom - original.top) / 2,
            )
        } else {
            anchor
        };
        let resize = sizing.then(|| {
            if !tiled && command & 0xf == HTGROWBOX as u32 {
                ResizeEdges {
                    x: Some(Edge::Far),
                    y: Some(
                        if self.get_window_rect(window).is_ok_and(|bounds| {
                            node.scroll_frame(bounds, &self.menus).corner.contains(anchor)
                        }) {
                            Edge::Far
                        } else {
                            Edge::Near
                        },
                    ),
                }
            } else {
                ResizeEdges::default()
            }
        });
        self.capture_window(window, 2, iconic)?;
        self.window_move = Some(WindowMove {
            window,
            original,
            anchor,
            position: anchor,
            resize,
            tiled,
            iconic,
        });
        if iconic {
            self.invalidate_rect(window, None, true)?;
            if let Some((gdi, dc)) = display {
                let _ = self.repaint_icon_slot(window, true, gdi, dc);
            }
        }
        Ok(())
    }

    /// Screen rectangle of the transient move or resize outline for the display adapter.
    pub fn window_move_outline(&self) -> Option<Rect> {
        self.window_move_preview().map(|(outline, _)| outline)
    }

    /// Screen rectangles for the outline and the shared vertical divider, if selected.
    pub fn window_move_preview(&self) -> Option<(Rect, Option<Rect>)> {
        let tracking = self.window_move?;
        let target = self.valid_window_move(tracking)?;
        if tracking.managed() {
            return Some((target, None));
        }
        let outline = tracking
            .offset(self.get_window_rect(tracking.window).ok()?)
            .ok()?;
        let divider = if tracking.tiled {
            tracking.resize.and_then(|edges| edges.x).map(|edge| {
                let x = match edge {
                    Edge::Near => outline.left,
                    Edge::Far => outline.right - 1,
                };
                let area = self.tiled_area();
                Rect::new(x, area.top, x + 1, area.bottom)
            })
        } else {
            None
        };
        Some((outline, divider))
    }

    pub(crate) fn cancel_window_move(&mut self, window: WindowHandle) {
        if let Some(tracking) = self.window_move.filter(|tracking| tracking.window == window) {
            self.window_move = None;
            if tracking.iconic && self.is_iconic(window) {
                let _ = self.invalidate_rect(window, None, true);
            }
        }
    }

    pub(crate) fn dispatch_window_move(
        &mut self,
        window: WindowHandle,
        message: Message,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<bool, Error> {
        let Some(mut tracking) = self
            .window_move
            .filter(|tracking| tracking.window == window)
        else {
            return Ok(false);
        };
        if !is_input(message.id) {
            return Ok(false);
        }
        if !self.window_move_origin_matches(tracking) {
            self.release_capture();
            return Ok(true);
        }
        let limits = tracking.tiled.then(|| self.tiled_area());
        let previous = tracking;
        match (message.id, message.wparam) {
            (WM_KEYDOWN, 0x0d) => self.finish_window_move(tracking, display)?,
            (WM_KEYDOWN, 0x1b) => {
                self.release_capture();
            }
            (WM_MOUSEMOVE | WM_NCMOUSEMOVE | WM_LBUTTONUP | WM_NCLBUTTONUP, _) => {
                tracking.follow_pointer(
                    message.screen_point,
                    self.get_window_rect(window)?,
                    limits,
                );
                if tracking.resize.is_some() && self.valid_window_move(tracking).is_none() {
                    tracking = previous;
                }
                if matches!(message.id, WM_LBUTTONUP | WM_NCLBUTTONUP) {
                    self.finish_window_move(tracking, display)?;
                } else {
                    self.window_move = Some(tracking);
                }
            }
            (WM_KEYDOWN, key @ 0x25..=0x28) => {
                let step = match key {
                    0x25 => Point::new(-1, 0),
                    0x26 => Point::new(0, -1),
                    0x27 => Point::new(1, 0),
                    _ => Point::new(0, 1),
                };
                tracking.step(step, limits);
                if tracking.resize.is_none() || self.valid_window_move(tracking).is_some() {
                    self.window_move = Some(tracking);
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn valid_window_move(&self, tracking: WindowMove) -> Option<Rect> {
        if !self.window_move_origin_matches(tracking) {
            return None;
        }
        if tracking.managed() {
            return self
                .plan_tiled_drop(tracking.window, tracking.position)
                .map(|drop| drop.bounds());
        }
        let rect = tracking.offset(tracking.original).ok()?;
        if tracking.tiled {
            if rect != tracking.original {
                self.plan_tiled_resize(tracking.window, rect).ok()?;
            }
        } else {
            self.validate_window_move(tracking.window, rect).ok()?;
        }
        Some(rect)
    }

    fn window_move_origin_matches(&self, tracking: WindowMove) -> bool {
        self.window(tracking.window).is_ok_and(|node| {
            node.icon_rect.unwrap_or(node.rect) == tracking.original
                && node.tiled == tracking.tiled
                && node.icon_rect.is_some() == tracking.iconic
                && !self.is_fullscreen(tracking.window)
                && (!tracking.managed() || self.visible_fullscreen_window().is_none())
        })
    }

    fn finish_window_move(
        &mut self,
        tracking: WindowMove,
        display: Option<(&mut Gdi<'_>, DcHandle)>,
    ) -> Result<(), Error> {
        self.release_capture();
        if tracking.managed() {
            if self.window_move_origin_matches(tracking) {
                if let Some(drop) = self.plan_tiled_drop(tracking.window, tracking.position) {
                    self.apply_tiled_drop(tracking.window, drop, display)?;
                }
            }
            return Ok(());
        }
        if let Some(rect) = self.valid_window_move(tracking) {
            if tracking.tiled {
                if rect != tracking.original {
                    let mut layout = self.plan_tiled_resize(tracking.window, rect)?;
                    layout.prepare(self)?;
                    layout.commit_on_display(self, display)?;
                    layout.notify(self);
                }
            } else {
                self.move_window_impl(tracking.window, rect, display)?;
            }
        }
        Ok(())
    }
}
