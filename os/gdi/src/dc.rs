use super::{convert_points, get, get_mut, scale_extent, Gdi, State};
use crate::metafile::Command as MetafileCommand;
use crate::{
    BitmapHandle, BrushHandle, ColorRef, DcHandle, Error, FontHandle, MapMode, Object, PenHandle,
    Point,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum CoordinateSpace {
    Window,
    Viewport,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Translation {
    LogicalToDevice,
    DeviceToLogical,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum StateVariable {
    Rop2 = 0x3c,
    BackgroundMode = 0x3e,
    BackgroundColor = 0x54,
    TextColor = 0x58,
    CurrentPosition = 0x5c,
    WindowOrigin = 0x60,
    WindowExtent = 0x64,
    ViewportExtent = 0x6c,
    ViewportOrigin = 0x70,
    MapMode = 0x74,
    RelativeMode = 0x78,
    PolygonFillMode = 0x7a,
    StretchMode = 0x7c,
    BrushOrigin = 0x84,
    DeviceOrigin = 0x8e,
}

impl TryFrom<u32> for StateVariable {
    type Error = Error;

    fn try_from(selector: u32) -> Result<Self, Error> {
        // GDI.EXE segment 1:34a2–34cd sets these CL values before entering GSV.
        [
            Self::Rop2,
            Self::BackgroundMode,
            Self::BackgroundColor,
            Self::TextColor,
            Self::CurrentPosition,
            Self::WindowOrigin,
            Self::WindowExtent,
            Self::ViewportExtent,
            Self::ViewportOrigin,
            Self::MapMode,
            Self::RelativeMode,
            Self::PolygonFillMode,
            Self::StretchMode,
            Self::BrushOrigin,
            Self::DeviceOrigin,
        ]
        .into_iter()
        .find(|&variable| variable as u32 == selector)
        .ok_or(Error::InvalidParameter)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateValue {
    Word(u32),
    Color(ColorRef),
    Point(Point),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum DcLockOperation {
    Unlock = 0,
    Lock = 1,
}

#[derive(Clone, Copy)]
pub(super) struct LockedObjects {
    pub(super) bitmap: Option<BitmapHandle>,
    pen: PenHandle,
    brush: BrushHandle,
    font: Option<FontHandle>,
}

impl LockedObjects {
    fn new(state: &State) -> Self {
        Self {
            bitmap: state.bitmap,
            pen: state.pen,
            brush: state.brush,
            font: state.font,
        }
    }

    pub(super) fn uses(self, object: Object) -> bool {
        match object {
            Object::Bitmap(handle) => self.bitmap == Some(handle),
            Object::Pen(handle) => self.pen == handle,
            Object::Brush(handle) => self.brush == handle,
            Object::Font(handle) => self.font == Some(handle),
            Object::Region(_) => false,
        }
    }
}

impl Gdi<'_> {
    /// Read a DC variable by the selector used by the OEM getter thunks.
    /// Coordinates and color values retain their native widths.
    pub fn gsv_selector(&self, dc: DcHandle, selector: u32) -> Result<StateValue, Error> {
        self.gsv(dc, StateVariable::try_from(selector)?)
    }

    pub fn gsv(&self, dc: DcHandle, variable: StateVariable) -> Result<StateValue, Error> {
        let context = get(&self.contexts, dc.0)?;
        let state = &context.state;
        let value = match variable {
            StateVariable::Rop2 => StateValue::Word(state.rop2.code()),
            StateVariable::BackgroundMode => StateValue::Word(state.background_mode as u32),
            StateVariable::BackgroundColor => StateValue::Color(state.background),
            StateVariable::TextColor => StateValue::Color(state.text),
            StateVariable::CurrentPosition => StateValue::Point(state.position),
            StateVariable::WindowOrigin => StateValue::Point(state.mapping.window_origin()),
            StateVariable::WindowExtent => StateValue::Point(state.mapping.window_extent()),
            StateVariable::ViewportExtent => StateValue::Point(state.mapping.viewport_extent()),
            StateVariable::ViewportOrigin => StateValue::Point(state.mapping.viewport_origin()),
            StateVariable::MapMode => StateValue::Word(state.map_mode as u32),
            StateVariable::RelativeMode => StateValue::Word(state.rel_abs as u32),
            StateVariable::PolygonFillMode => StateValue::Word(state.fill_mode as u32),
            StateVariable::StretchMode => StateValue::Word(state.stretch_blt_mode as u32),
            StateVariable::BrushOrigin => StateValue::Point(state.brush_origin),
            StateVariable::DeviceOrigin => StateValue::Point(context.device_origin),
        };
        Ok(value)
    }

    pub fn dp_xlate(
        &self,
        dc: DcHandle,
        direction: Translation,
        points: &mut [Point],
    ) -> Result<(), Error> {
        let mapping = self.mapping(dc)?;
        convert_points(points, |point| match direction {
            Translation::LogicalToDevice => mapping.logical_to_device(point),
            Translation::DeviceToLogical => mapping.device_to_logical(point),
        })
    }

    pub fn set_win_view_ext(
        &mut self,
        dc: DcHandle,
        space: CoordinateSpace,
        extent: Point,
    ) -> Result<Point, Error> {
        let command = match space {
            CoordinateSpace::Window => MetafileCommand::SetWindowExtent(extent),
            CoordinateSpace::Viewport => MetafileCommand::SetViewportExtent(extent),
        };
        self.update_extent(dc, space, command, |_| Ok(extent))
    }

    pub fn scale_ext(
        &mut self,
        dc: DcHandle,
        space: CoordinateSpace,
        numerator: Point,
        denominator: Point,
    ) -> Result<Point, Error> {
        let command = match space {
            CoordinateSpace::Window => MetafileCommand::ScaleWindowExtent(numerator, denominator),
            CoordinateSpace::Viewport => {
                MetafileCommand::ScaleViewportExtent(numerator, denominator)
            }
        };
        self.update_extent(dc, space, command, |old| {
            scale_extent(old, numerator, denominator)
        })
    }

    fn update_extent(
        &mut self,
        dc: DcHandle,
        space: CoordinateSpace,
        command: MetafileCommand<'_>,
        extent: impl FnOnce(Point) -> Result<Point, Error>,
    ) -> Result<Point, Error> {
        let context = get_mut(&mut self.contexts, dc.0)?;
        let mut mapping = context.state.mapping;
        let old = match space {
            CoordinateSpace::Window => mapping.window_extent(),
            CoordinateSpace::Viewport => mapping.viewport_extent(),
        };
        if context.state.map_mode.custom_extents() {
            let extent = extent(old)?;
            let (window, viewport) = match space {
                CoordinateSpace::Window => (extent, mapping.viewport_extent()),
                CoordinateSpace::Viewport => (mapping.window_extent(), extent),
            };
            mapping = mapping.with_extents(window, viewport)?;
            if context.state.map_mode == MapMode::Isotropic {
                mapping = mapping.isotropic(context.metrics);
            }
        }
        self.metafiles.record(dc, command)?;
        context.state.mapping = mapping;
        Ok(old)
    }

    pub fn offset_org(
        &mut self,
        dc: DcHandle,
        space: CoordinateSpace,
        delta: Point,
    ) -> Result<Point, Error> {
        let context = get_mut(&mut self.contexts, dc.0)?;
        let mapping = context.state.mapping;
        let (old, command, updated) = match space {
            CoordinateSpace::Window => {
                let old = mapping.window_origin();
                (
                    old,
                    MetafileCommand::OffsetWindowOrigin(delta),
                    mapping.with_window_origin(old.offset(delta)?),
                )
            }
            CoordinateSpace::Viewport => {
                let old = mapping.viewport_origin();
                (
                    old,
                    MetafileCommand::OffsetViewportOrigin(delta),
                    mapping.with_viewport_origin(old.offset(delta)?),
                )
            }
        };
        self.metafiles.record(dc, command)?;
        context.state.mapping = updated;
        Ok(old)
    }

    pub fn lock_dc(&mut self, dc: DcHandle) -> Result<(), Error> {
        self.lock_unlock(dc, DcLockOperation::Lock).map(|_| ())
    }

    pub fn unlock_dc(&mut self, dc: DcHandle) -> Result<bool, Error> {
        self.lock_unlock(dc, DcLockOperation::Unlock)
    }

    /// Pin the objects selected on first entry until the outermost unlock.
    pub fn lock_unlock(&mut self, dc: DcHandle, operation: DcLockOperation) -> Result<bool, Error> {
        self.metafiles.reject_recording(dc)?;
        let context = get_mut(&mut self.contexts, dc.0)?;
        match operation {
            DcLockOperation::Lock => {
                context.lock_depth = context.lock_depth.checked_add(1).ok_or(Error::Overflow)?;
                if context.lock_depth == 1 {
                    context.locked = Some(LockedObjects::new(&context.state));
                }
                Ok(true)
            }
            DcLockOperation::Unlock => {
                if context.lock_depth == 0 {
                    return Ok(false);
                }
                context.lock_depth -= 1;
                if context.lock_depth == 0 {
                    context.locked = None;
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BackgroundMode, FillMode, MapMode, RelAbs, Rop2, StretchBltMode};

    #[test]
    fn gsv_reads_all_oem_selectors_at_full_width_and_tracks_restore_dc() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let color = ColorRef::rgb(17, 102, 204);
        let text = ColorRef::rgb(33, 88, 145);
        let current = Point::new(-91_000, 82_000);
        let window = Point::new(70_000, -80_000);
        let window_extent = Point::new(73_000, 91_000);
        let viewport = Point::new(-75_000, 85_000);
        let viewport_extent = Point::new(36_000, -42_000);
        let brush = Point::new(-72_000, -81_000);
        let origin = Point::new(77_000, 83_000);
        gdi.set_rop2(dc, Rop2::XOR_PEN).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_background_color(dc, color).unwrap();
        gdi.set_text_color(dc, text).unwrap();
        gdi.move_to(dc, current).unwrap();
        gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
        gdi.set_window_origin(dc, window).unwrap();
        gdi.set_window_extent(dc, window_extent).unwrap();
        gdi.set_viewport_origin(dc, viewport).unwrap();
        gdi.set_viewport_extent(dc, viewport_extent).unwrap();
        gdi.set_rel_abs(dc, RelAbs::Relative).unwrap();
        gdi.set_poly_fill_mode(dc, FillMode::Winding).unwrap();
        gdi.set_stretch_blt_mode(dc, StretchBltMode::WhiteOnBlack)
            .unwrap();
        gdi.set_brush_origin(dc, brush).unwrap();
        gdi.set_dc_origin(dc, origin).unwrap();

        for (selector, expected) in [
            (0x3c, StateValue::Word(7)),
            (0x3e, StateValue::Word(1)),
            (0x54, StateValue::Color(color)),
            (0x58, StateValue::Color(text)),
            (0x5c, StateValue::Point(current)),
            (0x60, StateValue::Point(window)),
            (0x64, StateValue::Point(window_extent)),
            (0x6c, StateValue::Point(viewport_extent)),
            (0x70, StateValue::Point(viewport)),
            (0x74, StateValue::Word(8)),
            (0x78, StateValue::Word(2)),
            (0x7a, StateValue::Word(2)),
            (0x7c, StateValue::Word(2)),
            (0x84, StateValue::Point(brush)),
            (0x8e, StateValue::Point(origin)),
        ] {
            assert_eq!(
                gdi.gsv_selector(dc, selector),
                Ok(expected),
                "selector {selector:#04x}"
            );
        }

        gdi.save_dc(dc).unwrap();
        gdi.set_text_color(dc, ColorRef::BLACK).unwrap();
        gdi.set_window_origin(dc, Point::default()).unwrap();
        assert_eq!(
            gdi.gsv_selector(dc, 0x58),
            Ok(StateValue::Color(ColorRef::BLACK))
        );
        assert_eq!(
            gdi.gsv_selector(dc, 0x60),
            Ok(StateValue::Point(Point::default()))
        );
        gdi.restore_dc(dc, -1).unwrap();
        assert_eq!(gdi.gsv_selector(dc, 0x58), Ok(StateValue::Color(text)));
        assert_eq!(gdi.gsv_selector(dc, 0x60), Ok(StateValue::Point(window)));
        for invalid in [0, 0x3d, 0x154, u32::MAX] {
            assert_eq!(gdi.gsv_selector(dc, invalid), Err(Error::InvalidParameter));
        }
        gdi.delete_dc(dc).unwrap();
        assert_eq!(gdi.gsv_selector(dc, 0x54), Err(Error::InvalidHandle));
    }

    #[test]
    fn internal_coordinate_helpers_and_public_wrappers_share_the_live_state() {
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
        assert_eq!(
            gdi.set_win_view_ext(dc, CoordinateSpace::Window, Point::new(2, 3)),
            Ok(Point::new(1, 1))
        );
        assert_eq!(
            gdi.scale_ext(
                dc,
                CoordinateSpace::Viewport,
                Point::new(6, -9),
                Point::new(1, 1)
            ),
            Ok(Point::new(1, 1))
        );
        assert_eq!(
            gdi.offset_org(dc, CoordinateSpace::Window, Point::new(-70_000, 80_000)),
            Ok(Point::default())
        );
        assert_eq!(
            gdi.gsv(dc, StateVariable::WindowOrigin),
            Ok(StateValue::Point(Point::new(-70_000, 80_000)))
        );
        assert_eq!(gdi.gsv(dc, StateVariable::MapMode), Ok(StateValue::Word(8)));
        assert_eq!(gdi.viewport_extent(dc).unwrap(), Point::new(6, -9));
        let mut points = [Point::new(-69_999, 80_500)];
        gdi.dp_xlate(dc, Translation::LogicalToDevice, &mut points)
            .unwrap();
        assert_eq!(points, [Point::new(3, -1500)]);
        gdi.dp_to_lp(dc, &mut points).unwrap();
        assert_eq!(points, [Point::new(-69_999, 80_500)]);
        let mut points = [Point::new(-69_999, 80_500), Point::new(i32::MAX, 0)];
        assert_eq!(gdi.lp_to_dp(dc, &mut points), Err(Error::Overflow));
        assert_eq!(points[0], Point::new(-69_999, 80_500));
        assert_eq!(
            gdi.offset_org(dc, CoordinateSpace::Window, Point::new(i32::MIN, 0)),
            Err(Error::Overflow)
        );
        assert_eq!(gdi.window_origin(dc).unwrap(), Point::new(-70_000, 80_000));
    }

    #[test]
    fn first_lock_pins_selected_objects_across_nested_calls_and_reselection() {
        let mut storage = [0];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let other = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(1, 1, &mut storage).unwrap();
        let brush = gdi.create_solid_brush(ColorRef::rgb(7, 8, 9)).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.select_brush(dc, brush).unwrap();
        assert_eq!(gdi.unlock_dc(dc), Ok(false));
        gdi.lock_dc(dc).unwrap();
        gdi.select_default_bitmap(dc).unwrap();
        gdi.select_brush(dc, BrushHandle::WHITE).unwrap();
        assert_eq!(gdi.lock_unlock(dc, DcLockOperation::Lock), Ok(true));
        assert_eq!(gdi.select_bitmap(other, bitmap), Err(Error::InUse));
        assert_eq!(gdi.delete_bitmap(bitmap), Err(Error::InUse));
        assert_eq!(gdi.delete_object(Object::Brush(brush)), Err(Error::InUse));
        assert_eq!(gdi.delete_dc(dc), Err(Error::InUse));
        assert_eq!(gdi.unlock_dc(dc), Ok(true));
        assert_eq!(gdi.delete_object(Object::Brush(brush)), Err(Error::InUse));
        assert_eq!(gdi.unlock_dc(dc), Ok(true));
        gdi.delete_object(Object::Brush(brush)).unwrap();
        assert_eq!(gdi.delete_bitmap(bitmap).unwrap().len(), 1);
        gdi.delete_dc(dc).unwrap();
        assert_eq!(gdi.unlock_dc(dc), Err(Error::InvalidHandle));
    }
}
