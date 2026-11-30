use crate::{
    masked_image::MaskedImage,
    resources::{find_display_resource, ResourceId, Resources},
    Error, KeyModifiers, Point, Rect, User, WindowHandle, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    WM_MOUSEMOVE,
};

const RT_CURSOR: ResourceId<'static> = ResourceId::Number(1);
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

pub(crate) struct CursorState {
    position: Point,
    clip: Option<Rect>,
    shape: Option<CursorHandle>,
    default_shape: Option<CursorHandle>,
    display_count: i32,
    buttons: u32,
    modifiers: KeyModifiers,
}

impl CursorState {
    pub(crate) const fn new() -> Self {
        Self {
            position: Point::new(0, 0),
            clip: None,
            shape: None,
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
        let Some(data) = find_display_resource(application, display_driver, RT_CURSOR, id)?
        else {
            return Ok(None);
        };
        // CDMAGDA's cursor divisors are both 1, independently of icon scaling.
        let (image, hotspot) = MaskedImage::parse(data, 3, false)?;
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
        if let Some(shape) = shape {
            self.cursor_shape(shape)?;
        }
        Ok(core::mem::replace(&mut self.cursor.shape, shape))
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
            self.cursor.shape = Some(shape);
        }
    }

    /// Increment or decrement the display count. A count below zero hides the pointer.
    pub fn show_cursor(&mut self, show: bool) -> i32 {
        self.cursor.display_count = if show {
            self.cursor.display_count.saturating_add(1)
        } else {
            self.cursor.display_count.saturating_sub(1)
        };
        self.cursor.display_count
    }

    /// Current cursor position. Reading queued messages does not change it.
    pub fn get_cursor_pos(&self) -> Point {
        self.cursor.position
    }

    /// Move the hotspot in screen coordinates and post a mouse move when it changes.
    pub fn set_cursor_pos(&mut self, point: Point) -> Result<(), Error> {
        let limit = self.cursor.clip.unwrap_or_else(|| self.cursor_desktop());
        let point = clamp(point, limit);
        if point != self.cursor.position {
            self.post_mouse_with_modifiers(
                WM_MOUSEMOVE,
                point,
                self.cursor.buttons,
                self.cursor.modifiers,
            )?;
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
        self.cursor.clip = clip;
        self.cursor.position = clamp(self.cursor.position, clip.unwrap_or(desktop));
        Ok(())
    }

    /// Build a transient software overlay, independent of the message queue.
    pub fn cursor_overlay(&self) -> Option<CursorOverlay<'_>> {
        if self.cursor.display_count < 0 {
            return None;
        }
        let cursor = self.cursor_shape(self.cursor.shape?).ok()?;
        let at = Point::new(
            self.cursor.position.x.checked_sub(cursor.hotspot.x)?,
            self.cursor.position.y.checked_sub(cursor.hotspot.y)?,
        );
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

    pub(crate) fn record_mouse_position(
        &mut self,
        point: Point,
        buttons: u32,
        modifiers: KeyModifiers,
    ) -> Point {
        let point = self.cursor.clip.map_or(point, |clip| clamp(point, clip));
        self.cursor.position = point;
        self.cursor.buttons = buttons;
        self.cursor.modifiers = modifiers;
        point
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
