use dcpu32_gdi::{
    BitmapHandle, ColorRef, DcHandle, Gdi, Object, ObjectInfo, Region, RegionKind, Rop3,
};

use crate::{
    messages::{TimerCadence, OEM_TIMER_RESOLUTION_US},
    paint::with_client_dc, rects::offset_rect, windows::origin, Error, Point, Rect, User,
    Message, SessionWindow, WindowHandle, GRAY_PATTERN, SM_CXBORDER, SM_CYBORDER,
};

/// For the built-in shapes, a zero dimension uses the matching border metric.
/// The caller keeps a supplied bitmap alive until replaced.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaretShape {
    Solid { width: i32, height: i32 },
    Gray { width: i32, height: i32 },
    Bitmap(BitmapHandle),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CaretSessionUpdate {
    Claim { expected_position: Point },
    Move { position: Point },
    Release,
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
    size: Point,
    hidden: u32,
    phase: bool,
    cadence: Option<TimerCadence>,
}

impl CaretState {
    fn image(self) -> Option<CaretImage> {
        (self.hidden == 0 && self.phase).then_some(self.image)
    }
}

pub(crate) struct Caret {
    state: Option<CaretState>,
    position: Point,
    interval: u32,
    session_revision: Option<u32>,
    session_owner: Option<SessionWindow>,
    painted: Option<PaintedCaret>,
    hidden_during_update: Option<WindowHandle>,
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
            position: Point::new(0, 0),
            interval: 500,
            session_revision: None,
            session_owner: None,
            painted: None,
            hidden_during_update: None,
        }
    }
}

impl User {
    /// Replace the caret. The new caret is hidden at the saved position.
    /// A supplied bitmap defines its own width and height.
    pub fn create_caret(
        &mut self,
        owner: WindowHandle,
        shape: CaretShape,
        gdi: &Gdi<'_>,
    ) -> Result<(), Error> {
        self.create_caret_impl(owner, shape, Some(gdi))
    }

    pub(crate) fn create_gray_caret(&mut self, owner: WindowHandle, width: i32) -> Result<(), Error> {
        self.create_caret_impl(owner, CaretShape::Gray { width, height: 0 }, None)
    }

    fn create_caret_impl(
        &mut self,
        owner: WindowHandle,
        shape: CaretShape,
        gdi: Option<&Gdi<'_>>,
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
                (
                    if width == 0 { self.get_system_metrics(SM_CXBORDER) as i32 } else { width },
                    if height == 0 { self.get_system_metrics(SM_CYBORDER) as i32 } else { height },
                )
            }
            CaretShape::Bitmap(bitmap) => {
                let gdi = gdi.ok_or(Error::InvalidParameter)?;
                let ObjectInfo::Bitmap(info) = gdi.get_object(Object::Bitmap(bitmap))? else {
                    unreachable!();
                };
                (
                    i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?,
                    i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?,
                )
            }
        };
        let position = if let Some(session) = self.window_session {
            let identity = self.session_window(owner)?;
            let position = loop {
                let expected_position = (session.caret_position)()?;
                if (session.update_caret)(identity, CaretSessionUpdate::Claim { expected_position })? {
                    break expected_position;
                }
            };
            self.caret.session_owner = Some(identity);
            position
        } else {
            self.caret.position
        };
        let size = Point::new(width, height);
        self.caret.position = position;
        self.clock_anchored = true;
        self.clear_caret_timer();
        let cadence = self.arm_caret_blink(owner, self.caret.interval, self.timer_now_us);
        self.replace_caret(Some(CaretState {
            image: CaretImage {
                owner,
                rect: caret_rect_at(position, size),
                shape,
            },
            size,
            hidden: 1,
            phase: true,
            cadence,
        }));
        Ok(())
    }

    pub fn destroy_caret(&mut self) -> bool {
        let existed = self.caret.state.is_some();
        if let Some(identity) = self.caret.session_owner.take() {
            if let Some(session) = self.window_session {
                let _ = (session.update_caret)(identity, CaretSessionUpdate::Release);
            }
        }
        self.replace_caret(None);
        existed
    }

    /// Retire the local caret when the session assigns its slot elsewhere.
    pub fn receive_session_caret_owner(&mut self, owner: Option<SessionWindow>) {
        if self.caret.session_owner.is_some() && self.caret.session_owner != owner {
            self.caret.session_owner = None;
            self.replace_caret(None);
        }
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
        if pos.x.checked_add(caret.size.x).is_none() || pos.y.checked_add(caret.size.y).is_none() {
            return Err(Error::InvalidParameter);
        }
        caret.image.rect = caret_rect_at(pos, caret.size);
        self.publish_caret_position(pos)?;
        caret.phase = true;
        caret.cadence = self.arm_caret_blink(caret.image.owner, self.caret.interval, self.timer_now_us);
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
        self.rearm_caret_blink(interval_ms, self.timer_now_us)
    }

    /// Apply a new setting at the service's publication time.
    pub fn receive_session_caret_blink_time(
        &mut self, revision: u32, interval_ms: u32, changed_at: u32,
    ) -> Result<(), Error> {
        if self.caret.session_revision == Some(revision) {
            return Ok(());
        }
        if interval_ms > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        let publication_delta_ms = changed_at.wrapping_sub(self.now);
        let publication_is_current = revision != 0 && !self.oem_layer_suspended
            && publication_delta_ms <= i32::MAX as u32;
        let restart = if publication_is_current {
            let millis_us = self.timer_now_us - self.timer_now_us % 1_000;
            let publication_us = if publication_delta_ms == 0 {
                self.timer_now_us
            } else {
                millis_us.wrapping_add(u64::from(publication_delta_ms) * 1_000)
            };
            self.advance_caret_blink_at(publication_us);
            publication_us
        } else {
            self.timer_now_us
        };
        self.rearm_caret_blink(interval_ms, restart)?;
        self.caret.session_revision = Some(revision);
        Ok(())
    }

    fn rearm_caret_blink(&mut self, interval_ms: u32, now_us: u64) -> Result<(), Error> {
        if interval_ms > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        self.caret.interval = interval_ms;
        if let Some(mut caret) = self.caret.state {
            caret.cadence = self.arm_caret_blink(caret.image.owner, interval_ms, now_us);
            self.caret.state = Some(caret);
        }
        Ok(())
    }

    fn arm_caret_blink(&mut self, owner: WindowHandle, interval_ms: u32, now_us: u64) -> Option<TimerCadence> {
        if self.get_timer_resolution() == OEM_TIMER_RESOLUTION_US {
            self.arm_caret_system_timer(owner, interval_ms, now_us);
            None
        } else {
            Some(self.timer_cadence(interval_ms, now_us))
        }
    }

    /// How long the input adapter can wait before the next visible blink.
    pub fn caret_blink_timeout(&self) -> Option<u32> {
        let caret = self.caret.state?;
        if self.oem_layer_suspended || caret.hidden != 0
            || !self.is_window_content_displayed(caret.image.owner) || self.is_iconic(caret.image.owner)
        {
            return None;
        }
        match caret.cadence {
            Some(cadence) => Some(cadence.remaining_ms(self.timer_now_us)),
            None => self.caret_system_timer_timeout(caret.image.owner),
        }
    }

    pub(crate) fn defer_caret_blink(&mut self, elapsed_us: u64) {
        if let Some(cadence) = self.caret.state.as_mut().and_then(|caret| caret.cadence.as_mut()) {
            cadence.defer(elapsed_us);
        }
    }

    pub(crate) fn advance_caret_blink(&mut self) {
        self.advance_caret_blink_at(self.timer_now_us);
    }

    fn advance_caret_blink_at(&mut self, now_us: u64) {
        let Some(mut caret) = self.caret.state else {
            return;
        };
        let Some(cadence) = &mut caret.cadence else { return };
        let elapsed = cadence.take_elapsed(now_us);
        if elapsed != 0 {
            if elapsed % 2 == 1 {
                caret.phase = !caret.phase;
            }
            self.replace_caret(Some(caret));
        }
    }

    pub(crate) fn dispatch_caret_blink(&mut self, message: Message) -> i32 {
        if let Some(mut caret) = self.caret.state.filter(|caret| Some(caret.image.owner) == message.window) {
            caret.phase = !caret.phase;
            self.replace_caret(Some(caret));
        }
        0
    }

    pub(crate) fn release_window_caret(&mut self, owner: WindowHandle) {
        if self.matching_caret(Some(owner)).is_some() {
            // The owner is being destroyed. Window removal already redraws
            // the exposed areas.
            self.clear_caret_timer();
            self.caret.state = None;
            self.caret.session_owner = None;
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
        if self.caret.hidden_during_update == Some(owner) || self.is_iconic(owner) {
            return None;
        }
        self.matching_caret(Some(owner))?.image()
    }

    pub(crate) fn with_caret_hidden_on_display(
        &mut self,
        owner: WindowHandle,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        scroll: impl FnOnce(&mut Self, &mut Gdi<'_>, DcHandle) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.remove_owned_painted_caret(owner, gdi, dc)?;
        let previous = self.caret.hidden_during_update.replace(owner);
        let result = scroll(self, gdi, dc);
        self.caret.hidden_during_update = previous;
        result.and(self.paint_caret(owner, gdi, dc))
    }

    #[inline(never)]
    fn remove_owned_painted_caret(&mut self, owner: WindowHandle, gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<(), Error> {
        if let Some(painted) = self.caret.painted.as_ref()
            .filter(|painted| painted.display == dc && painted.image.owner == owner)
        {
            // A popup can have covered the old caret since it was painted.
            let visible = self.visible_region(owner)?.intersection(&painted.visible)?;
            if visible.kind() != RegionKind::Empty {
                draw_caret(gdi, dc, painted.image, painted.origin, &visible)?;
            }
            self.discard_painted_caret();
        }
        Ok(())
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

    pub(crate) fn painted_caret_region(&self, display: DcHandle) -> Option<&Region> {
        self.caret.painted.as_ref().filter(|painted| painted.display == display)
            .map(|painted| &painted.visible)
    }

    pub(crate) fn discard_copied_caret(&mut self, display: DcHandle, copied: &[Rect]) {
        if let Some(painted) = self.caret.painted.as_ref() {
            if painted.display == display
                && copied.iter().any(|&rect| painted.visible.intersects(rect))
            {
                let image = painted.image;
                self.discard_painted_caret();
                self.invalidate_rect_or_client(image.owner, image.rect);
            }
        }
    }

    pub(crate) fn move_caret_with_scroll(&mut self, owner: WindowHandle, delta: Point) {
        if let Some(mut caret) = self.matching_caret(Some(owner)) {
            let position = Point::new(
                caret.image.rect.left.saturating_add(delta.x),
                caret.image.rect.top.saturating_add(delta.y),
            );
            if self.publish_caret_position(position).is_ok() {
                caret.image.rect = caret_rect_at(position, caret.size);
                self.replace_caret(Some(caret));
            } else {
                // The scroll is already committed. Retire the local caret
                // instead of letting the caller retry the pixel move.
                self.destroy_caret();
            }
        }
    }

    fn publish_caret_position(&mut self, position: Point) -> Result<(), Error> {
        if let (Some(session), Some(identity)) = (self.window_session, self.caret.session_owner) {
            (session.update_caret)(identity, CaretSessionUpdate::Move { position })?;
        }
        self.caret.position = position;
        Ok(())
    }

    fn matching_caret(&self, owner: Option<WindowHandle>) -> Option<CaretState> {
        self.caret
            .state
            .filter(|state| owner.is_none_or(|owner| state.image.owner == owner))
    }

    fn replace_caret(&mut self, state: Option<CaretState>) {
        if state.is_none() {
            self.clear_caret_timer();
        }
        let visible = |state: CaretState| {
            state.image().filter(|image| self.caret.hidden_during_update != Some(image.owner))
        };
        let old = self.caret.state.and_then(visible);
        let new = state.and_then(visible);
        self.caret.state = state;
        if old != new {
            if let Some(image) = old {
                self.invalidate_rect_or_client(image.owner, image.rect);
            }
            if let Some(image) = new {
                self.invalidate_rect_or_client(image.owner, image.rect);
            }
        }
    }

    fn clear_caret_timer(&mut self) {
        if let Some(caret) = self.caret.state.filter(|caret| caret.cadence.is_none()) {
            self.cancel_caret_system_timer(caret.image.owner);
        }
    }
}

fn caret_rect_at(position: Point, size: Point) -> Rect {
    Rect::new(
        position.x, position.y,
        position.x.saturating_add(size.x), position.y.saturating_add(size.y),
    )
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
