use super::{get, get_mut, next_object_id, Context, DcHandle, Gdi, RegionHandle, State};
use crate::{CombineMode, Error, Mapping, Point, Rect, Region, RegionKind};

pub(super) struct SavedVisibility {
    dc: DcHandle,
    level: u32,
    region: OwnedVisibility,
}

#[derive(Clone, Copy)]
pub(super) struct OwnedVisibility {
    handle: RegionHandle,
    area: Region,
    explicit: bool,
}

impl OwnedVisibility {
    pub(super) fn new(handle: RegionHandle, bounds: Rect) -> Self {
        Self {
            handle,
            area: Region::rectangle(bounds),
            explicit: false,
        }
    }

    pub(super) fn clip(&self) -> Option<&Region> {
        self.explicit.then_some(&self.area)
    }

    pub(super) fn refresh_default(&mut self, bounds: Rect) {
        if !self.explicit {
            self.area = Region::rectangle(bounds);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorRef, Object, Rop3};

    #[test]
    fn owned_visibility_handles_follow_select_save_restore_and_delete() {
        let mut pixels = [0u32; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let original = gdi.inquire_vis_rgn(dc).unwrap();
        assert_eq!(
            gdi.rgn_box(original),
            Ok((RegionKind::Simple, Rect::new(0, 0, 1, 1)))
        );
        let before_bitmap = gdi.save_dc(dc).unwrap();
        let bitmap = gdi.create_bitmap(4, 2, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Ok(original));
        assert_eq!(
            gdi.rgn_box(original),
            Ok((RegionKind::Simple, Rect::new(0, 0, 4, 2)))
        );
        gdi.restore_dc(dc, before_bitmap).unwrap();
        assert_eq!(gdi.rgn_box(original).unwrap().1, Rect::new(0, 0, 1, 1));
        gdi.select_bitmap(dc, bitmap).unwrap();

        let source = gdi.create_rect_rgn(Rect::new(0, 0, 2, 2)).unwrap();
        gdi.select_vis_rgn(dc, Some(source)).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Ok(original));
        assert!(gdi.equal_rgn(source, original).unwrap());
        gdi.delete_object(Object::Region(source)).unwrap();
        assert_eq!(
            gdi.delete_object(Object::Region(original)),
            Err(Error::InUse)
        );

        assert_eq!(gdi.save_vis_rgn(dc), Ok(1));
        let working = gdi.inquire_vis_rgn(dc).unwrap();
        assert_ne!(working, original);
        assert!(gdi.equal_rgn(working, original).unwrap());
        assert_eq!(
            gdi.delete_object(Object::Region(original)),
            Err(Error::InUse)
        );
        gdi.offset_rgn(original, Point::new(2, 0)).unwrap();
        assert_eq!(gdi.rgn_box(working).unwrap().1, Rect::new(0, 0, 2, 2));
        assert_eq!(gdi.point_visible(dc, Point::new(3, 0)), Ok(false));
        gdi.combine_rgn(working, original, original, CombineMode::Copy)
            .unwrap();
        assert_eq!(gdi.point_visible(dc, Point::new(3, 0)), Ok(true));
        assert_eq!(gdi.point_visible(dc, Point::new(1, 0)), Ok(false));
        assert_eq!(gdi.save_vis_rgn(dc), Ok(2));
        let nested = gdi.inquire_vis_rgn(dc).unwrap();
        assert_ne!(nested, working);
        gdi.offset_rgn(nested, Point::new(-1, 0)).unwrap();
        gdi.restore_vis_rgn(dc).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Ok(working));
        assert_eq!(gdi.rgn_box(nested), Err(Error::InvalidHandle));
        gdi.restore_vis_rgn(dc).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Ok(original));
        assert_eq!(gdi.rgn_box(working), Err(Error::InvalidHandle));
        assert_eq!(gdi.rgn_box(original).unwrap().1, Rect::new(2, 0, 4, 2));
        gdi.select_vis_rgn(dc, None).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Ok(original));
        assert_eq!(gdi.rgn_box(original).unwrap().1, Rect::new(0, 0, 4, 2));

        gdi.save_vis_rgn(dc).unwrap();
        let current = gdi.inquire_vis_rgn(dc).unwrap();
        gdi.delete_dc(dc).unwrap();
        assert_eq!(gdi.inquire_vis_rgn(dc), Err(Error::InvalidHandle));
        assert_eq!(gdi.rgn_box(current), Err(Error::InvalidHandle));
        assert_eq!(gdi.rgn_box(original), Err(Error::InvalidHandle));
    }

    #[test]
    fn drawing_intersects_application_clip_and_children_keep_separate_save_stacks() {
        let mut pixels = [0; 48];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(12, 4, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        assert_eq!(
            gdi.set_dc_origin(dc, Point::new(3, 1)),
            Ok(Point::default())
        );

        let desktop = gdi.create_rect_rgn(Rect::new(5, 1, 11, 4)).unwrap();
        let app_clip = gdi.create_rect_rgn(Rect::new(0, 0, 6, 3)).unwrap();
        gdi.select_vis_rgn(dc, Some(desktop)).unwrap();
        gdi.select_clip_rgn(dc, Some(app_clip)).unwrap();
        assert_eq!(
            gdi.clip_box(dc),
            Ok((RegionKind::Simple, Rect::new(2, 0, 6, 3)))
        );
        assert_eq!(
            gdi.rgn_box(gdi.inquire_vis_rgn(dc).unwrap()).unwrap().1,
            Rect::new(5, 1, 11, 4)
        );
        let mut coordinates = [Point::new(2, 0)];
        gdi.lp_to_dp(dc, &mut coordinates).unwrap();
        assert_eq!(coordinates, [Point::new(2, 0)]);
        gdi.delete_object(crate::Object::Region(desktop)).unwrap();

        let level = gdi.save_dc(dc).unwrap();
        assert_eq!(gdi.save_vis_rgn(dc), Ok(1));
        assert_eq!(
            gdi.exclude_vis_rect(dc, Rect::new(6, 1, 7, 4)),
            Ok(RegionKind::Complex)
        );
        gdi.select_clip_rgn(dc, None).unwrap();
        assert_eq!(gdi.point_visible(dc, Point::new(7, 1)), Ok(true));
        gdi.restore_dc(dc, level).unwrap();
        assert_eq!(gdi.point_visible(dc, Point::new(7, 1)), Ok(false));
        assert_eq!(gdi.point_visible(dc, Point::new(3, 1)), Ok(false));

        gdi.pat_blt(dc, Rect::new(0, 0, 8, 3), Rop3::WHITENESS)
            .unwrap();
        for (offset, &raw) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let x = offset % 12;
            let expected = offset >= 12 && matches!(x, 5 | 7 | 8);
            assert_eq!(raw, if expected { ColorRef::WHITE.raw() } else { 0 });
        }
        gdi.restore_vis_rgn(dc).unwrap();
        assert_eq!(gdi.point_visible(dc, Point::new(3, 1)), Ok(true));
        assert_eq!(gdi.point_visible(dc, Point::new(7, 1)), Ok(false));
        assert_eq!(gdi.restore_vis_rgn(dc), Err(Error::InvalidParameter));
    }

    #[test]
    fn moving_origin_keeps_clipping_local_and_window_region_in_surface_coordinates() {
        let mut pixels = [0; 12];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(12, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.intersect_vis_rect(dc, Rect::new(2, 0, 7, 1)).unwrap();
        gdi.offset_vis_rgn(dc, Point::new(1, 0)).unwrap();
        gdi.intersect_clip_rect(dc, Rect::new(2, 0, 4, 1)).unwrap();
        let saved = gdi.save_dc(dc).unwrap();
        gdi.set_dc_origin(dc, Point::new(4, 0)).unwrap();
        gdi.restore_dc(dc, saved).unwrap();
        assert_eq!(gdi.dc_origin(dc), Ok(Point::new(4, 0)));
        assert_eq!(
            gdi.rgn_box(gdi.inquire_vis_rgn(dc).unwrap()).unwrap().1,
            Rect::new(3, 0, 8, 1)
        );
        gdi.pat_blt(dc, Rect::new(-4, 0, 8, 1), Rop3::WHITENESS)
            .unwrap();
        assert_eq!(
            gdi.bitmap_pixels(bitmap).unwrap(),
            [0, 0, 0, 0, 0, 0, 0xffffff, 0xffffff, 0, 0, 0, 0]
        );
    }
}

impl Gdi<'_> {
    pub fn dc_origin(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(get(&self.contexts, dc.0)?.device_origin)
    }

    /// Set the display origin in surface coordinates. Public LPtoDP and DPtoLP
    /// keep using the local device coordinates of the application's mapping.
    pub fn set_dc_origin(&mut self, dc: DcHandle, origin: Point) -> Result<Point, Error> {
        self.surface_bounds(dc)?;
        let context = get(&self.contexts, dc.0)?;
        // A desktop rectangle in surface coordinates is independent of origin.
        // Check whether moving the local application clip is representable.
        if context.state.clip.is_some() {
            self.clip_with(
                dc,
                context.state.clip.as_ref(),
                context.visible.clip(),
                origin,
            )?;
        }
        let context = get_mut(&mut self.contexts, dc.0)?;
        Ok(core::mem::replace(&mut context.device_origin, origin))
    }

    /// Configure a display view for a window's surface coordinates and
    /// compositor clip. On a class DC handover, reset the application clip
    /// and the window side of its mapping, preserving the viewport.
    pub fn bind_display_view(
        &mut self,
        dc: DcHandle,
        origin: Point,
        visible: &Region,
        reset_window: bool,
    ) -> Result<(), Error> {
        let context = get(&self.contexts, dc.0)?;
        if !matches!(context.output, super::ContextOutput::DisplayView(_)) {
            return Err(Error::InvalidParameter);
        }
        let mapping = context.state.mapping;
        let mapping = if reset_window {
            let default = Mapping::TEXT.with_mode(context.state.map_mode, context.metrics)?;
            mapping
                .with_window_origin(default.window_origin())
                .with_extents(default.window_extent(), mapping.viewport_extent())?
        } else {
            mapping
        };
        let clip = if reset_window {
            None
        } else {
            context.state.clip.as_ref()
        };
        self.clip_with(dc, clip, Some(visible), origin)?;
        let context = get_mut(&mut self.contexts, dc.0)?;
        context.state.mapping = mapping;
        if reset_window {
            context.state.clip = None;
        }
        context.device_origin = origin;
        context.visible.explicit = true;
        context.visible.area = *visible;
        Ok(())
    }

    /// Retain a view's drawing attributes while disabling its drawing area.
    pub fn detach_display_view(&mut self, dc: DcHandle) -> Result<(), Error> {
        let context = get_mut(&mut self.contexts, dc.0)?;
        if !matches!(context.output, super::ContextOutput::DisplayView(_)) {
            return Err(Error::InvalidParameter);
        }
        context.visible.explicit = true;
        context.visible.area = Region::EMPTY;
        Ok(())
    }

    pub(crate) fn drawing_mapping(&self, dc: DcHandle) -> Result<Mapping, Error> {
        let context = get(&self.contexts, dc.0)?;
        self.check_drawable(context)?;
        Ok(context
            .state
            .mapping
            .with_device_origin(context.device_origin))
    }

    pub(crate) fn drawing_state(&self, dc: DcHandle) -> Result<State, Error> {
        let mut state = State::DEFAULT;
        self.prepare_drawing_state(dc, &mut state)?;
        Ok(state)
    }

    /// Fill the caller's state directly so nested text drawing keeps one clip on its stack.
    pub(crate) fn prepare_drawing_state(&self, dc: DcHandle, state: &mut State) -> Result<(), Error> {
        let context = get(&self.contexts, dc.0)?;
        self.check_drawable(context)?;
        *state = context.state;
        state.raster_colors = self.raster_profile(context)?;
        state.hercules_brush = context.profile == crate::DeviceProfile::Hercules;
        state.mapping = state.mapping.with_device_origin(context.device_origin);
        state.brush_origin = context.brush_draw_origin();
        if let Some(visible) = context.visible.clip().filter(|_| context.state.clip.is_none()) {
            // With no application clip, only the surface bounds limit visibility.
            // Keep the region-algebra workspace off the guest's nested blit path.
            state.clip = Some(*visible);
            state.clip.as_mut().unwrap().intersect_rect(self.surface_bounds(dc)?);
        } else if context.visible.clip().is_some()
            || context.device_origin != Point::default() && state.clip.is_some()
        {
            state.clip = Some(self.effective_region(dc, context)?);
        }
        Ok(())
    }

    /// Return the DC-owned visible region. Selecting a region copies its
    /// contents into this object. Saving visibility temporarily installs a
    /// copy with a different handle and restoring releases that copy.
    pub fn inquire_vis_rgn(&self, dc: DcHandle) -> Result<RegionHandle, Error> {
        Ok(get(&self.contexts, dc.0)?.visible.handle)
    }

    pub(super) fn owned_visibility(&self, handle: RegionHandle) -> Result<&Region, Error> {
        self.contexts
            .iter()
            .flatten()
            .map(|entry| &entry.value.visible)
            .chain(
                self.saved_visible
                    .iter()
                    .flatten()
                    .map(|saved| &saved.region),
            )
            .find(|region| region.handle == handle)
            .map(|region| &region.area)
            .ok_or(Error::InvalidHandle)
    }

    pub(super) fn replace_region(
        &mut self,
        handle: RegionHandle,
        area: Region,
    ) -> Result<(), Error> {
        if let Ok(region) = get_mut(&mut self.regions, handle.0) {
            *region = area;
            return Ok(());
        }
        if let Some(dc) = self
            .contexts
            .iter()
            .flatten()
            .find(|entry| entry.value.visible.handle == handle)
            .map(|entry| DcHandle(entry.id))
        {
            return self.set_visible(dc, Some(area)).map(|_| ());
        }
        let saved = self
            .saved_visible
            .iter_mut()
            .flatten()
            .find(|entry| entry.region.handle == handle)
            .ok_or(Error::InvalidHandle)?;
        saved.region.area = area;
        saved.region.explicit = true;
        Ok(())
    }

    /// Copy a visible region in surface coordinates. Passing None restores the
    /// entire surface; the independent application clip remains in effect.
    pub fn select_vis_rgn(
        &mut self,
        dc: DcHandle,
        region: Option<RegionHandle>,
    ) -> Result<RegionKind, Error> {
        let region = region.map(|id| self.region(id).copied()).transpose()?;
        self.set_visible(dc, region)
    }

    /// Set visibility from a region that outside callers own in memory.
    pub fn select_vis_region(
        &mut self,
        dc: DcHandle,
        region: Option<&Region>,
    ) -> Result<RegionKind, Error> {
        self.set_visible(dc, region.copied())
    }

    pub fn intersect_vis_rect(&mut self, dc: DcHandle, rect: Rect) -> Result<RegionKind, Error> {
        self.change_vis_rect(dc, rect, CombineMode::And)
    }

    pub fn exclude_vis_rect(&mut self, dc: DcHandle, rect: Rect) -> Result<RegionKind, Error> {
        self.change_vis_rect(dc, rect, CombineMode::Diff)
    }

    fn change_vis_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        mode: CombineMode,
    ) -> Result<RegionKind, Error> {
        let visible = self
            .region(self.inquire_vis_rgn(dc)?)?
            .combine(&Region::rectangle(rect), mode)?;
        self.set_visible(dc, Some(visible))
    }

    pub fn offset_vis_rgn(&mut self, dc: DcHandle, delta: Point) -> Result<RegionKind, Error> {
        let region = self.region(self.inquire_vis_rgn(dc)?)?.offset(delta)?;
        self.set_visible(dc, Some(region))
    }

    pub fn save_vis_rgn(&mut self, dc: DcHandle) -> Result<u32, Error> {
        self.surface_bounds(dc)?;
        let context = get_mut(&mut self.contexts, dc.0)?;
        let slot = self
            .saved_visible
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        let level = context.visible_level + 1;
        let handle = RegionHandle(next_object_id(&mut self.next_handle)?);
        *slot = Some(SavedVisibility {
            dc,
            level,
            region: context.visible,
        });
        context.visible.handle = handle;
        context.visible_level = level;
        Ok(level)
    }

    pub fn restore_vis_rgn(&mut self, dc: DcHandle) -> Result<RegionKind, Error> {
        let level = get(&self.contexts, dc.0)?.visible_level;
        let index = self
            .saved_visible
            .iter()
            .position(|slot| {
                slot.as_ref()
                    .is_some_and(|saved| saved.dc == dc && saved.level == level)
            })
            .ok_or(Error::InvalidParameter)?;
        let mut region = self.saved_visible[index].as_ref().unwrap().region;
        let bounds = self.surface_bounds(dc)?;
        region.refresh_default(bounds);
        let context = get(&self.contexts, dc.0)?;
        let kind = self
            .clip_with(
                dc,
                context.state.clip.as_ref(),
                region.clip(),
                context.device_origin,
            )?
            .kind();
        self.saved_visible[index] = None;
        let context = get_mut(&mut self.contexts, dc.0)?;
        context.visible = region;
        context.visible_level -= 1;
        Ok(kind)
    }

    pub(super) fn discard_visible(&mut self, dc: DcHandle) {
        for slot in &mut self.saved_visible {
            if slot.as_ref().is_some_and(|saved| saved.dc == dc) {
                *slot = None;
            }
        }
    }

    fn set_visible(&mut self, dc: DcHandle, visible: Option<Region>) -> Result<RegionKind, Error> {
        let context = get(&self.contexts, dc.0)?;
        let kind = self
            .clip_with(
                dc,
                context.state.clip.as_ref(),
                visible.as_ref(),
                context.device_origin,
            )?
            .kind();
        let bounds = self.surface_bounds(dc)?;
        let current = &mut get_mut(&mut self.contexts, dc.0)?.visible;
        current.explicit = visible.is_some();
        current.area = visible.unwrap_or_else(|| Region::rectangle(bounds));
        Ok(kind)
    }

    pub(super) fn surface_bounds(&self, dc: DcHandle) -> Result<Rect, Error> {
        Ok(self.size(self.target(dc)?).bounds())
    }

    pub(super) fn effective_region(
        &self,
        dc: DcHandle,
        context: &Context,
    ) -> Result<Region, Error> {
        self.clip_with(
            dc,
            context.state.clip.as_ref(),
            context.visible.clip(),
            context.device_origin,
        )
    }

    pub(super) fn clip_with(
        &self,
        dc: DcHandle,
        clip: Option<&Region>,
        visible: Option<&Region>,
        origin: Point,
    ) -> Result<Region, Error> {
        Region::effective_clip(clip, visible, origin, self.surface_bounds(dc)?)
    }
}
