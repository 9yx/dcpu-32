use crate::{
    masked_image::MaskedImage,
    resources::{find_display_entry, ResourceId, Resources},
    Error, KeyModifiers, Point, Rect, User, WindowHandle, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    MK_LBUTTON, MK_MBUTTON, MK_RBUTTON, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_RBUTTONDOWN, WM_MOUSEMOVE,
};

const RT_CURSOR: ResourceId<'static> = ResourceId::Number(1);
pub const IDC_WAIT: u32 = 0x7f02;
pub(crate) const CURSOR_SIDE: u32 = 32;
pub(crate) const MAX_CURSORS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(transparent)]
pub struct CursorHandle(u32);

impl CursorHandle {
    pub(crate) const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    pub const fn raw(self) -> u32 {
        self.0
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct Cursor {
    image: MaskedImage,
    hotspot: Point,
}

#[derive(Clone, Copy)]
pub struct PointerPositions {
    pub current: Point,
    pub routed: Point,
    /// Capability reported by the graphics service when available.
    pub mouse_present: Option<bool>,
}

#[derive(Clone, Copy)]
pub struct PointerSession {
    pub positions: fn() -> Result<PointerPositions, Error>,
    pub update: fn(Point) -> Result<(), Error>,
    pub clip: fn(Rect) -> Result<(), Error>,
}

pub(crate) struct CursorState {
    pub(crate) position: Point,
    pub(crate) routed_position: Point,
    relative_remainder: Point,
    clip: Option<Rect>,
    shape: Option<CursorHandle>,
    fallback_shape: Option<CursorHandle>,
    default_shape: Option<CursorHandle>,
    display_count: i32,
    buttons: u32,
    pub(crate) modifiers: KeyModifiers,
}

impl CursorState {
    pub(crate) const fn new() -> Self {
        Self {
            position: Point::new(0, 0),
            routed_position: Point::new(0, 0),
            relative_remainder: Point::new(0, 0),
            clip: None,
            shape: None,
            fallback_shape: None,
            default_shape: None,
            display_count: -1,
            buttons: 0,
            modifiers: KeyModifiers {
                shift: false,
                control: false,
            },
        }
    }
}

/// A software pointer for the current frame. Compose it over the final
/// image so window drawing never has to save pixels under the cursor.
pub struct CursorOverlay<'a> {
    image: &'a MaskedImage,
    bounds: Rect,
}

impl CursorOverlay<'_> {
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    pub fn composite_bit(&self, point: Point, background: bool) -> bool {
        if !self.bounds.contains(point) {
            return background;
        }
        self.image.composite_bit(
            (point.x - self.bounds.left) as usize,
            (point.y - self.bounds.top) as usize,
            background,
        )
    }
}

impl User {
    /// Load a cursor from its application's module or the display driver.
    pub fn load_cursor(
        &mut self,
        application: Option<&Resources<'_>>,
        display_driver: Option<&Resources<'_>>,
        id: ResourceId<'_>,
    ) -> Result<Option<CursorHandle>, Error> {
        let Some(entry) = find_display_entry(application, display_driver, RT_CURSOR, id)?
        else {
            return Ok(None);
        };
        // CDMAGDA's cursor divisors are both 1, independently of icon scaling.
        let (image, hotspot) = MaskedImage::parse(entry, 3, false)?;
        let size = image.dimensions();
        if hotspot.x >= size.x || hotspot.y >= size.y {
            return Err(Error::InvalidResource);
        }
        let cursor = Cursor { image, hotspot };
        if let Some(index) = self
            .cursors
            .iter()
            .position(|slot| slot.as_ref() == Some(&cursor))
        {
            return Ok(Some(CursorHandle(index as u32 + 1)));
        }
        let index = self
            .cursors
            .iter()
            .position(Option::is_none)
            .ok_or(Error::Capacity)?;
        self.cursors[index] = Some(cursor);
        Ok(Some(CursorHandle(index as u32 + 1)))
    }

    pub fn set_cursor(
        &mut self,
        shape: Option<CursorHandle>,
    ) -> Result<Option<CursorHandle>, Error> {
        if self.cursor.default_shape.is_none() {
            if let Some(shape) = shape {
                self.cursor_shape(shape)?;
            }
        }
        Ok(self.set_cursor_with_fallback(shape, self.cursor.default_shape))
    }

    /// OEM ordinal 406 returns the previous selection, even when its fallback was drawn.
    pub fn set_cursor_with_fallback(
        &mut self,
        shape: Option<CursorHandle>,
        fallback: Option<CursorHandle>,
    ) -> Option<CursorHandle> {
        let previous = self.cursor.shape;
        if previous != shape {
            self.replace_cursor_selection(shape, fallback);
        }
        previous
    }

    pub(crate) fn replace_cursor_selection(
        &mut self,
        shape: Option<CursorHandle>,
        fallback: Option<CursorHandle>,
    ) -> (Option<CursorHandle>, Option<CursorHandle>) {
        (
            core::mem::replace(&mut self.cursor.shape, shape),
            core::mem::replace(&mut self.cursor.fallback_shape, fallback),
        )
    }

    /// Select the driver's cursor for the desktop and non-client areas.
    pub fn set_default_cursor(
        &mut self,
        shape: Option<CursorHandle>,
    ) -> Result<Option<CursorHandle>, Error> {
        if let Some(shape) = shape {
            self.cursor_shape(shape)?;
        }
        Ok(core::mem::replace(&mut self.cursor.default_shape, shape))
    }

    pub(crate) fn select_cursor_for_mouse(
        &mut self,
        target: Option<WindowHandle>,
        point: Point,
    ) {
        if self.capture.is_some() {
            return;
        }
        let client = target.filter(|&window| {
            self.window(window).is_ok_and(|node| node.class.is_some())
                && !self.is_iconic(window)
                && self
                    .client_screen_rect(window)
                    .is_ok_and(|rect| rect.contains(point))
        });
        let shape = match client {
            Some(window) => self.class_cursor(window),
            None => self.cursor.default_shape,
        };
        if let Some(shape) = shape {
            self.set_cursor_with_fallback(Some(shape), self.cursor.default_shape);
        }
    }

    /// Increment or decrement the display count. A count below zero hides the pointer.
    pub fn show_cursor(&mut self, show: bool) -> i32 {
        if show {
            self.increment_cursor_count()
        } else {
            self.decrement_cursor_count()
        }
    }

    /// OEM USER ordinal 347, also used by ShowCursor(TRUE).
    pub fn increment_cursor_count(&mut self) -> i32 {
        self.cursor.display_count = self.cursor.display_count.wrapping_add(1);
        self.cursor.display_count
    }

    /// OEM USER ordinal 341, also used by ShowCursor(FALSE).
    pub fn decrement_cursor_count(&mut self) -> i32 {
        self.cursor.display_count = self.cursor.display_count.wrapping_sub(1);
        self.cursor.display_count
    }

    /// Current cursor position. Reading queued messages does not change it.
    pub fn get_cursor_pos(&self) -> Point {
        self.session_pointer_positions().map_or(self.cursor.position, |positions| positions.current)
    }

    /// Pointer position used to stamp new USER messages (OEM ordinal 401).
    pub fn routed_mouse_position(&self) -> Point {
        self.cursor.routed_position
    }

    pub const fn with_pointer_session(mut self, session: PointerSession) -> Self {
        self.pointer_session = Some(session);
        self
    }

    pub(crate) fn queued_pointer_position(&self) -> Point {
        self.session_pointer_positions().map_or(self.cursor.routed_position, |positions| positions.routed)
    }

    fn session_pointer_positions(&self) -> Option<PointerPositions> {
        self.pointer_session.and_then(|session| (session.positions)().ok())
    }

    /// Move the hotspot in screen coordinates and deliver motion through the session.
    pub fn set_cursor_pos(&mut self, point: Point) -> Result<(), Error> {
        let limit = self.cursor.clip.unwrap_or_else(|| self.cursor_desktop());
        let point = clamp(point, limit);
        if let Some(session) = self.pointer_session {
            (session.update)(point)?;
            let positions = (session.positions)().unwrap_or(PointerPositions {
                current: point, routed: point, mouse_present: None,
            });
            self.cursor.position = positions.current;
            self.cursor.routed_position = positions.routed;
            return Ok(());
        }
        self.cursor.routed_position = point;
        if point != self.cursor.position {
            self.cursor.position = point;
            self.route_mouse_at(
                WM_MOUSEMOVE,
                point,
                self.cursor.buttons,
                self.cursor.modifiers,
                false,
            )?;
        }
        Ok(())
    }

    /// Consume one driver sample. Flag bit zero denotes motion and bit 15
    /// selects absolute coordinates. Each reported button has down/up bits.
    /// On queue exhaustion the sample is consumed; all physical edges are applied.
    pub fn post_mouse_driver_packet(
        &mut self,
        flags: u32,
        coordinates: Point,
        button_count: u32,
        horizontal_divisor: i32,
        thresholds: Point,
    ) -> Result<(), Error> {
        let moving = flags & 1 != 0;
        let absolute = flags & 0x8000 != 0;
        if moving {
            if absolute {
                if coordinates.x as u32 > 0xffff || coordinates.y as u32 > 0xffff {
                    return Err(Error::InvalidParameter);
                }
            } else if horizontal_divisor <= 0 || thresholds.x < 0 || thresholds.y < 0 {
                return Err(Error::InvalidParameter);
            }
        }
        if !self.oem_input_enabled() {
            return Ok(());
        }
        let buttons = [
            (WM_LBUTTONDOWN, MK_LBUTTON),
            (WM_RBUTTONDOWN, MK_RBUTTON),
            (WM_MBUTTONDOWN, MK_MBUTTON),
        ];
        // The OEM loop stops after one or two buttons only on an exact count match.
        let count = match button_count { 1 => 1, 2 => 2, _ => 3 };
        let mut edges = flags >> 1;
        let mut result = Ok(());
        for &(down, mask) in &buttons[..count] {
            for release in [false, true] {
                if edges & 1 != 0 {
                    let state = if release { self.cursor.buttons & !mask } else { self.cursor.buttons | mask };
                    let event = self.route_mouse_at(
                        down + u32::from(release), self.cursor.routed_position, state, self.cursor.modifiers, true,
                    );
                    match event {
                        Err(Error::Capacity) => result = Err(Error::Capacity),
                        other => other?,
                    }
                }
                edges >>= 1;
            }
        }
        if moving {
            let motion = if absolute {
                self.post_absolute_mouse(coordinates.x as u32, coordinates.y as u32)
            } else {
                self.post_relative_mouse(coordinates, horizontal_divisor, thresholds)
            };
            motion?;
        }
        result
    }

    /// Deliver absolute OEM device coordinates in the inclusive range 0..=65535.
    pub fn post_absolute_mouse(&mut self, x: u32, y: u32) -> Result<(), Error> {
        if x > 0xffff || y > 0xffff {
            return Err(Error::InvalidParameter);
        }
        if !self.oem_input_enabled() {
            return Ok(());
        }
        let bounds = self.cursor.clip.unwrap_or_else(|| self.cursor_desktop());
        // OEM 01:5604 takes the high product word on each axis. The result
        // is the screen position itself, even when the clip origin is nonzero.
        let scale = |sample, extent: i32| ((u64::from(sample) * extent as u64) >> 16) as i32;
        let point = Point::new(scale(x, bounds.right - bounds.left), scale(y, bounds.bottom - bounds.top));
        self.cursor.position = point;
        self.route_mouse_at(WM_MOUSEMOVE, point, self.cursor.buttons, self.cursor.modifiers, true)
    }

    /// Deliver relative driver counts using CompuData USER's motion calibration.
    pub fn post_relative_mouse(
        &mut self,
        delta: Point,
        horizontal_divisor: i32,
        thresholds: Point,
    ) -> Result<(), Error> {
        if horizontal_divisor <= 0 || thresholds.x < 0 || thresholds.y < 0 {
            return Err(Error::InvalidParameter);
        }
        if !self.oem_input_enabled() {
            return Ok(());
        }
        let x_magnitude = delta.x.unsigned_abs();
        let x_threshold = thresholds.x as u32;
        // The OEM carry test skips Y when X is exactly on its threshold.
        let accelerate = x_magnitude > x_threshold
            || (x_magnitude < x_threshold && delta.y.unsigned_abs() > thresholds.y as u32);
        let factor = if accelerate { 2 } else { 1 };
        let dx = delta.x.wrapping_mul(factor);
        let dy = delta.y.wrapping_mul(factor);
        let mut point = self.cursor.position;
        let remainder = &mut self.cursor.relative_remainder;
        if dx != 0 {
            let counts = dx.wrapping_add(remainder.x);
            remainder.x = counts % horizontal_divisor;
            point.x = point.x.wrapping_add(counts / horizontal_divisor);
        }
        if dy != 0 {
            // OEM 01:5674 sign-extends the sum and stores the high word;
            // this axis has no division in the CompuData instruction stream.
            let counts = dy.wrapping_add(remainder.y);
            remainder.y = counts >> 31;
            point.y = point.y.wrapping_add(counts);
        }
        let point = clamp(point, self.cursor.clip.unwrap_or_else(|| self.cursor_desktop()));
        if point != self.cursor.position {
            self.cursor.position = point;
            self.route_mouse_at(WM_MOUSEMOVE, point, self.cursor.buttons, self.cursor.modifiers, true)?;
        }
        Ok(())
    }

    /// Restrict the hotspot to the given screen rectangle. None releases the clip.
    pub fn clip_cursor(&mut self, rectangle: Option<Rect>) -> Result<(), Error> {
        let desktop = self.cursor_desktop();
        let clip = rectangle.map(|rect| desktop.intersection(rect));
        if clip.is_some_and(Rect::is_empty) {
            return Err(Error::InvalidParameter);
        }
        if let Some(session) = self.pointer_session {
            (session.clip)(clip.unwrap_or(desktop))?;
            self.cursor.position = self.get_cursor_pos();
            return Ok(());
        }
        self.cursor.clip = clip;
        self.cursor.position = clamp(self.cursor.position, clip.unwrap_or(desktop));
        Ok(())
    }

    /// Build a transient software overlay, independent of the message queue.
    pub fn cursor_overlay(&self) -> Option<CursorOverlay<'_>> {
        if self.cursor.display_count < 0 {
            return None;
        }
        let cursor = self.cursor_shape(self.cursor.shape?).ok().or_else(|| {
            self.cursor_shape(self.cursor.fallback_shape?).ok()
        })?;
        let position = self.get_cursor_pos();
        let at = Point::new(position.x.checked_sub(cursor.hotspot.x)?, position.y.checked_sub(cursor.hotspot.y)?);
        Some(CursorOverlay {
            image: &cursor.image,
            bounds: cursor.image.bounds_at(at)?,
        })
    }

    /// Record whether the input adapter has a pointing device attached.
    pub fn set_mouse_present(&mut self, present: bool) {
        if self.mouse_present != present {
            self.mouse_click = None;
            self.cursor.buttons = 0;
            self.cursor.modifiers = KeyModifiers::default();
            for key in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON] {
                self.record_key_state(key, false);
            }
            self.show_cursor(present);
            self.mouse_present = present;
        }
    }

    pub(crate) fn clip_mouse_point(&self, point: Point) -> Point {
        self.cursor.clip.map_or(point, |clip| clamp(point, clip))
    }

    pub(crate) fn record_mouse_buttons(
        &mut self,
        buttons: u32,
        modifiers: KeyModifiers,
    ) {
        self.cursor.buttons = buttons;
        self.cursor.modifiers = modifiers;
    }

    fn cursor_desktop(&self) -> Rect {
        self.window(WindowHandle::DESKTOP).unwrap().rect
    }

    pub(crate) fn cursor_shape(&self, handle: CursorHandle) -> Result<&Cursor, Error> {
        self.cursors
            .get(handle.0.wrapping_sub(1) as usize)
            .and_then(Option::as_ref)
            .ok_or(Error::InvalidResource)
    }
}

fn clamp(point: Point, bounds: Rect) -> Point {
    Point::new(
        point.x.clamp(bounds.left, bounds.right - 1),
        point.y.clamp(bounds.top, bounds.bottom - 1),
    )
}
