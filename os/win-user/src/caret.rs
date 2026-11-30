use dcpu32_gdi::{
    BitmapHandle, ColorRef, DcHandle, Gdi, Object, ObjectInfo, Region, RegionKind, Rop3,
};

use crate::{
    paint::with_client_dc, rects::offset_rect, windows::origin, Error, Point, Rect, User,
    WindowHandle, GRAY_PATTERN,
};

/// For the built-in shapes, a zero width or height uses the nominal border
/// size of one pixel. The caller keeps a supplied bitmap alive until replaced.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaretShape {
    Solid { width: i32, height: i32 },
    Gray { width: i32, height: i32 },
    Bitmap(BitmapHandle),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct CaretImage {
    owner: WindowHandle,
    pub(crate) rect: Rect,
    shape: CaretShape,
}

#[derive(Clone, Copy)]
struct CaretState {
    image: CaretImage,
    hidden: u32,
    phase: bool,
    deadline: u32,
}

impl CaretState {
    fn image(self) -> Option<CaretImage> {
        (self.hidden == 0 && self.phase).then_some(self.image)
    }
}

pub(crate) struct Caret {
    state: Option<CaretState>,
    interval: u32,
    painted: Option<PaintedCaret>,
}

struct PaintedCaret {
    image: CaretImage,
    display: DcHandle,
    origin: Point,
    visible: Region,
}

impl Caret {
    pub(crate) const fn new() -> Self {
        Self {
            state: None,
            interval: 500,
            painted: None,
        }
    }
}

impl User {
    /// Replace the process caret. The new caret starts hidden at the client
    /// origin. A supplied bitmap defines its own width and height.
    pub fn create_caret(
        &mut self,
        owner: WindowHandle,
        shape: CaretShape,
        gdi: &Gdi<'_>,
    ) -> Result<(), Error> {
        let window = self.window(owner)?;
        if window.class.is_none() || window.destroying {
            return Err(Error::InvalidWindow);
        }
        let (width, height) = match shape {
            CaretShape::Solid { width, height } | CaretShape::Gray { width, height } => {
                if width < 0 || height < 0 {
                    return Err(Error::InvalidParameter);
                }
                (width.max(1), height.max(1))
            }
            CaretShape::Bitmap(bitmap) => {
                let ObjectInfo::Bitmap(info) = gdi.get_object(Object::Bitmap(bitmap))? else {
                    unreachable!();
                };
                (
                    i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?,
                    i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?,
                )
            }
        };
        self.clock_anchored = true;
        self.replace_caret(Some(CaretState {
            image: CaretImage {
                owner,
                rect: Rect::new(0, 0, width, height),
                shape,
            },
            hidden: 1,
            phase: true,
            deadline: self.now.wrapping_add(self.caret.interval),
        }));
        Ok(())
    }

    pub fn destroy_caret(&mut self) -> bool {
        let existed = self.caret.state.is_some();
        self.replace_caret(None);
        existed
    }

    pub fn get_caret_pos(&self) -> Option<Point> {
        self.caret
            .state
            .map(|caret| Point::new(caret.image.rect.left, caret.image.rect.top))
    }

    pub fn set_caret_pos(&mut self, pos: Point) -> Result<bool, Error> {
        let Some(mut caret) = self.caret.state else {
            return Ok(false);
        };
        let old = caret.image.rect;
        if pos == Point::new(old.left, old.top) {
            return Ok(true);
        }
        let right = pos
            .x
            .checked_add(old.right - old.left)
            .ok_or(Error::InvalidParameter)?;
        let bottom = pos
            .y
            .checked_add(old.bottom - old.top)
            .ok_or(Error::InvalidParameter)?;
        caret.image.rect = Rect::new(pos.x, pos.y, right, bottom);
        caret.phase = true;
        caret.deadline = self.now.wrapping_add(self.caret.interval);
        self.replace_caret(Some(caret));
        Ok(true)
    }

    /// A missing owner addresses the current caret in this USER instance.
    pub fn hide_caret(&mut self, owner: Option<WindowHandle>) -> Result<bool, Error> {
        let Some(mut caret) = self.matching_caret(owner) else {
            return Ok(false);
        };
        caret.hidden = caret.hidden.checked_add(1).ok_or(Error::Capacity)?;
        self.replace_caret(Some(caret));
        Ok(true)
    }

    pub fn show_caret(&mut self, owner: Option<WindowHandle>) -> bool {
        let Some(mut caret) = self.matching_caret(owner) else {
            return false;
        };
        caret.hidden = caret.hidden.saturating_sub(1);
        self.replace_caret(Some(caret));
        true
    }

    pub fn get_caret_blink_time(&self) -> u32 {
        self.caret.interval
    }

    pub fn set_caret_blink_time(&mut self, interval_ms: u32) -> Result<(), Error> {
        if !(1..=i32::MAX as u32).contains(&interval_ms) {
            return Err(Error::InvalidParameter);
        }
        self.caret.interval = interval_ms;
        if let Some(caret) = &mut self.caret.state {
            caret.deadline = self.now.wrapping_add(interval_ms);
        }
        Ok(())
    }

    /// How long the input adapter can wait before the next visible blink.
    pub fn caret_blink_timeout(&self) -> Option<u32> {
        let caret = self.caret.state?;
        (caret.hidden == 0
            && self.is_window_visible(caret.image.owner)
            && !self.is_iconic(caret.image.owner))
        .then_some(caret.deadline.wrapping_sub(self.now))
    }

    pub(crate) fn advance_caret_blink(&mut self) {
        let Some(mut caret) = self.caret.state else {
            return;
        };
        let late = self.now.wrapping_sub(caret.deadline);
        if late <= i32::MAX as u32 {
            let interval = self.caret.interval;
            if late / interval % 2 == 0 {
                caret.phase = !caret.phase;
            }
            caret.deadline = self.now.wrapping_add(interval - late % interval);
            self.replace_caret(Some(caret));
        }
    }

    pub(crate) fn release_window_caret(&mut self, owner: WindowHandle) {
        if self.matching_caret(Some(owner)).is_some() {
            // The owner is being destroyed. Window removal already redraws
            // the exposed areas.
            self.caret.state = None;
        }
    }

    pub(crate) fn caret_shape(&self, owner: WindowHandle) -> Option<CaretShape> {
        Some(self.matching_caret(Some(owner))?.image.shape)
    }

    pub(crate) fn destroy_owned_caret(&mut self, owner: WindowHandle) {
        if self.matching_caret(Some(owner)).is_some() {
            self.destroy_caret();
        }
    }

    pub(crate) fn caret_image(&self, owner: WindowHandle) -> Option<CaretImage> {
        if self.is_iconic(owner) {
            return None;
        }
        self.matching_caret(Some(owner))?.image()
    }

    pub(crate) fn caret_overlaps_paint(
        &self,
        owner: WindowHandle,
        display: DcHandle,
        origin: Point,
        visible: &Region,
    ) -> bool {
        self.caret_image(owner).is_some_and(|image| {
            visible
                .rectangles()
                .iter()
                .any(|&rect| !image.rect.intersection(local_rect(rect, origin)).is_empty())
        }) || self.caret.painted.as_ref().is_some_and(|painted| {
            painted.display == display
                && painted.image.owner == owner
                && visible
                    .rectangles()
                    .iter()
                    .any(|&rect| painted.visible.intersects(rect))
        })
    }

    #[inline(never)]
    pub(crate) fn remove_painted_caret(
        &mut self,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        if let Some(painted) = self
            .caret
            .painted
            .as_ref()
            .filter(|painted| painted.display == display)
        {
            draw_caret(
                gdi,
                display,
                painted.image,
                painted.origin,
                &painted.visible,
            )?;
            self.caret.painted = None;
        }
        Ok(())
    }

    #[inline(never)]
    pub(crate) fn paint_caret(
        &mut self,
        owner: WindowHandle,
        gdi: &mut Gdi<'_>,
        display: DcHandle,
    ) -> Result<(), Error> {
        let Some(image) = self.caret_image(owner) else {
            return Ok(());
        };
        let origin = origin(self.client_screen_rect(owner)?);
        let mut bounds = image.rect.intersection(self.get_client_rect(owner)?);
        if bounds.is_empty() {
            return Ok(());
        }
        offset_rect(&mut bounds, origin.x, origin.y)?;
        let mut visible = self.visible_region(owner)?;
        visible.intersect_rect(bounds);
        if visible.kind() != RegionKind::Empty {
            self.remove_painted_caret(gdi, display)?;
            draw_caret(gdi, display, image, origin, &visible)?;
            self.caret.painted = Some(PaintedCaret {
                image,
                display,
                origin,
                visible,
            });
        }
        Ok(())
    }

    pub(crate) fn discard_painted_caret(&mut self) {
        self.caret.painted = None;
    }

    pub(crate) fn discard_copied_caret(&mut self, display: DcHandle, copied: &Region) {
        if let Some(painted) = self.caret.painted.as_ref() {
            if painted.display == display
                && copied
                    .rectangles()
                    .iter()
                    .any(|&rect| painted.visible.intersects(rect))
            {
                let image = painted.image;
                self.discard_painted_caret();
                self.invalidate_caret(image.owner, image.rect);
            }
        }
    }

    pub(crate) fn caret_rect(&self, owner: WindowHandle) -> Option<Rect> {
        self.matching_caret(Some(owner))
            .map(|caret| caret.image.rect)
    }

    pub(crate) fn move_caret_rect(&mut self, owner: WindowHandle, rect: Rect) {
        if let Some(mut caret) = self.matching_caret(Some(owner)) {
            caret.image.rect = rect;
            self.replace_caret(Some(caret));
        }
    }

    fn matching_caret(&self, owner: Option<WindowHandle>) -> Option<CaretState> {
        self.caret
            .state
            .filter(|state| owner.is_none_or(|owner| state.image.owner == owner))
    }

    fn replace_caret(&mut self, state: Option<CaretState>) {
        let old = self.caret.state.and_then(CaretState::image);
        let new = state.and_then(CaretState::image);
        self.caret.state = state;
        if old != new {
            if let Some(image) = old {
                self.invalidate_caret(image.owner, image.rect);
            }
            if let Some(image) = new {
                self.invalidate_caret(image.owner, image.rect);
            }
        }
    }
}

#[inline(never)]
fn draw_caret(
    gdi: &mut Gdi<'_>,
    display: DcHandle,
    image: CaretImage,
    origin: Point,
    visible: &Region,
) -> Result<(), dcpu32_gdi::Error> {
    let bounds = local_rect(visible.bounds(), origin);
    with_client_dc(gdi, display, origin, visible, |gdi, dc| {
        image.draw(gdi, dc, bounds)
    })
}

fn local_rect(screen: Rect, origin: Point) -> Rect {
    Rect::new(
        screen.left - origin.x,
        screen.top - origin.y,
        screen.right - origin.x,
        screen.bottom - origin.y,
    )
}

impl CaretImage {
    pub(crate) fn draw(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        damage: Rect,
    ) -> Result<(), dcpu32_gdi::Error> {
        let rect = self.rect.intersection(damage);
        match self.shape {
            CaretShape::Solid { .. } => gdi.pat_blt(dc, rect, Rop3::DSTINVERT),
            CaretShape::Gray { .. } => {
                gdi.set_brush_origin(dc, Point::new(0, 0))?;
                gdi.pattern_mask_blt(dc, rect, GRAY_PATTERN, Rop3::PATINVERT)
            }
            CaretShape::Bitmap(bitmap) => {
                let source = gdi.create_compatible_dc()?;
                let result = (|| {
                    gdi.select_bitmap(source, bitmap)?;
                    gdi.set_text_color(dc, ColorRef::BLACK)?;
                    gdi.set_background_color(dc, ColorRef::WHITE)?;
                    gdi.bit_blt(
                        dc,
                        rect,
                        source,
                        Point::new(rect.left - self.rect.left, rect.top - self.rect.top),
                        Rop3::SRCINVERT,
                    )
                })();
                result.and(gdi.delete_dc(source))
            }
        }
    }
}
