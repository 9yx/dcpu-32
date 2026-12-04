use crate::context::{BitmapStorage, Brush, Size, State, Target};
use crate::metafile::{
    BlitBitmap, BlitRecord, Command as MetafileCommand, PathData, RecordedBrush,
};
use crate::surface::{DrawPixels, Planar, RasterColors, ReadPixels};
use crate::{
    BackgroundMode, BitmapHandle, BitmapInfo, BrushHandle, ColorRef, DcHandle, Error, Gdi,
    LogPen, Mapping, PenStyle, Point, Rect, Rop3, StretchBltMode,
};
use core::ops::Range;

enum BlitInput<'a> {
    Context(DcHandle, Rect),
    Embedded(BlitBitmap<'a>),
}

/// Read-only, device-coordinate pixels captured before a batch of drawing.
pub struct SurfaceSnapshot<'a> {
    size: Size,
    colors: RasterColors,
    background: ColorRef,
    pixels: &'a [u32],
}

enum BlitPixels<'a> {
    Surface(Target, Size),
    Scratch(&'a [u32]),
    Embedded(BlitBitmap<'a>),
}

struct BlitSource<'a> {
    rect: Rect,
    inside: Rect,
    colors: RasterColors,
    background: ColorRef,
    pixels: BlitPixels<'a>,
}

impl BlitSource<'_> {
    fn pixel(&self, gdi: &Gdi<'_>, point: Point) -> u32 {
        match self.pixels {
            BlitPixels::Surface(target, size) => {
                gdi.pixels(target).read(size.unchecked_index(point))
            }
            BlitPixels::Scratch(pixels) => {
                let width = self.inside.left.abs_diff(self.inside.right) as usize;
                pixels[(point.y - self.inside.top) as usize * width
                    + (point.x - self.inside.left) as usize]
            }
            BlitPixels::Embedded(bitmap) => bitmap.pixel(point),
        }
    }
}

impl<'a> Gdi<'a> {
    pub fn get_pixel(&self, dc: DcHandle, point: Point) -> Result<ColorRef, Error> {
        let state = self.drawing_state(dc)?;
        let device = state.mapping.logical_to_device(point)?;
        let target = self.target(dc)?;
        let index =
            visible_index(self.size(target), &state, device).ok_or(Error::InvalidParameter)?;
        Ok(state.render_color(ColorRef::from_raw(self.pixels(target).read(index))))
    }

    pub fn set_pixel(
        &mut self,
        dc: DcHandle,
        point: Point,
        color: ColorRef,
    ) -> Result<ColorRef, Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::SetPixel(point, color))?
        {
            return Ok(color);
        }
        self.draw_pixel(dc, point, color)?
            .ok_or(Error::InvalidParameter)
    }

    /// Draw a point if it is inside the current DC's clip region.
    pub fn draw_pixel_clipped(
        &mut self, dc: DcHandle, point: Point, color: ColorRef,
    ) -> Result<(), Error> {
        self.draw_pixel(dc, point, color).map(|_| ())
    }

    pub(crate) fn draw_pixel(
        &mut self,
        dc: DcHandle,
        point: Point,
        color: ColorRef,
    ) -> Result<Option<ColorRef>, Error> {
        let state = self.drawing_state(dc)?;
        let device = state.mapping.logical_to_device(point)?;
        let target = self.target(dc)?;
        let Some(index) = visible_index(self.size(target), &state, device) else {
            return Ok(None);
        };
        let color = state.render_color(color);
        self.pixels_mut(target).write(index, color.raw());
        Ok(Some(color))
    }

    pub fn line_to(&mut self, dc: DcHandle, end: Point) -> Result<(), Error> {
        if self.metafiles.is_recording(dc) {
            let state = self.state(dc)?;
            let position = state.rel_abs.resolve(state.position, end)?;
            self.metafiles.record(dc, MetafileCommand::LineTo(end))?;
            self.state_mut_for_metafile(dc)?.position = position;
            return Ok(());
        }
        let state = self.drawing_state(dc)?;
        let end = state.rel_abs.resolve(state.position, end)?;
        let start = state.mapping.logical_to_device(state.position)?;
        let mapped_end = state.mapping.logical_to_device(end)?;
        let pen = self.log_pen(state.pen)?;
        if pen.style != PenStyle::Null {
            if let Some(wide) = self.wide_pen(dc, &state, pen)? {
                self.stroke_wide(
                    dc,
                    &state,
                    pen.color,
                    &wide,
                    [start, mapped_end].into_iter(),
                )?;
            } else {
                let target = self.target(dc)?;
                let size = self.size(target);
                let clip = clipped_bounds(size, &state);
                let mut pixels = self.pixels_mut(target);
                stroke(&mut pixels, size, clip, &state, pen, (start, mapped_end), 0);
            }
        }
        self.move_to(dc, end)?;
        Ok(())
    }

    /// Polyline excludes the final endpoint and preserves the DC's current
    /// position. Relative input offsets accumulate from the current position.
    pub fn polyline(&mut self, dc: DcHandle, points: &[Point]) -> Result<(), Error> {
        if points.len() < 2 {
            return Err(Error::InvalidParameter);
        }
        if self
            .metafiles
            .record(dc, MetafileCommand::Polyline(PathData::Points(points)))?
        {
            return Ok(());
        }
        self.draw_polyline(dc, points.iter().copied())
    }

    #[inline(never)]
    pub(crate) fn draw_polyline(
        &mut self,
        dc: DcHandle,
        points: impl Iterator<Item = Point> + Clone,
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        let mut current = state.position;
        for point in points.clone() {
            current = state.rel_abs.resolve(current, point)?;
            state.mapping.logical_to_device(current)?;
        }
        let pen = self.log_pen(state.pen)?;
        if pen.style != PenStyle::Null {
            // The first pass validated every relative offset and mapping.
            let mapped = points.scan(state.position, |current, point| {
                *current = state.rel_abs.resolve(*current, point).unwrap();
                Some(state.mapping.logical_to_device(*current).unwrap())
            });
            if let Some(wide) = self.wide_pen(dc, &state, pen)? {
                return self.stroke_wide(dc, &state, pen.color, &wide, mapped);
            }
            return self.stroke_polyline(dc, &state, pen, mapped);
        }
        Ok(())
    }

    pub(crate) fn draw_device_polyline(
        &mut self,
        dc: DcHandle,
        points: &[Point],
        physical: Option<LogPen>,
    ) -> Result<(), Error> {
        if points.len() < 2 {
            return Ok(());
        }
        let state = self.drawing_state(dc)?;
        let mut pen = match physical {
            Some(pen) => pen,
            None => self.log_pen(state.pen)?,
        };
        if pen.style == PenStyle::Null {
            return Ok(());
        }
        // CDMAGDA realizes wide pens as solid physical pens. The GDI
        // constructs any wide outline before issuing a device primitive.
        if pen.width.x.unsigned_abs() >= 2 {
            pen.style = PenStyle::Solid;
        }
        self.stroke_polyline(dc, &state, pen, points.iter().copied())
    }

    fn stroke_polyline(
        &mut self,
        dc: DcHandle,
        state: &State,
        pen: LogPen,
        mut points: impl Iterator<Item = Point>,
    ) -> Result<(), Error> {
        let target = self.target(dc)?;
        let size = self.size(target);
        let clip = clipped_bounds(size, state);
        let mut pixels = self.pixels_mut(target);
        let mut start = points.next().ok_or(Error::InvalidParameter)?;
        let mut phase = 0;
        for end in points {
            stroke(&mut pixels, size, clip, state, pen, (start, end), phase);
            phase = phase.wrapping_add(line_steps(start, end));
            start = end;
        }
        Ok(())
    }

    /// Rectangle excludes the logical right and bottom edges. A one-pixel pen
    /// paints the perimeter once, including under non-idempotent mix modes.
    pub fn rectangle(&mut self, dc: DcHandle, rect: Rect) -> Result<(), Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::Rectangle(rect))?
        {
            return Ok(());
        }
        let state = self.drawing_state(dc)?;
        if rect.is_empty() {
            return Ok(());
        }
        let device = state.mapping.map_rect(rect)?.normalized();
        if device.is_empty() {
            return Ok(());
        }
        let pen = self.log_pen(state.pen)?;
        let wide = self.wide_pen(dc, &state, pen)?;
        let brush = self.brush(state.brush)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let bounds = wide.as_ref().map_or(device, |pen| pen.bounds(device));
        let draw = bounds.intersection(clipped_bounds(size, &state));
        let path = [
            Point::new(device.left, device.top),
            Point::new(device.right - 1, device.top),
            Point::new(device.right - 1, device.bottom - 1),
            Point::new(device.left, device.bottom - 1),
            Point::new(device.left, device.top),
        ];
        let mut pixels = self.pixels_mut(target);
        for y in draw.top..draw.bottom {
            for x in draw.left..draw.right {
                let point = Point::new(x, y);
                if !state.visible(point) {
                    continue;
                }
                let color = if let Some(wide) = &wide {
                    if wide.covers(point, path.into_iter()) {
                        Some(pen.color)
                    } else if device.contains(point) {
                        brush.pixel(point, &state)
                    } else {
                        None
                    }
                } else {
                    match rectangle_step(device, point).filter(|_| pen.style != PenStyle::Null)
                    {
                        Some(phase) => pen.raster_ink(phase, &state),
                        None => brush.pixel(point, &state),
                    }
                };
                if let Some(color) = color {
                    pixels.update(size.unchecked_index(point), |old| {
                        state.mix_color(color, old)
                    });
                }
            }
        }
        Ok(())
    }

    fn stroke_wide(
        &mut self,
        dc: DcHandle,
        state: &State,
        color: ColorRef,
        pen: &crate::wide_pen::WidePen,
        path: impl Iterator<Item = Point> + Clone,
    ) -> Result<(), Error> {
        let mut points = path.clone();
        let Some(first) = points.next() else {
            return Ok(());
        };
        let mut centerline = Rect::new(first.x, first.y, first.x, first.y);
        for point in points {
            centerline.left = centerline.left.min(point.x);
            centerline.top = centerline.top.min(point.y);
            centerline.right = centerline.right.max(point.x);
            centerline.bottom = centerline.bottom.max(point.y);
        }
        let target = self.target(dc)?;
        let size = self.size(target);
        let draw = pen
            .bounds(centerline)
            .intersection(clipped_bounds(size, state));
        let mut pixels = self.pixels_mut(target);
        for y in draw.top..draw.bottom {
            for x in draw.left..draw.right {
                let point = Point::new(x, y);
                if state.visible(point) && pen.covers(point, path.clone()) {
                    pixels.update(size.unchecked_index(point), |old| {
                        state.mix_color(color, old)
                    });
                }
            }
        }
        Ok(())
    }

    pub fn pat_blt(&mut self, dc: DcHandle, rect: Rect, rop: Rop3) -> Result<(), Error> {
        if rop.uses_source() {
            return Err(Error::InvalidParameter);
        }
        if self
            .metafiles
            .record(dc, MetafileCommand::PatBlt(rect, rop))?
        {
            return Ok(());
        }
        self.blit(dc, rect, None, None, rop, &mut [])
    }

    /// Copy an explicit brush into logical rectangles without changing the DC selection.
    pub fn pat_copy_rects(
        &mut self,
        dc: DcHandle,
        rects: &[Rect],
        brush: BrushHandle,
    ) -> Result<(), Error> {
        let mut rects = rects
            .iter()
            .copied()
            .filter(|rect| !rect.is_empty())
            .peekable();
        if self.metafiles.is_recording(dc) {
            let previous = self.state(dc)?.brush;
            let paint = self.brush(brush)?;
            let before = self.brush(previous)?;
            let selected = RecordedBrush::snapshot(brush, self.log_brush(brush)?, &paint);
            let restored =
                RecordedBrush::snapshot(previous, self.log_brush(previous)?, &before);
            if rects.peek().is_none() {
                return Ok(());
            }
            let commands = core::iter::once(selected.selection())
                .chain(rects.map(|rect| MetafileCommand::PatBlt(rect, Rop3::PATCOPY)))
                .chain(core::iter::once(restored.selection()));
            return self.metafiles.record_all(dc, commands);
        }

        let state = self.drawing_state(dc)?;
        for rect in rects.clone() {
            state.mapping.map_rect(rect)?;
        }
        self.realize_brush(dc, brush, state.background)?;
        let brush = self.brush(brush)?;
        for rect in rects {
            self.blit_with_state(dc, rect, None, Some(brush), Rop3::PATCOPY, &mut [], &state)?;
        }
        Ok(())
    }

    /// Fill a rectangle on a drawable DC without allocating or selecting a brush.
    pub fn fill_solid_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        color: ColorRef,
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let draw = state
            .mapping
            .map_rect(rect)?
            .normalized()
            .intersection(clipped_bounds(size, &state));
        let color = state.render_color(color).raw();
        let mut pixels = self.pixels_mut(target);
        for y in draw.top..draw.bottom {
            for x in draw.left..draw.right {
                let point = Point::new(x, y);
                if state.visible(point) {
                    pixels.write(size.unchecked_index(point), color);
                }
            }
        }
        Ok(())
    }

    /// Erase a client rectangle in device units using a brush aligned to
    /// the window origin. Preserve the DC attributes and brush realization.
    pub fn erase_client_background(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        brush: BrushHandle,
    ) -> Result<bool, Error> {
        let brush = self.brush(brush)?;
        self.erase_client_with_brush(dc, rect, brush)
    }

    /// Erase with a system color realized for the destination device.
    pub fn erase_client_background_color(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        color: ColorRef,
    ) -> Result<bool, Error> {
        let brush = if self.drawing_state(dc)?.hercules_brush {
            monochrome_pattern(crate::driver_dispatch::dither_brush(color))
        } else {
            Brush::Solid(color)
        };
        self.erase_client_with_brush(dc, rect, brush)
    }

    fn erase_client_with_brush(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        mut brush: Brush,
    ) -> Result<bool, Error> {
        if matches!(brush, Brush::Null) {
            return Ok(false);
        }
        if let Some(alignment) = brush.alignment() {
            *alignment = Brush::UNREALIZED;
        }
        let mut state = self.drawing_state(dc)?;
        let origin = self.dc_origin(dc)?;
        state.mapping = Mapping::TEXT.with_device_origin(origin);
        state.brush_origin = origin;
        state.background_mode = BackgroundMode::Opaque;
        self.blit_with_state(dc, rect, None, Some(brush), Rop3::PATCOPY, &mut [], &state)?;
        Ok(true)
    }

    /// Fill with a device-realized color brush at an explicit screen-space origin.
    /// On Hercules the driver realizes an ordered monochrome pattern.
    pub fn fill_device_brush_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        color: ColorRef,
        origin: Point,
    ) -> Result<(), Error> {
        self.fill_device_brush_rects(dc, &[rect], color, origin)
    }

    pub fn fill_device_brush_rects(
        &mut self, dc: DcHandle, rects: &[Rect], color: ColorRef, origin: Point,
    ) -> Result<(), Error> {
        if self.metafiles.is_recording(dc) {
            let commands = rects.iter().map(|&rect| MetafileCommand::FillDeviceBrushRect(rect, color, origin));
            return self.metafiles.record_all(dc, commands);
        }
        let mut state = self.drawing_state(dc)?;
        for &rect in rects {
            state.mapping.map_rect(rect)?;
        }
        if state.hercules_brush && !matches!(color, ColorRef::BLACK | ColorRef::WHITE) {
            state.brush_origin = origin;
            let brush = monochrome_pattern(crate::driver_dispatch::dither_brush(color));
            for &rect in rects {
                self.blit_with_state(dc, rect, None, Some(brush), Rop3::PATCOPY, &mut [], &state)?;
            }
        } else {
            for &rect in rects {
                self.fill_solid_rect(dc, rect, color)?;
            }
        }
        Ok(())
    }

    /// Apply an 8×8 device-space pattern of black and white pixels, using
    /// eight MSB-first rows. This immediate operation leaves the DC's brush
    /// selection in place.
    pub fn pattern_mask_blt(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        rows: [u8; 8],
        rop: Rop3,
    ) -> Result<(), Error> {
        self.pattern_mask_blt_rects(dc, &[rect], rows, rop)
    }

    pub fn pattern_mask_blt_rects(
        &mut self, dc: DcHandle, rects: &[Rect], rows: [u8; 8], rop: Rop3,
    ) -> Result<(), Error> {
        if rop.uses_source() {
            return Err(Error::InvalidParameter);
        }
        if self.metafiles.is_recording(dc) {
            let commands = rects.iter().map(|&rect| MetafileCommand::PatternMaskBlt(rect, rows, rop));
            return self.metafiles.record_all(dc, commands);
        }
        let state = self.drawing_state(dc)?;
        for &rect in rects {
            state.mapping.map_rect(rect)?;
        }
        let brush = monochrome_pattern(rows);
        for &rect in rects {
            self.blit_with_state(dc, rect, None, Some(brush), rop, &mut [], &state)?;
        }
        Ok(())
    }

    /// Bounds of the selected drawing surface in device coordinates.
    pub fn dc_surface_bounds(&self, dc: DcHandle) -> Result<Rect, Error> {
        Ok(self.size(self.target(dc)?).bounds())
    }

    /// Freeze a surface in the caller's workspace before performing several blits.
    /// A snapshot occupies one 32-bit value per device pixel.
    pub fn with_surface_snapshot<R>(
        &mut self,
        dc: DcHandle,
        draw: impl FnOnce(&mut Self, &SurfaceSnapshot<'_>) -> R,
    ) -> Result<R, Error> {
        let target = self.target(dc)?;
        let size = self.size(target);
        let colors = self.dc_raster_profile(dc)?;
        let background = colors.nearest_color(self.background_color(dc)?);
        let length = usize::try_from(size.bounds().area()).map_err(|_| Error::Overflow)?;
        if self.snapshot_workspace.as_ref().is_none_or(|workspace| workspace.len() < length) {
            return Err(Error::ScratchTooSmall);
        }
        let workspace = self.snapshot_workspace.take().unwrap();
        let pixels = &mut workspace[..length];
        match self.pixels(target) {
            ReadPixels::Colors(source) => pixels.copy_from_slice(&source[..length]),
            source => {
                for (index, pixel) in pixels.iter_mut().enumerate() {
                    *pixel = source.read(index);
                }
            }
        }
        let result = draw(self, &SurfaceSnapshot { size, colors, background, pixels });
        self.snapshot_workspace = Some(workspace);
        Ok(result)
    }

    pub fn copy_surface_snapshot(
        &mut self,
        dc: DcHandle,
        destination: Rect,
        source: Point,
        snapshot: &SurfaceSnapshot<'_>,
    ) -> Result<(), Error> {
        let last = |position: i32, first, last| {
            i32::try_from(i64::from(position) + i64::from(last) - i64::from(first))
                .map_err(|_| Error::Overflow)
        };
        let source = Rect::new(
            source.x, source.y,
            last(source.x, destination.left, destination.right)?,
            last(source.y, destination.top, destination.bottom)?,
        );
        self.blit(dc, destination, Some(BlitInput::Embedded(BlitBitmap::capture(
            source, snapshot.size, snapshot.colors, snapshot.background,
            ReadPixels::Colors(snapshot.pixels),
        ))), None, Rop3::SRCCOPY, &mut [])
    }

    /// Draw a packed bitmap packet at its original scale, clipped to the
    /// requested destination. The source bytes are borrowed for this call.
    pub fn copy_bitmap_packet(
        &mut self, dc: DcHandle, destination: Rect, packet: &[u8],
    ) -> Result<(), Error> {
        let (info, bytes) = crate::decode_bitmap_packet(packet)?;
        info.validate()?;
        if destination.is_empty() {
            return Ok(());
        }
        let size = packed_blit_size(info.width, info.height)?;
        let width = destination.right.checked_sub(destination.left).ok_or(Error::Overflow)?;
        let height = destination.bottom.checked_sub(destination.top).ok_or(Error::Overflow)?;
        let source = Rect::new(0, 0, width, height);
        let pixels = match Planar::from_info(info) {
            Some(layout) => ReadPixels::Planes(layout, bytes),
            None => ReadPixels::PackedRgb(info, bytes),
        };
        let bitmap = BlitBitmap::capture(source, size, info.raster_colors(), ColorRef::WHITE, pixels);
        self.blit(dc, destination, Some(BlitInput::Embedded(bitmap)), None, Rop3::SRCCOPY, &mut [])
    }

    pub fn bit_blt(
        &mut self,
        destination: DcHandle,
        rectangle: Rect,
        source: DcHandle,
        origin: Point,
        rop: Rop3,
    ) -> Result<(), Error> {
        if !self.metafiles.is_recording(destination) {
            self.target(destination)?;
        }
        if rectangle.is_empty() {
            return Ok(());
        }
        if !rop.uses_source() {
            return self.pat_blt(destination, rectangle, rop);
        }
        let end = |start: i32, first: i32, last: i32| {
            i32::try_from(i64::from(start) + i64::from(last) - i64::from(first))
                .map_err(|_| Error::Overflow)
        };
        let source_rect = Rect::new(
            origin.x,
            origin.y,
            end(origin.x, rectangle.left, rectangle.right)?,
            end(origin.y, rectangle.top, rectangle.bottom)?,
        );
        self.stretch_blt(destination, rectangle, source, source_rect, rop, &mut [])
    }

    /// Scale using the destination DC's stretch mode and signed rectangles for mirroring.
    ///
    /// A scaled or mirrored self-copy that may overlap needs caller storage for
    /// the source rectangle intersected with the source bitmap. An undersized
    /// scratch buffer leaves the destination untouched.
    pub fn stretch_blt(
        &mut self,
        destination: DcHandle,
        destination_rect: Rect,
        source: DcHandle,
        source_rect: Rect,
        rop: Rop3,
        scratch: &mut [u32],
    ) -> Result<(), Error> {
        if self.metafiles.is_recording(destination) {
            if destination_rect.left == destination_rect.right
                || destination_rect.top == destination_rect.bottom
            {
                return Ok(());
            }
            if !rop.uses_source() {
                return self.pat_blt(destination, destination_rect, rop);
            }
            return self.record_blit(destination, destination_rect, source, source_rect, rop);
        }
        self.blit(
            destination,
            destination_rect,
            Some(BlitInput::Context(source, source_rect)),
            None,
            rop,
            scratch,
        )
    }

    fn record_blit(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        source: DcHandle,
        source_rect: Rect,
        rop: Rop3,
    ) -> Result<(), Error> {
        if source == dc {
            let transfer = BlitRecord::from_destination(rect, source_rect, rop);
            self.metafiles
                .record(dc, MetafileCommand::Transfer(transfer))?;
            return Ok(());
        }
        let source_rect = self.drawing_mapping(source)?.map_rect(source_rect)?;
        let target = self.target(source)?;
        let size = self.size(target);
        let colors = self.dc_raster_profile(source)?;
        let background = colors.nearest_color(self.background_color(source)?);
        let (recorder, pixels) = self.pixels_for_recording(target);
        let bitmap = BlitBitmap::capture(source_rect, size, colors, background, pixels);
        if !bitmap.inside.is_empty() {
            let transfer = BlitRecord::from_bitmap(rect, rop, bitmap);
            recorder.record(dc, MetafileCommand::Transfer(transfer))?;
        }
        Ok(())
    }

    pub(crate) fn blit_metafile_bitmap(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        bitmap: BlitBitmap<'_>,
        rop: Rop3,
    ) -> Result<(), Error> {
        self.blit(
            dc,
            rect,
            Some(BlitInput::Embedded(bitmap)),
            None,
            rop,
            &mut [],
        )
    }

    /// Import a mono or planar RGB bitmap at a new size with COLORONCOLOR.
    /// The packed input is borrowed only during the transfer.
    pub fn create_scaled_packed_bitmap(
        &mut self,
        source: BitmapInfo,
        bytes: &[u8],
        width: u32,
        height: u32,
        storage: &'a mut [u8],
    ) -> Result<BitmapHandle, Error> {
        let bitmap = packed_blit_source(source, bytes)?;
        let bounds = packed_blit_size(width, height)?.bounds();
        let info =
            BitmapInfo::with_format(width, height, source.planes, source.bits_per_pixel)?;
        let length = info.packed_len()?;
        let dc = self.create_compatible_dc()?;
        let handle = match self.create_packed_bitmap_indirect(info, storage) {
            Ok(handle) => handle,
            Err(error) => {
                self.delete_dc(dc)?;
                return Err(error);
            }
        };
        let transfer = (|| {
            if let BitmapStorage::Packed(bytes) = self.bitmap_storage_mut(handle)? {
                bytes[..length].fill(0);
            }
            self.select_bitmap(dc, handle)?;
            self.set_stretch_blt_mode(dc, StretchBltMode::ColorOnColor)?;
            self.blit(
                dc,
                bounds,
                Some(BlitInput::Embedded(bitmap)),
                None,
                Rop3::SRCCOPY,
                &mut [],
            )
        })();
        self.delete_dc(dc)?;
        if let Err(error) = transfer {
            self.delete_packed_bitmap(handle)?;
            return Err(error);
        }
        Ok(handle)
    }

    /// Draw a monochrome picture with `destination = (destination AND mask) XOR image`.
    /// Both planes are top-down DDB rows. Caller colors remain selected.
    pub fn draw_masked_bitmap(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        info: BitmapInfo,
        mask: &[u8],
        image: &[u8],
    ) -> Result<(), Error> {
        if (info.planes, info.bits_per_pixel) != (1, 1) {
            return Err(Error::InvalidParameter);
        }
        let mask = packed_blit_source(info, mask)?;
        let image = packed_blit_source(info, image)?;
        if self.metafiles.is_recording(dc) {
            return self.metafiles.record_all(
                dc,
                [
                    MetafileCommand::SaveDc,
                    MetafileCommand::SetTextColor(ColorRef::BLACK),
                    MetafileCommand::SetBkColor(ColorRef::WHITE),
                    MetafileCommand::Transfer(BlitRecord::from_bitmap(
                        rect,
                        Rop3::SRCAND,
                        mask,
                    )),
                    MetafileCommand::Transfer(BlitRecord::from_bitmap(
                        rect,
                        Rop3::SRCINVERT,
                        image,
                    )),
                    MetafileCommand::RestoreDc(-1),
                ],
            );
        }
        let mut state = self.drawing_state(dc)?;
        state.text = ColorRef::BLACK;
        state.background = ColorRef::WHITE;
        for (bitmap, rop) in [(mask, Rop3::SRCAND), (image, Rop3::SRCINVERT)] {
            self.blit_with_state(
                dc,
                rect,
                Some(BlitInput::Embedded(bitmap)),
                None,
                rop,
                &mut [],
                &state,
            )?;
        }
        Ok(())
    }

    // Keep the drawing state's clip storage out of the public blit wrappers.
    // Their calls can nest on the guest's 64 KiB stack.
    #[inline(never)]
    fn blit(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        input: Option<BlitInput<'_>>,
        pattern: Option<Brush>,
        rop: Rop3,
        scratch: &mut [u32],
    ) -> Result<(), Error> {
        let state = self.drawing_state(dc)?;
        self.blit_with_state(dc, rect, input, pattern, rop, scratch, &state)
    }

    fn blit_with_state(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        input: Option<BlitInput<'_>>,
        pattern: Option<Brush>,
        rop: Rop3,
        scratch: &mut [u32],
        state: &State,
    ) -> Result<(), Error> {
        let destination = self.target(dc)?;
        let size = self.size(destination);
        let device_rect = state.mapping.map_rect(rect)?;
        let draw = device_rect
            .normalized()
            .intersection(clipped_bounds(size, state));
        if draw.is_empty() {
            return Ok(());
        }
        let brush = match pattern {
            Some(brush) => brush,
            None => self.brush(state.brush)?,
        };
        let (mut reverse_x, mut reverse_y) = (false, false);
        let copy = if rop.uses_source() {
            Some(match input.ok_or(Error::InvalidParameter)? {
                BlitInput::Embedded(bitmap) => {
                    if bitmap.inside.is_empty() {
                        return Ok(());
                    }
                    BlitSource {
                        rect: bitmap.rect,
                        inside: bitmap.inside,
                        colors: bitmap.colors,
                        background: bitmap.background,
                        pixels: BlitPixels::Embedded(bitmap),
                    }
                }
                BlitInput::Context(source_dc, source_rect) => {
                    let source_map = self.drawing_mapping(source_dc)?;
                    let source_rect = source_map.map_rect(source_rect)?;
                    let source = self.target(source_dc)?;
                    let source_size = self.size(source);
                    let colors = self.dc_raster_profile(source_dc)?;
                    let background = colors.nearest_color(self.background_color(source_dc)?);
                    let inside = source_rect.normalized().intersection(source_size.bounds());
                    if inside.is_empty() {
                        return Ok(());
                    }
                    let overlap =
                        source == destination && !draw.intersection(inside).is_empty();
                    let same_mapping = is_blit_translation(device_rect, source_rect);
                    let pixels = if overlap && !same_mapping {
                        let width = inside.left.abs_diff(inside.right) as usize;
                        let height = inside.top.abs_diff(inside.bottom) as usize;
                        let area = width.checked_mul(height).ok_or(Error::Overflow)?;
                        let buffer = scratch.get_mut(..area).ok_or(Error::ScratchTooSmall)?;
                        let pixels = self.pixels(source);
                        let mut offset = 0;
                        for y in inside.top..inside.bottom {
                            let start =
                                source_size.unchecked_index(Point::new(inside.left, y));
                            for (index, cell) in
                                buffer[offset..offset + width].iter_mut().enumerate()
                            {
                                *cell = pixels.read(start + index);
                            }
                            offset += width;
                        }
                        BlitPixels::Scratch(buffer)
                    } else {
                        if overlap {
                            // The transform is a translation. Draw against its direction
                            // so each source pixel is sampled before it is overwritten.
                            let src = source_rect.normalized();
                            let dst = device_rect.normalized();
                            reverse_y = dst.top > src.top;
                            reverse_x = dst.left > src.left;
                        }
                        BlitPixels::Surface(source, source_size)
                    };
                    BlitSource {
                        rect: source_rect,
                        inside,
                        colors,
                        background,
                        pixels,
                    }
                }
            })
        } else {
            None
        };

        let reduce = state.stretch_blt_mode != StretchBltMode::ColorOnColor;
        let preserve_black = state.stretch_blt_mode == StretchBltMode::BlackOnWhite;
        let mono_destination = state.raster_colors == RasterColors::Monochrome;
        let oem_stretch = copy.as_ref().is_some_and(|source| {
            (state.raster_colors != RasterColors::Rgb || source.colors != RasterColors::Rgb)
                && !is_blit_translation(device_rect, source.rect)
        });
        let sample = |coordinate, dest, src| {
            if oem_stretch {
                oem_sample_range(coordinate, dest, src, reduce)
            } else {
                Some(sample_range(coordinate, dest, src, reduce))
            }
        };
        for row in 0..draw.top.abs_diff(draw.bottom) {
            let y = ordered_coordinate(draw.top, draw.bottom, row, reverse_y);
            for column in 0..draw.left.abs_diff(draw.right) {
                let x = ordered_coordinate(draw.left, draw.right, column, reverse_x);
                let point = Point::new(x, y);
                if !state.visible(point) {
                    continue;
                }
                let pattern = if rop.uses_pattern() {
                    let Some(color) = brush.pixel(point, state) else {
                        continue;
                    };
                    color
                } else {
                    ColorRef::BLACK
                };
                let source_color = if let Some(source) = &copy {
                    let columns = sample(
                        x,
                        device_rect.left..device_rect.right,
                        source.rect.left..source.rect.right,
                    );
                    let rows = sample(
                        y,
                        device_rect.top..device_rect.bottom,
                        source.rect.top..source.rect.bottom,
                    );
                    let monochrome = source.colors == RasterColors::Monochrome;
                    let color = match (columns, rows) {
                        (Some(columns), Some(rows)) => {
                            let samples =
                                Rect::new(columns.start, rows.start, columns.end, rows.end)
                                    .intersection(source.inside);
                            if samples.is_empty() {
                                continue;
                            }
                            let mut raw = if preserve_black { u32::MAX } else { 0 };
                            for row in samples.top..samples.bottom {
                                for column in samples.left..samples.right {
                                    let color = ColorRef::from_raw(
                                        source.pixel(self, Point::new(column, row)),
                                    );
                                    let sample = source.colors.nearest_color(color).raw();
                                    if preserve_black {
                                        raw &= sample;
                                    } else {
                                        raw |= sample;
                                    }
                                }
                            }
                            ColorRef::from_raw(raw)
                        }
                        // OEM stretches columns first, then rows. The far
                        // edge can expose the intermediate fill on reflection.
                        (None, Some(_)) if preserve_black => ColorRef::WHITE,
                        (_, None)
                            if preserve_black
                                && source.rect.top.abs_diff(source.rect.bottom)
                                    > device_rect.top.abs_diff(device_rect.bottom) =>
                        {
                            ColorRef::WHITE
                        }
                        _ => ColorRef::BLACK,
                    };
                    let converted = match (monochrome, mono_destination) {
                        (true, false) if color == ColorRef::WHITE => state.background,
                        (true, false) => state.text,
                        (false, true) if color == source.background => ColorRef::WHITE,
                        (false, true) => ColorRef::BLACK,
                        _ => color,
                    };
                    state.render_color(converted)
                } else {
                    ColorRef::BLACK
                };
                self.pixels_mut(destination)
                    .update(size.unchecked_index(point), |old| {
                        rop.apply(
                            state.render_color(pattern),
                            source_color,
                            state.render_color(ColorRef::from_raw(old)),
                        )
                        .raw()
                    });
            }
        }
        Ok(())
    }
}

fn monochrome_pattern(rows: [u8; 8]) -> Brush {
    Brush::Pattern {
        pixels: core::array::from_fn(|index| {
            if rows[index / 8] & (0x80 >> (index % 8)) != 0 {
                ColorRef::WHITE.raw()
            } else {
                ColorRef::BLACK.raw()
            }
        }),
        monochrome: false,
        alignment: Brush::UNREALIZED,
    }
}

fn visible_index(size: Size, state: &State, point: Point) -> Option<usize> {
    size.index(point).filter(|_| state.visible(point))
}

pub(crate) fn clipped_bounds(size: Size, state: &State) -> Rect {
    let bounds = size.bounds();
    state
        .clip
        .as_ref()
        .map_or(bounds, |region| bounds.intersection(region.bounds()))
}

fn ordered_coordinate(first: i32, end: i32, offset: u32, reverse: bool) -> i32 {
    let value = if reverse {
        i64::from(end) - 1 - i64::from(offset)
    } else {
        i64::from(first) + i64::from(offset)
    };
    value as i32
}

fn is_blit_translation(destination: Rect, source: Rect) -> bool {
    i64::from(destination.right) - i64::from(destination.left)
        == i64::from(source.right) - i64::from(source.left)
        && i64::from(destination.bottom) - i64::from(destination.top)
            == i64::from(source.bottom) - i64::from(source.top)
}

pub(crate) fn sample_coordinate(
    device: i32,
    first: i32,
    end: i32,
    source_first: i32,
    source_end: i32,
) -> i32 {
    sample_range(device, first..end, source_first..source_end, false).start
}

fn sample_range(
    coordinate: i32,
    destination: Range<i32>,
    source: Range<i32>,
    reduce: bool,
) -> Range<i32> {
    let destination_length = u64::from(destination.start.abs_diff(destination.end));
    let source_length = u64::from(source.start.abs_diff(source.end));
    let offset = if destination.start < destination.end {
        i64::from(coordinate) - i64::from(destination.start)
    } else {
        i64::from(destination.start) - 1 - i64::from(coordinate)
    } as u64;
    let first = (offset * source_length / destination_length) as i64;
    // Place the eliminated rows or columns in disjoint bins anchored to the
    // original, unclipped destination rectangle. Expansion uses one sample.
    let end = if reduce && source_length > destination_length {
        ((offset + 1) * source_length / destination_length) as i64
    } else {
        first + 1
    };
    let anchor = i64::from(source.start);
    if source.start < source.end {
        (anchor + first) as i32..(anchor + end) as i32
    } else {
        (anchor - end) as i32..(anchor - first) as i32
    }
}

fn packed_blit_size(width: u32, height: u32) -> Result<Size, Error> {
    width.checked_mul(height).ok_or(Error::Overflow)?;
    Ok(Size {
        width: i32::try_from(width).map_err(|_| Error::Overflow)?,
        height: i32::try_from(height).map_err(|_| Error::Overflow)?,
    })
}

fn packed_blit_source(info: BitmapInfo, bytes: &[u8]) -> Result<BlitBitmap<'_>, Error> {
    let size = packed_blit_size(info.width, info.height)?;
    info.validate_packed()?;
    let layout = Planar::from_info(info).ok_or(Error::InvalidParameter)?;
    let bytes = bytes
        .get(..info.packed_len()?)
        .ok_or(Error::InvalidParameter)?;
    Ok(BlitBitmap::capture(
        size.bounds(),
        size,
        info.raster_colors(),
        ColorRef::WHITE,
        ReadPixels::Planes(layout, bytes),
    ))
}

fn oem_sample_range(
    coordinate: i32,
    destination: Range<i32>,
    source: Range<i32>,
    reduce: bool,
) -> Option<Range<i32>> {
    let destination_length = u64::from(destination.start.abs_diff(destination.end));
    let source_length = u64::from(source.start.abs_diff(source.end));
    // For a negative destination extent the OEM starts writing at the
    // high edge of its intermediate bitmap, one past the visible pixels.
    let reverse = u64::from(destination.start > destination.end);
    let offset = u64::from(coordinate.abs_diff(destination.start));
    if offset == destination_length {
        return None;
    }
    let (first, end) = if source_length > destination_length {
        let bias = (destination_length - reverse) / 2;
        let boundary = |index| (index * source_length + bias) / destination_length;
        let end = boundary(offset + 1);
        let first = if reduce { boundary(offset) } else { end - 1 };
        (first, end)
    } else {
        // Invert the rounded destination boundary of each source pixel.
        let bias = (source_length - reverse) / 2;
        let first = ((offset + 1) * source_length - 1 - bias) / destination_length;
        (first, first + 1)
    };
    let anchor = i64::from(source.start);
    Some(if source.start < source.end {
        (anchor + first as i64) as i32..(anchor + end as i64) as i32
    } else {
        (anchor - end as i64) as i32..(anchor - first as i64) as i32
    })
}

impl LogPen {
    pub(crate) fn raster_ink(self, phase: u32, state: &State) -> Option<ColorRef> {
        if self.style == PenStyle::Null {
            None
        } else if self.style.raster_mask().rotate_left(phase & 7) & 0x80 != 0 {
            Some(self.color)
        } else {
            (state.background_mode == BackgroundMode::Opaque).then_some(state.background)
        }
    }
}

fn rectangle_step(rect: Rect, point: Point) -> Option<u32> {
    let x = point.x.abs_diff(rect.left);
    let y = point.y.abs_diff(rect.top);
    let horizontal = rect.left.abs_diff(rect.right - 1);
    let vertical = rect.top.abs_diff(rect.bottom - 1);
    if y == 0 {
        Some(x)
    } else if x == horizontal {
        Some(horizontal.wrapping_add(y))
    } else if y == vertical {
        Some(
            horizontal
                .wrapping_add(vertical)
                .wrapping_add(horizontal - x),
        )
    } else if x == 0 {
        Some(
            horizontal
                .wrapping_mul(2)
                .wrapping_add(vertical)
                .wrapping_add(vertical - y),
        )
    } else {
        None
    }
}

pub(crate) fn line_steps(from: Point, to: Point) -> u32 {
    from.x.abs_diff(to.x).max(from.y.abs_diff(to.y))
}

fn stroke(
    pixels: &mut DrawPixels<'_>,
    size: Size,
    clip: Rect,
    state: &State,
    pen: LogPen,
    (from, to): (Point, Point),
    phase: u32,
) {
    raster_line_steps(clip, from, to, |point, step| {
        if state.visible(point) {
            if let Some(color) = pen.raster_ink(phase.wrapping_add(step), state) {
                pixels.update(size.unchecked_index(point), |old| {
                    state.mix_color(color, old)
                });
            }
        }
    });
}

pub(crate) fn raster_line(clip: Rect, from: Point, to: Point, mut plot: impl FnMut(Point)) {
    raster_line_steps(clip, from, to, |point, _| plot(point));
}

pub(crate) fn raster_line_steps(
    clip: Rect,
    from: Point,
    to: Point,
    mut plot: impl FnMut(Point, u32),
) {
    if clip.is_empty() || from == to {
        return;
    }
    let dx = u64::from(from.x.abs_diff(to.x));
    let dy = u64::from(from.y.abs_diff(to.y));
    let x_major = dx >= dy;
    let (start, end, minor_start, minor_end, clip_start, clip_end, major, minor) = if x_major {
        (from.x, to.x, from.y, to.y, clip.left, clip.right, dx, dy)
    } else {
        (from.y, to.y, from.x, to.x, clip.top, clip.bottom, dy, dx)
    };
    let positive = start < end;
    let (first, end) = if positive {
        (
            i64::from(clip_start) - i64::from(start),
            i64::from(clip_end) - i64::from(start),
        )
    } else {
        (
            i64::from(start) - i64::from(clip_end) + 1,
            i64::from(start) - i64::from(clip_start) + 1,
        )
    };

    // Restrict the iteration interval along the major axis. Compute the original
    // Bresenham phase from its first endpoint even for clipped-out prefixes.
    for step in first.max(0)..end.min(major as i64) {
        let main = if positive {
            i64::from(start) + step
        } else {
            i64::from(start) - step
        };
        let across = ((step as u64 * minor + major / 2) / major) as i64;
        let side = if minor_start < minor_end {
            i64::from(minor_start) + across
        } else {
            i64::from(minor_start) - across
        };
        let point = if x_major {
            Point::new(main as i32, side as i32)
        } else {
            Point::new(side as i32, main as i32)
        };
        if clip.contains(point) {
            plot(point, step as u32);
        }
    }
}
