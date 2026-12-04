use crate::context::{Size, State};
use crate::font::catalog::{FontCatalog, Realization, Scale, Synthesized};
use crate::font::{
    FontMetrics, FontType, LogFont, RasterFont, RasterGlyph, StockFont, StrokeFont, StrokeGlyph,
};
use crate::metafile::Command as MetafileCommand;
use crate::raster::{clipped_bounds, raster_line};
use crate::surface::DrawPixels;
use crate::{BackgroundMode, DcHandle, Error, FontHandle, Gdi, Point, Rect};

mod placement;
use placement::{Placement, Shape};

#[derive(Clone, Copy)]
pub(crate) enum Font<'a> {
    Raster(RasterFont<'a>),
    Stroke(StrokeFont<'a>),
}

#[derive(Clone, Copy)]
pub(crate) enum FontObject<'a> {
    Physical(Font<'a>),
    Logical { request: LogFont, pins: u32 },
}

enum TextFont<'a> {
    Physical(Font<'a>),
    Realized(Realization),
}

impl<'a> TextFont<'a> {
    fn resolve<'s>(self, catalog: &'s FontCatalog<'a>) -> Result<ResolvedFont<'s>, Error> {
        Ok(match self {
            Self::Physical(font) => ResolvedFont {
                font,
                horizontal: Scale::IDENTITY,
                vertical: Scale::IDENTITY,
                escapement: 0,
                orientation: 0,
                style: Synthesized::default(),
            },
            Self::Realized(selection) => ResolvedFont {
                font: catalog.font(selection.face)?,
                horizontal: selection.horizontal,
                vertical: selection.vertical,
                escapement: selection.escapement,
                orientation: selection.orientation,
                style: selection.style,
            },
        })
    }
}

#[derive(Clone, Copy)]
struct ResolvedFont<'a> {
    font: Font<'a>,
    horizontal: Scale,
    vertical: Scale,
    escapement: i32,
    orientation: i32,
    style: Synthesized,
}

impl ResolvedFont<'_> {
    fn metrics(self) -> Result<FontMetrics, Error> {
        let mut metrics = self.font.metrics();
        metrics.height = self.vertical.metric(metrics.height)?;
        metrics.ascent = self.vertical.metric(metrics.ascent)?;
        metrics.internal_leading = self.vertical.metric(metrics.internal_leading)?;
        metrics.external_leading = self.vertical.metric(metrics.external_leading)?;
        metrics.average_width = self.horizontal.metric(metrics.average_width)?;
        metrics.max_width = self.horizontal.metric(metrics.max_width)?;
        metrics.italic |= self.style.italic;
        metrics.underlined |= self.style.underline;
        metrics.strike_out |= self.style.strike_out;
        if self.style.bold {
            metrics.weight = 700;
        }
        Ok(metrics)
    }

    fn width(self, glyph: &Glyph<'_>) -> Result<i32, Error> {
        self.horizontal.coordinate(glyph.width())
    }

    fn ink_width(self, glyph: RasterGlyph<'_>) -> u32 {
        glyph.width() + self.shear(0) as u32 + u32::from(self.style.bold)
    }

    fn shear(self, row: i32) -> i32 {
        if self.style.italic {
            (self.font.metrics().height as i32 - 1 - row).max(0) / 4
        } else {
            0
        }
    }
}

enum Glyph<'a> {
    Raster(RasterGlyph<'a>),
    Stroke(StrokeGlyph<'a>),
}

impl Font<'_> {
    pub(crate) fn metrics(self) -> FontMetrics {
        match self {
            Self::Raster(font) => font.metrics(),
            Self::Stroke(font) => font.metrics(),
        }
    }

    pub(crate) fn kind(self) -> FontType {
        match self {
            Self::Raster(_) => FontType::Raster,
            Self::Stroke(_) => FontType::Stroke,
        }
    }
}

impl<'a> Font<'a> {
    pub(crate) fn parse(bytes: &'a [u8]) -> Result<Self, Error> {
        let kind = bytes.get(66).ok_or(Error::InvalidParameter)?;
        if kind & 1 == 0 {
            RasterFont::parse(bytes).map(Self::Raster)
        } else {
            StrokeFont::parse(bytes).map(Self::Stroke)
        }
        .map_err(|_| Error::InvalidParameter)
    }

    pub(crate) fn face(self) -> &'a [u8] {
        match self {
            Self::Raster(font) => font.face_name(),
            Self::Stroke(font) => font.face_name(),
        }
    }

    fn glyph(self, character: u8) -> Glyph<'a> {
        match self {
            Self::Raster(font) => Glyph::Raster(font.glyph(u32::from(character))),
            Self::Stroke(font) => Glyph::Stroke(font.glyph(u32::from(character))),
        }
    }
}

impl Glyph<'_> {
    fn width(&self) -> i32 {
        // The source FNT metric is an unsigned 16-bit width.
        match self {
            Self::Raster(glyph) => glyph.width() as i32,
            Self::Stroke(glyph) => glyph.width() as i32,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Justification {
    extra: i32,
    breaks: u32,
    error: u32,
}

impl Justification {
    pub(crate) const NONE: Self = Self {
        extra: 0,
        breaks: 0,
        error: 0,
    };

    fn next_break(&mut self) -> i64 {
        if self.breaks == 0 {
            return 0;
        }
        let total = i64::from(self.extra);
        let count = i64::from(self.breaks);
        let mut value = total / count;
        let mut error = i64::from(self.error) - (total % count).abs();
        if error <= 0 {
            value += total.signum();
            error += count;
        }
        self.error = error as u32;
        value
    }
}

impl<'a> Gdi<'a> {
    pub fn create_raster_font(&mut self, font: RasterFont<'a>) -> Result<FontHandle, Error> {
        self.add_font(FontObject::Physical(Font::Raster(font)))
    }

    pub fn create_stroke_font(&mut self, font: StrokeFont<'a>) -> Result<FontHandle, Error> {
        self.add_font(FontObject::Physical(Font::Stroke(font)))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn create_font(
        &mut self,
        height: i32,
        width: i32,
        escapement: i32,
        orientation: i32,
        weight: u32,
        italic: bool,
        underline: bool,
        strike_out: bool,
        charset: u32,
        output_precision: u32,
        clip_precision: u32,
        quality: u32,
        pitch_and_family: u32,
        face_name: &[u8],
    ) -> Result<FontHandle, Error> {
        let request = LogFont {
            height,
            width,
            escapement,
            orientation,
            weight,
            italic: u32::from(italic),
            underline: u32::from(underline),
            strike_out: u32::from(strike_out),
            charset,
            output_precision,
            clip_precision,
            quality,
            pitch_and_family,
            face: [0; 32],
        }
        .with_face(face_name)?;
        self.create_font_indirect(&request)
    }

    pub fn create_font_indirect(&mut self, request: &LogFont) -> Result<FontHandle, Error> {
        request.validate()?;
        self.add_font(FontObject::Logical {
            request: *request,
            pins: 0,
        })
    }

    pub fn log_font(&self, handle: FontHandle) -> Result<LogFont, Error> {
        if let Some(stock) = handle.stock() {
            return Ok(stock.request());
        }
        Ok(match self.font(handle)? {
            FontObject::Physical(font) => LogFont::from_physical(font.face(), font.metrics()),
            FontObject::Logical { request, .. } => request,
        })
    }

    /// Load an already-opened FON resource or a single raw FNT strike.
    /// The caller owns the backing bytes and can obtain them through POSIX.
    pub fn add_font_resource(&mut self, name: &'a [u8], bytes: &'a [u8]) -> Result<u32, Error> {
        self.font_catalog.add(name, bytes)
    }

    /// Register the font resources of an already-loaded NE module.
    /// The caller retains the module's backing bytes while GDI uses its fonts.
    pub fn add_font_module(&mut self, name: &'a [u8], module: &'a [u8]) -> Result<u32, Error> {
        if !module.starts_with(b"MZ") {
            return Err(Error::InvalidParameter);
        }
        self.font_catalog.add(name, module)
    }

    /// Install the immutable Terminal and System strikes used by CD-MAGDA.
    /// Supply the HIFONTS.FON bytes from the OEM distribution.
    pub fn install_hercules_stock_fonts(&mut self, bytes: &'a [u8]) -> Result<(), Error> {
        self.font_catalog.install_hercules_fonts(bytes)
    }

    /// Whether the device's built-in System strike has been installed.
    pub fn has_system_font(&self) -> bool {
        self.font_catalog.has_system_font()
    }

    pub fn remove_font_resource(&mut self, name: &[u8]) -> bool {
        !name.is_empty() && self.font_catalog.remove(name)
    }

    pub fn contains_session_font(&self, id: u32) -> bool {
        self.font_catalog.contains_session_font(id)
    }

    pub fn set_session_font_storage(&mut self, storage: &'a mut [u8]) -> Result<(), Error> {
        self.font_catalog.set_session_font_storage(storage)
    }

    pub fn replace_session_fonts(
        &mut self,
        snapshot: &[crate::font::SessionFont<'_>],
    ) -> Result<(), Error> {
        self.font_catalog.replace_session_fonts(snapshot)
    }

    /// An absent face enumerates one strike for each face. A named face
    /// enumerates all of its strikes. Returning zero ends enumeration.
    pub fn enum_fonts(
        &self,
        dc: DcHandle,
        face_name: Option<&[u8]>,
        callback: impl FnMut(LogFont, FontMetrics, FontType) -> i32,
    ) -> Result<i32, Error> {
        self.state(dc)?;
        Ok(self.font_catalog.enumerate(face_name, callback))
    }

    pub fn text_metrics(&self, dc: DcHandle) -> Result<FontMetrics, Error> {
        self.selected_font(dc, &self.state(dc)?)?.metrics()
    }

    pub fn text_face(&self, dc: DcHandle) -> Result<&[u8], Error> {
        Ok(self.selected_font(dc, &self.state(dc)?)?.font.face())
    }

    pub fn text_character_extra(&self, dc: DcHandle) -> Result<i32, Error> {
        Ok(self.state(dc)?.character_extra)
    }

    pub fn set_text_character_extra(&mut self, dc: DcHandle, extra: i32) -> Result<i32, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetTextCharacterExtra(extra))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.character_extra,
            extra,
        ))
    }

    pub fn set_text_justification(
        &mut self,
        dc: DcHandle,
        extra: i32,
        breaks: u32,
    ) -> Result<(), Error> {
        if extra != 0 && breaks == 0 {
            return Err(Error::InvalidParameter);
        }
        self.metafiles
            .record(dc, MetafileCommand::SetTextJustification(extra, breaks))?;
        self.state_mut_for_metafile(dc)?.justification = Justification {
            extra,
            breaks,
            error: breaks / 2 + 1,
        };
        Ok(())
    }

    /// Returns 32-bit logical width/height without applying the clipping region.
    pub fn text_extent(&self, dc: DcHandle, bytes: &[u8]) -> Result<Point, Error> {
        self.measure_text(dc, bytes).map(|(extent, _)| extent)
    }

    /// Measure this run and preserve its justification remainder for the next run.
    pub fn continuing_text_extent(&mut self, dc: DcHandle, bytes: &[u8]) -> Result<Point, Error> {
        let (extent, spacing) = self.measure_text(dc, bytes)?;
        self.state_mut(dc)?.justification = spacing;
        Ok(extent)
    }

    fn measure_text(&self, dc: DcHandle, bytes: &[u8]) -> Result<(Point, Justification), Error> {
        let state = self.state(dc)?;
        let font = self.selected_font(dc, &state)?;
        let metrics = font.metrics()?;
        let mut x = 0;
        let mut spacing = state.justification;
        for &byte in bytes {
            x = advance(
                x,
                font.width(&font.font.glyph(byte))?,
                &state,
                &mut spacing,
                byte,
                metrics,
            )?;
        }
        let height = i32::try_from(metrics.height).map_err(|_| Error::Overflow)?;
        Ok((Point::new(x, height), spacing))
    }

    /// Draw character cells from their upper-left origin, leaving the current pen position alone.
    pub fn text_out(&mut self, dc: DcHandle, origin: Point, bytes: &[u8]) -> Result<(), Error> {
        if self.metafiles.is_recording(dc) {
            let state = self.state(dc)?;
            let mut spacing = state.justification;
            if spacing.breaks != 0 {
                match self.selected_font(dc, &state) {
                    Ok(font) => {
                        let break_char = font.metrics()?.break_char;
                        for &byte in bytes {
                            if u32::from(byte) == break_char {
                                spacing.next_break();
                            }
                        }
                    }
                    // The playback DC can supply a strike absent from the recording catalog.
                    Err(Error::InvalidHandle | Error::InvalidParameter) => {}
                    Err(error) => return Err(error),
                }
            }
            self.metafiles
                .record(dc, MetafileCommand::TextOut(origin, bytes))?;
            self.state_mut_for_metafile(dc)?.justification = spacing;
            return Ok(());
        }
        self.draw_text(dc, origin, bytes, false, None)
    }

    /// Draw only foreground pixels where the repeating mask is zero. The
    /// mask starts at the mapped text origin and leaves other pixels intact.
    pub fn text_out_masked(
        &mut self,
        dc: DcHandle,
        origin: Point,
        bytes: &[u8],
        mask: [u8; 8],
    ) -> Result<(), Error> {
        self.metafiles.reject_recording(dc)?;
        self.draw_text(dc, origin, bytes, false, Some(mask))
    }

    pub(crate) fn draw_driver_text(
        &mut self,
        dc: DcHandle,
        origin: Point,
        bytes: &[u8],
    ) -> Result<(), Error> {
        self.draw_text(dc, origin, bytes, true, None)
    }

    fn draw_text(
        &mut self,
        dc: DcHandle,
        origin: Point,
        bytes: &[u8],
        driver: bool,
        mask: Option<[u8; 8]>,
    ) -> Result<(), Error> {
        let mut state = State::DEFAULT;
        self.prepare_drawing_state(dc, &mut state)?;
        let font = self.font_for_text(dc, &state)?;
        let target = self.target(dc)?;
        let size = self.size(target);
        let mask = mask.map(|rows| state.mapping.logical_to_device(origin).map(|origin| (origin, rows)))
            .transpose()?;
        let (catalog, surface) = self.pixels_for_text(target);
        let mut pixels = TextPixels { surface, size, mask };
        let font = font.resolve(catalog)?;
        let metrics = font.metrics()?;
        let height = i32::try_from(metrics.height).map_err(|_| Error::Overflow)?;
        let placement = Placement::new(state.mapping, origin, font.escapement, font.orientation);
        let start = placement.start();
        let bottom = start.y.checked_add(height).ok_or(Error::Overflow)?;
        let clip = clipped_bounds(size, &state);
        let mut spacing = state.justification;
        let mut x = start.x;

        // Validate all mapped coordinates before the first write.
        for &byte in bytes {
            let glyph = font.font.glyph(byte);
            let width = font.width(&glyph)?;
            let next = advance(x, width, &state, &mut spacing, byte, metrics)?;
            let anchor = Point::new(x, start.y);
            let cell = text_cell(x, start.y, bottom, width, next)?;
            placement.shape(anchor, cell)?;
            decorations(&placement, font, metrics, cell, |_| {})?;
            match glyph {
                Glyph::Raster(glyph) => {
                    raster_rect(font, glyph, &placement, cell)?;
                }
                Glyph::Stroke(glyph) => {
                    for shift in 0..=i32::from(font.style.bold) {
                        map_stroke(font, anchor, Point::new(0, 0), shift, &placement)?;
                        for point in glyph.strokes() {
                            map_stroke(
                                font,
                                anchor,
                                Point::new(point.x, point.y),
                                shift,
                                &placement,
                            )?;
                        }
                    }
                }
            }
            x = next;
        }

        if mask.is_none() && state.background_mode == BackgroundMode::Opaque {
            spacing = state.justification;
            x = start.x;
            for &byte in bytes {
                let width = font.width(&font.font.glyph(byte))?;
                let next = advance(x, width, &state, &mut spacing, byte, metrics)?;
                let cell = text_cell(x, start.y, bottom, width, next)?;
                let background = placement.shape(Point::new(x, start.y), cell)?;
                paint_text_rect(
                    &mut pixels,
                    clip,
                    background,
                    &state,
                    state.render_color(state.background).raw(),
                );
                x = next;
            }
        }

        spacing = state.justification;
        x = start.x;
        for &byte in bytes {
            let glyph = font.font.glyph(byte);
            let width = font.width(&glyph)?;
            let next = advance(x, width, &state, &mut spacing, byte, metrics)?;
            let cell = text_cell(x, start.y, bottom, width, next)?;
            match glyph {
                Glyph::Raster(glyph) => {
                    // CDMAGDA uses a blank cell for the justified break character.
                    if !driver
                        || state.justification.extra == 0
                        || u32::from(byte) != metrics.break_char
                    {
                        let rect = raster_rect(font, glyph, &placement, cell)?;
                        draw_raster(&mut pixels, clip, rect, &state, glyph, font);
                    }
                }
                Glyph::Stroke(glyph) => {
                    let shift_count = i32::from(font.style.bold);
                    let origin = Point::new(x, start.y);
                    for shift in 0..=shift_count {
                        let mut from =
                            map_stroke(font, origin, Point::new(0, 0), shift, &placement)?;
                        for point in glyph.strokes() {
                            let to = map_stroke(
                                font,
                                origin,
                                Point::new(point.x, point.y),
                                shift,
                                &placement,
                            )?;
                            if point.draw {
                                raster_line(clip, from, to, |point| {
                                    if state.visible(point) {
                                        pixels.write(
                                            point,
                                            state.render_color(state.text).raw(),
                                        );
                                    }
                                });
                                if clip.contains(to) && state.visible(to) {
                                    pixels.write(
                                        to,
                                        state.render_color(state.text).raw(),
                                    );
                                }
                            }
                            from = to;
                        }
                    }
                }
            }
            decorations(&placement, font, metrics, cell, |rect| {
                paint_text_rect(
                    &mut pixels,
                    clip,
                    rect,
                    &state,
                    state.render_color(state.text).raw(),
                );
            })?;
            x = next;
        }
        if !driver {
            self.state_mut(dc)?.justification = spacing;
        }
        Ok(())
    }

    fn selected_font(&self, dc: DcHandle, state: &State) -> Result<ResolvedFont<'_>, Error> {
        self.font_for_text(dc, state)?.resolve(&self.font_catalog)
    }

    fn font_for_text(&self, dc: DcHandle, state: &State) -> Result<TextFont<'a>, Error> {
        if let Some(selection) = state.font_selection {
            return Ok(TextFont::Realized(selection));
        }
        let Some(handle) = state.font else {
            if !self.font_catalog.has_system_font() {
                return Err(Error::InvalidHandle);
            }
            let selection = self.font_catalog.realize_stock(
                StockFont::System,
                state.mapping,
                self.device_metrics(dc)?,
            )?;
            return Ok(TextFont::Realized(selection));
        };
        // A recording stores the selection without pinning a physical strike.
        // Resolve it only if an operation needs source-side text metrics.
        if let Some(stock) = handle.stock() {
            let selection =
                self.font_catalog
                    .realize_stock(stock, state.mapping, self.device_metrics(dc)?)?;
            return Ok(TextFont::Realized(selection));
        }
        match self.font(handle)? {
            FontObject::Physical(font) => Ok(TextFont::Physical(font)),
            FontObject::Logical { request, pins } => {
                let selection = self.font_catalog.choose(
                    &request,
                    pins,
                    state.mapping,
                    self.device_metrics(dc)?,
                )?;
                Ok(TextFont::Realized(selection))
            }
        }
    }
}

fn advance(
    x: i32,
    width: i32,
    state: &State,
    spacing: &mut Justification,
    byte: u8,
    metrics: FontMetrics,
) -> Result<i32, Error> {
    let extra = if u32::from(byte) == metrics.break_char {
        spacing.next_break()
    } else {
        0
    };
    let next = i64::from(x) + i64::from(width) + i64::from(state.character_extra) + extra;
    i32::try_from(next).map_err(|_| Error::Overflow)
}

fn text_cell(x: i32, y: i32, bottom: i32, width: i32, next: i32) -> Result<Rect, Error> {
    let right = x.checked_add(width).ok_or(Error::Overflow)?;
    Ok(Rect::new(x, y, right.max(next), bottom))
}

fn raster_rect(
    font: ResolvedFont<'_>,
    glyph: RasterGlyph<'_>,
    placement: &Placement,
    cell: Rect,
) -> Result<Shape, Error> {
    let ink_width = font.horizontal.coordinate(font.ink_width(glyph) as i32)?;
    let right = cell.left.checked_add(ink_width).ok_or(Error::Overflow)?;
    placement.shape(
        Point::new(cell.left, cell.top),
        Rect::new(cell.left, cell.top, right, cell.bottom),
    )
}

fn map_stroke(
    font: ResolvedFont<'_>,
    origin: Point,
    point: Point,
    shift: i32,
    placement: &Placement,
) -> Result<Point, Error> {
    let styled_x = point
        .x
        .checked_add(font.shear(point.y) + shift)
        .ok_or(Error::Overflow)?;
    let dx = font.horizontal.coordinate(styled_x)?;
    let dy = font.vertical.coordinate(point.y)?;
    placement.point(origin, dx, dy)
}

fn decorations(
    placement: &Placement,
    font: ResolvedFont<'_>,
    metrics: FontMetrics,
    cell: Rect,
    mut paint: impl FnMut(Shape),
) -> Result<(), Error> {
    if metrics.height == 0 {
        return Ok(());
    }
    for (enabled, offset) in [
        (font.style.underline, metrics.ascent),
        (font.style.strike_out, metrics.ascent / 2),
    ] {
        if enabled {
            let y = cell.top + offset.min(metrics.height - 1) as i32;
            paint(placement.shape(
                Point::new(cell.left, cell.top),
                Rect::new(cell.left, y, cell.right, y + 1),
            )?);
        }
    }
    Ok(())
}

struct TextPixels<'a> {
    surface: DrawPixels<'a>,
    size: Size,
    mask: Option<(Point, [u8; 8])>,
}

impl TextPixels<'_> {
    fn write(&mut self, point: Point, color: u32) {
        if let Some((origin, rows)) = &self.mask {
            let x = point.x.wrapping_sub(origin.x) & 7;
            let y = point.y.wrapping_sub(origin.y) & 7;
            if rows[y as usize] & (0x80 >> x) != 0 {
                return;
            }
        }
        self.surface.write(self.size.unchecked_index(point), color);
    }
}

fn paint_text_rect(
    pixels: &mut TextPixels<'_>,
    clip: Rect,
    shape: Shape,
    state: &State,
    color: u32,
) {
    let draw = shape.bounds().intersection(clip);
    for y in draw.top..draw.bottom {
        for x in draw.left..draw.right {
            let point = Point::new(x, y);
            if state.visible(point) && shape.covers(point) {
                pixels.write(point, color);
            }
        }
    }
}

fn draw_raster(
    pixels: &mut TextPixels<'_>,
    clip: Rect,
    shape: Shape,
    state: &State,
    glyph: RasterGlyph<'_>,
    font: ResolvedFont<'_>,
) {
    let draw = shape.bounds().intersection(clip);
    let width = font.ink_width(glyph) as i32;
    for y in draw.top..draw.bottom {
        for x in draw.left..draw.right {
            let point = Point::new(x, y);
            if !state.visible(point) {
                continue;
            }
            let Some(sample) = shape.sample(point, width, glyph.height() as i32) else {
                continue;
            };
            let gy = sample.y as u32;
            let gx = sample.x - font.shear(sample.y);
            if (gx >= 0 && glyph.pixel(gx as u32, gy))
                || (font.style.bold && gx > 0 && glyph.pixel((gx - 1) as u32, gy))
            {
                pixels.write(
                    point,
                    state.render_color(state.text).raw(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_font_keeps_selected_bytes_until_release_then_reuses_the_arena() {
        use crate::font::SessionFont;
        use crate::Object;

        const MODULE: &[u8] = include_bytes!("../tests/fixtures/probe.fon");
        let mut storage = [0; MODULE.len()];
        let mut gdi = Gdi::new();
        gdi.set_session_font_storage(&mut storage).unwrap();
        let module = |id| SessionFont::Module { id, bytes: MODULE };
        gdi.replace_session_fonts(&[module(1)]).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        let request = LogFont::default().with_face(b"Probe").unwrap();
        let pinned = gdi.create_font_indirect(&request).unwrap();
        gdi.select_font(dc, pinned).unwrap();

        gdi.replace_session_fonts(&[]).unwrap();
        assert_eq!(gdi.enum_fonts(dc, Some(b"Probe"), |_, _, _| 1), Ok(0));
        assert_eq!(
            gdi.replace_session_fonts(&[module(2)]),
            Err(Error::Capacity)
        );
        assert!(gdi.contains_session_font(1));
        assert_eq!(gdi.text_face(dc).unwrap(), b"Probe");
        gdi.delete_dc(dc).unwrap();
        gdi.delete_object(Object::Font(pinned)).unwrap();
        assert!(!gdi.contains_session_font(1));

        for id in 2..10 {
            gdi.replace_session_fonts(&[module(id)]).unwrap();
            assert!(gdi.contains_session_font(id));
            gdi.replace_session_fonts(&[SessionFont::Cached(id)])
                .unwrap();
        }
    }
    use crate::{BrushHandle, ColorRef, DeviceMetrics, Object, PenHandle};

    fn strike(height: u16, leading: u16, dpi: (u16, u16), face: &[u8]) -> [u8; 170] {
        let mut bytes = [0; 170];
        for (offset, value) in [
            (0, 0x0100),
            (70, dpi.1),
            (72, dpi.0),
            (74, height - 1),
            (76, leading),
            (83, 400),
            (86, 8),
            (88, height),
            (91, 8),
            (93, 8),
            (99, 2),
        ] {
            bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        for (offset, value) in [(2, 170u32), (105, 156), (113, 124)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        }
        bytes[95..97].copy_from_slice(b"AB");
        bytes[124] = 0x80;
        bytes[156..156 + face.len()].copy_from_slice(face);
        bytes
    }

    fn stock_fon() -> [u8; 480] {
        let mut data = [0; 480];
        let system = strike(15, 0, (96, 96), b"System");
        let mut terminal = strike(12, 0, (96, 96), b"Terminal");
        terminal[85] = 255;
        data[..2].copy_from_slice(b"MZ");
        data[0x3c] = 0x40;
        data[0x40..0x42].copy_from_slice(b"NE");
        for (offset, value) in [
            (0x64, 0x28u16),
            (0x66, 0x4c),
            (0x6a, 0x8008),
            (0x6c, 2),
            (0x72, 140),
            (0x74, 170),
            (0x78, 0x801c),
            (0x7e, 310),
            (0x80, 170),
            (0x84, 0x801e),
        ] {
            data[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        }
        data[140..310].copy_from_slice(&system);
        data[310..].copy_from_slice(&terminal);
        data
    }

    #[test]
    fn font_module_requires_ne_and_counts_all_its_strikes() {
        let mut gdi = Gdi::new();
        let module = include_bytes!("../tests/fixtures/probe.fon");
        assert_eq!(
            gdi.add_font_module(b"probe.fon", include_bytes!("../tests/fixtures/probe.fnt")),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.add_font_module(b"probe.fon", &module[..100]),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.add_font_module(b"probe.fon", module), Ok(2));
    }

    #[test]
    fn native_and_oem_metafiles_realize_logical_fonts_on_the_destination() {
        let mut storage = [0; 320];
        let (storage, length) = {
            let mut recorder = Gdi::new();
            let dc = recorder.create_metafile(&mut storage).unwrap();
            let request = LogFont {
                height: 6,
                width: 8,
                weight: 400,
                clip_precision: 2,
                pitch_and_family: 1,
                ..LogFont::default()
            }
            .with_face(b"Probe")
            .unwrap();
            let font = recorder.create_font_indirect(&request).unwrap();
            recorder.select_font(dc, font).unwrap();
            recorder
                .set_background_mode(dc, BackgroundMode::Transparent)
                .unwrap();
            recorder.set_text_color(dc, ColorRef::WHITE).unwrap();
            recorder.set_text_character_extra(dc, 1).unwrap();
            recorder.set_text_justification(dc, 3, 2).unwrap();
            recorder.text_out(dc, Point::new(2, 4), b"ABA").unwrap();
            recorder.set_text_justification(dc, 0, 0).unwrap();
            recorder.select_font(dc, FontHandle::OEM_FIXED).unwrap();
            recorder.text_out(dc, Point::new(4, 7), b"A").unwrap();
            recorder.select_default_font(dc).unwrap();
            recorder.text_out(dc, Point::new(6, 9), b"A").unwrap();
            let file = recorder.close_metafile(dc).unwrap();
            recorder.delete_object(Object::Font(font)).unwrap();
            let length = recorder.metafile_bytes(file).unwrap().len();
            (recorder.delete_metafile(file).unwrap(), length)
        };

        let mut oem = *include_bytes!("../tests/fixtures/win101-oem-font.met");
        let oem_len = oem.len();
        let mut truncated_text = oem;
        truncated_text[0x6a] = 9;
        let mut pixels = [0; 32 * 24];
        let mut stocks = stock_fon();
        stocks[140 + 124] = 0x40;
        stocks[310 + 124] = 0x20;
        let mut target = Gdi::new();
        target.install_hercules_stock_fonts(&stocks).unwrap();
        target
            .add_font_resource(b"probe.fnt", include_bytes!("../tests/fixtures/probe.fnt"))
            .unwrap();
        let dc = target.create_compatible_dc().unwrap();
        let bitmap = target.create_bitmap(32, 24, &mut pixels).unwrap();
        target.select_bitmap(dc, bitmap).unwrap();
        target.select_font(dc, FontHandle::OEM_FIXED).unwrap();
        let native = target.get_metafile(storage, length).unwrap();
        let oem = target.get_metafile(&mut oem, oem_len).unwrap();
        for (file, extra) in [(native, &[(6, 7), (7, 9)][..]), (oem, &[][..])] {
            for _ in 0..=crate::context::MAX_OBJECTS {
                target.set_bitmap_pixels(bitmap, &[0; 32 * 24]).unwrap();
                target.play_metafile(dc, file).unwrap();
                assert_eq!(target.text_face(dc), Ok(b"Terminal".as_slice()));
            }
            for (index, &pixel) in target.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
                let point = (index % 32, index / 32);
                let expected = [(2, 4), (21, 4)].contains(&point) || extra.contains(&point);
                assert_eq!(
                    pixel,
                    if expected { ColorRef::WHITE.raw() } else { 0 },
                    "{point:?}"
                );
            }
        }
        let corrupt = crate::metafile::legacy::Metafile::parse(&truncated_text).unwrap();
        target.set_bitmap_pixels(bitmap, &[0; 32 * 24]).unwrap();
        assert_eq!(
            target.play_legacy_metafile(dc, corrupt),
            Err(crate::metafile::LegacyPlaybackError::Malformed(
                crate::metafile::legacy::Error::InvalidCommandLength,
            )),
        );
        assert_eq!(target.bitmap_pixels(bitmap).unwrap(), [0; 32 * 24]);
        assert!(target.remove_font_resource(b"probe.fnt"));
        assert_eq!(
            target.add_font_resource(b"probe.fnt", include_bytes!("../tests/fixtures/probe.fnt")),
            Ok(1)
        );
    }

    #[test]
    fn text_out_rotates_advance_and_glyph_about_independent_origins() {
        let resource = strike(6, 0, (60, 60), b"Test");
        let mut pixels = [0; 40 * 32];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(40, 32, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        gdi.add_font_resource(b"test.fnt", &resource).unwrap();

        let font = gdi
            .create_font(
                6, 8, 4500, 0, 400, false, false, false, 0, 0, 0, 0, 0, b"Test",
            )
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.set_text_character_extra(dc, 2).unwrap();
        assert_eq!(gdi.text_extent(dc, b"AA"), Ok(Point::new(20, 6)));
        gdi.text_out(dc, Point::new(5, 16), b"AA").unwrap();

        let font = gdi
            .create_font_indirect(&LogFont {
                height: 6,
                width: 8,
                orientation: -2700,
                ..LogFont::default()
            })
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.set_text_character_extra(dc, 0).unwrap();
        gdi.text_out(dc, Point::new(16, 18), b"AA").unwrap();
        for (i, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let position = (i % 40, i / 40);
            let expected = [(5, 16), (5, 6), (16, 17), (24, 17)].contains(&position);
            assert_eq!(
                pixel,
                if expected { ColorRef::WHITE.raw() } else { 0 },
                "{position:?}"
            );
        }
    }

    #[test]
    fn arbitrary_text_angle_rotates_background_and_respects_clip() {
        let resource = strike(6, 0, (60, 60), b"Test");
        let mut pixels = [0; 32 * 32];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Opaque).unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        let background = ColorRef::rgb(23, 19, 3);
        gdi.set_background_color(dc, background).unwrap();
        gdi.add_font_resource(b"test.fnt", &resource).unwrap();
        let font = gdi
            .create_font_indirect(&LogFont {
                height: 12,
                width: 16,
                orientation: -300,
                ..LogFont::default()
            })
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.exclude_clip_rect(dc, Rect::new(11, 13, 12, 14))
            .unwrap();
        gdi.text_out(dc, Point::new(12, 12), b"A").unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(12, 13)), Ok(ColorRef::WHITE));
        assert_eq!(gdi.bitmap_pixels(bitmap).unwrap()[13 * 32 + 11], 0);
        assert_eq!(gdi.get_pixel(dc, Point::new(12, 16)), Ok(background));
        assert_eq!(gdi.get_pixel(dc, Point::new(15, 12)), Ok(ColorRef::BLACK));
        let painted = gdi
            .bitmap_pixels(bitmap)
            .unwrap()
            .iter()
            .filter(|&&pixel| pixel != 0)
            .count();
        assert_eq!(
            gdi.text_out(dc, Point::new(i32::MAX, 12), b"A"),
            Err(Error::Overflow)
        );
        assert_eq!(
            gdi.bitmap_pixels(bitmap)
                .unwrap()
                .iter()
                .filter(|&&pixel| pixel != 0)
                .count(),
            painted
        );
    }

    #[test]
    fn stroke_and_underline_rotate_with_a_reflected_viewport() {
        let mut resource = strike(6, 0, (60, 60), b"Vector");
        resource[66] = 1;
        resource[117..123].copy_from_slice(&[0, 0, 5, 0, 5, 0]);
        resource[124..129].copy_from_slice(&[0x80, 1, 0, 3, 0]);
        let mut pixels = [0; 32 * 32];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_mapping(
            dc,
            crate::Mapping::new(
                Point::new(0, 0),
                Point::new(1, 1),
                Point::new(32, 0),
                Point::new(-1, 1),
            )
            .unwrap(),
        )
        .unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        gdi.add_font_resource(b"vector.fnt", &resource).unwrap();
        let font = gdi
            .create_font_indirect(&LogFont {
                height: 6,
                width: 8,
                orientation: 900,
                underline: 1,
                ..LogFont::default()
            })
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.text_out(dc, Point::new(10, 16), b"A").unwrap();
        for (i, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let position = (i % 32, i / 32);
            let expected = matches!(position, (22, 12..=15) | (16, 8..=15));
            assert_eq!(
                pixel,
                if expected { ColorRef::WHITE.raw() } else { 0 },
                "{position:?}"
            );
        }
    }

    #[test]
    fn native_and_oem_metafiles_replay_both_font_angles() {
        let mut native = [0; 220];
        let mut oem = *include_bytes!("../tests/fixtures/win101-oem-rotated-font.met");
        let oem_len = oem.len();
        let mut pixels = [0; 32 * 32];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut native).unwrap();
        let font = gdi
            .create_font_indirect(
                &LogFont {
                    height: 6,
                    width: 8,
                    escapement: 900,
                    orientation: 450,
                    weight: 400,
                    clip_precision: 2,
                    pitch_and_family: 1,
                    ..LogFont::default()
                }
                .with_face(b"Probe")
                .unwrap(),
            )
            .unwrap();
        gdi.select_font(recorder, font).unwrap();
        gdi.set_background_mode(recorder, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_text_color(recorder, ColorRef::WHITE).unwrap();
        gdi.set_text_character_extra(recorder, 1).unwrap();
        gdi.set_text_justification(recorder, 3, 2).unwrap();
        gdi.text_out(recorder, Point::new(2, 30), b"ABA").unwrap();
        let native = gdi.close_metafile(recorder).unwrap();
        gdi.delete_object(Object::Font(font)).unwrap();

        let oem = gdi.get_metafile(&mut oem, oem_len).unwrap();
        gdi.add_font_resource(b"probe.fnt", include_bytes!("../tests/fixtures/probe.fnt"))
            .unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(32, 32, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        for file in [native, oem] {
            gdi.set_bitmap_pixels(bitmap, &[0; 32 * 32]).unwrap();
            gdi.play_metafile(dc, file).unwrap();
            for (i, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
                let position = (i % 32, i / 32);
                let expected = matches!(position, (2, 10 | 11 | 29 | 30));
                assert_eq!(
                    pixel,
                    if expected { ColorRef::WHITE.raw() } else { 0 },
                    "{position:?}"
                );
            }
        }
    }

    #[test]
    fn stock_indexes_and_hercules_default_font_use_installed_strikes() {
        let data = stock_fon();
        let mut corrupted = data;
        corrupted[310 + 85] = 0;
        let mut pixels = [0; 15 * 10];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(10, 15, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        gdi.set_background_color(dc, ColorRef::BLACK).unwrap();

        use Object::{Brush, Font, Pen};
        let spare = gdi.get_stock_object(9).unwrap();
        assert!(matches!(spare, Pen(handle) if handle != PenHandle::NULL));
        assert_eq!(gdi.get_object(spare), gdi.get_object(Pen(PenHandle::NULL)));
        let expected = [
            Brush(BrushHandle::WHITE),
            Brush(BrushHandle::LIGHT_GRAY),
            Brush(BrushHandle::GRAY),
            Brush(BrushHandle::DARK_GRAY),
            Brush(BrushHandle::BLACK),
            Brush(BrushHandle::NULL),
            Pen(PenHandle::WHITE),
            Pen(PenHandle::BLACK),
            Pen(PenHandle::NULL),
            spare,
            Font(FontHandle::OEM_FIXED),
            Font(FontHandle::ANSI_FIXED),
            Font(FontHandle::ANSI_VARIABLE),
            Font(FontHandle::SYSTEM),
            Font(FontHandle::DEVICE_DEFAULT),
        ];
        for (index, object) in expected.into_iter().enumerate() {
            assert_eq!(gdi.get_stock_object(index as u32), Some(object));
        }
        assert_eq!(gdi.get_stock_object(15), None);
        assert_eq!(gdi.get_stock_object(u32::MAX), None);
        assert_eq!(gdi.text_face(dc), Err(Error::InvalidHandle));
        assert_eq!(
            gdi.install_hercules_stock_fonts(&corrupted),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.text_face(dc), Err(Error::InvalidHandle));
        assert_eq!(gdi.add_font_resource(b"hifonts.fon", &data), Ok(2));
        assert_eq!(gdi.install_hercules_stock_fonts(&data), Ok(()));
        assert_eq!(gdi.install_hercules_stock_fonts(&data), Ok(()));
        assert!(gdi.remove_font_resource(b"HIFONTS.FON"));
        assert!(!gdi.remove_font_resource(b"HIFONTS.FON"));
        assert_eq!(gdi.text_face(dc), Ok(b"System".as_slice()));
        assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(8, 15)));
        gdi.text_out(dc, Point::new(0, 0), b"A").unwrap();
        assert_eq!(&gdi.bitmap_pixels(bitmap).unwrap()[..2], &[0xffffff, 0]);

        let terminal = gdi.log_font(FontHandle::OEM_FIXED).unwrap();
        assert_eq!(
            (terminal.face_name(), terminal.charset),
            (b"Terminal".as_slice(), 255)
        );
        assert_eq!(
            gdi.log_font(FontHandle::ANSI_FIXED).unwrap().face_name(),
            b"Courier"
        );
        assert_eq!(
            gdi.log_font(FontHandle::ANSI_VARIABLE).unwrap().face_name(),
            b"Helv"
        );
        assert_eq!(
            gdi.log_font(FontHandle::DEVICE_DEFAULT),
            Ok(LogFont::default())
        );
        assert_eq!(
            gdi.select_font(dc, FontHandle::OEM_FIXED),
            Ok(Some(FontHandle::SYSTEM))
        );
        assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(8, 12)));
        gdi.save_dc(dc).unwrap();
        gdi.select_default_font(dc).unwrap();
        assert_eq!(gdi.text_face(dc), Ok(b"System".as_slice()));
        gdi.restore_dc(dc, -1).unwrap();
        assert_eq!(gdi.text_face(dc), Ok(b"Terminal".as_slice()));
        gdi.select_default_font(dc).unwrap();
        assert_eq!(gdi.delete_object(Font(FontHandle::OEM_FIXED)), Ok(()));
        assert_eq!(gdi.delete_object(Pen(PenHandle::BLACK)), Ok(()));
        assert_eq!(gdi.delete_object(Brush(BrushHandle::WHITE)), Ok(()));
        assert_eq!(gdi.log_font(FontHandle::OEM_FIXED), Ok(terminal));
        assert_eq!(
            gdi.select_font(dc, FontHandle::OEM_FIXED),
            Ok(Some(FontHandle::SYSTEM))
        );
        assert_eq!(gdi.text_face(dc), Ok(b"Terminal".as_slice()));
    }

    #[test]
    fn continuing_text_extent_preserves_justification_only_after_success() {
        let resource = strike(6, 0, (60, 60), b"Test");
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let font = gdi
            .create_raster_font(RasterFont::parse(&resource).unwrap())
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        gdi.set_text_justification(dc, 1, 2).unwrap();
        assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(8, 6)));
        assert_eq!(gdi.continuing_text_extent(dc, b"A"), Ok(Point::new(8, 6)));
        assert_eq!(gdi.text_extent(dc, b"A"), Ok(Point::new(9, 6)));
        gdi.set_text_character_extra(dc, i32::MAX - 8).unwrap();
        assert_eq!(gdi.continuing_text_extent(dc, b"A"), Err(Error::Overflow));
        gdi.set_text_character_extra(dc, 0).unwrap();
        assert_eq!(gdi.continuing_text_extent(dc, b"A"), Ok(Point::new(9, 6)));
        assert_eq!(gdi.continuing_text_extent(dc, b"A"), Ok(Point::new(8, 6)));
    }

    #[test]
    fn metafile_replays_text_bytes_and_justification() {
        let data = stock_fon();
        let mut recording = [0; 256];
        let mut direct_pixels = [0; 64 * 15];
        let mut replay_pixels = [0; 64 * 15];
        let mut gdi = Gdi::new();
        gdi.install_hercules_stock_fonts(&data).unwrap();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        let target = gdi.create_compatible_dc().unwrap();
        let direct = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(64, 15, &mut replay_pixels).unwrap();
        let other = gdi.create_bitmap(64, 15, &mut direct_pixels).unwrap();
        gdi.select_bitmap(target, bitmap).unwrap();
        gdi.select_bitmap(direct, other).unwrap();
        let ink = ColorRef::rgb(0x13, 0x47, 0xa5);
        for dc in [recorder, direct] {
            gdi.set_text_color(dc, ink).unwrap();
            gdi.set_background_color(dc, ColorRef::WHITE).unwrap();
            gdi.set_text_character_extra(dc, 1).unwrap();
            gdi.set_text_justification(dc, 2, 3).unwrap();
            gdi.text_out(dc, Point::new(1, 0), b"A\0ABA").unwrap();
            gdi.text_out(dc, Point::new(52, 0), b"A").unwrap();
        }
        assert_eq!(
            gdi.text_extent(recorder, b"A"),
            gdi.text_extent(direct, b"A")
        );
        let handle = gdi.close_metafile(recorder).unwrap();
        gdi.play_metafile(target, handle).unwrap();
        let pixels = gdi.bitmap_pixels(bitmap).unwrap();
        assert!(pixels.contains(&ink.raw()));
        assert!(pixels.contains(&ColorRef::WHITE.raw()));
        assert_eq!(pixels, gdi.bitmap_pixels(other).unwrap());
        assert_eq!(gdi.text_extent(target, b"A"), gdi.text_extent(direct, b"A"));
    }

    #[test]
    fn logical_font_height_width_and_aspect_select_the_correct_strike() {
        let small = strike(6, 0, (60, 60), b"Test");
        let tall = strike(9, 4, (120, 60), b"Test");
        let unrelated = strike(7, 0, (120, 60), b"Other");
        let mut gdi = Gdi::new();
        let metrics = DeviceMetrics::new(Point::new(200, 100), Point::new(100, 100)).unwrap();
        let dc = gdi.create_compatible_dc_with_metrics(metrics).unwrap();
        gdi.add_font_resource(b"TEST6.FNT", &small).unwrap();
        gdi.add_font_resource(b"TEST9.FNT", &tall).unwrap();
        gdi.add_font_resource(b"OTHER.FNT", &unrelated).unwrap();

        let base = LogFont {
            height: 7,
            quality: LogFont::PROOF_QUALITY,
            ..LogFont::default()
        }
        .with_face(b"tEsT")
        .unwrap();
        for (request, expected) in [
            (base, 6),
            (LogFont { height: 3, ..base }, 6),
            (LogFont { height: -5, ..base }, 9),
            (LogFont { height: 0, ..base }, 9),
        ] {
            let font = gdi.create_font_indirect(&request).unwrap();
            assert_eq!(gdi.log_font(font), Ok(request));
            gdi.select_font(dc, font).unwrap();
            assert_eq!(gdi.text_metrics(dc).unwrap().height, expected);
            assert_eq!(gdi.text_face(dc), Ok(b"Test".as_slice()));
        }

        let font = gdi
            .create_font(
                12,
                24,
                0,
                0,
                400,
                false,
                false,
                false,
                0,
                0,
                0,
                LogFont::DRAFT_QUALITY,
                0,
                b"missing",
            )
            .unwrap();
        gdi.select_font(dc, font).unwrap();
        assert_eq!(gdi.text_face(dc), Ok(b"Test".as_slice()));
        assert_eq!(gdi.text_extent(dc, b"AA"), Ok(Point::new(48, 12)));
    }

    #[test]
    fn enumeration_keeps_one_strike_per_face_and_removed_fonts_remain_pinned() {
        let a = strike(6, 0, (60, 60), b"Test");
        let b = strike(8, 0, (60, 60), b"TEST");
        let c = strike(9, 0, (60, 60), b"Other");
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        assert_eq!(gdi.add_font_resource(b"A", &a), Ok(1));
        assert_eq!(gdi.add_font_resource(b"a", &a), Ok(1));
        assert_eq!(
            gdi.add_font_resource(b"a", &b),
            Err(Error::InvalidParameter)
        );
        assert_eq!(gdi.add_font_resource(b"b", &b), Ok(1));
        assert_eq!(gdi.add_font_resource(b"c", &c), Ok(1));
        assert_eq!(
            gdi.add_font_resource(b"bad", &c[..100]),
            Err(Error::InvalidParameter)
        );
        let mut visited = 0;
        let result = gdi.enum_fonts(dc, None, |log, actual, kind| {
            assert_eq!(kind, FontType::Raster);
            assert_eq!((log.height, log.width), (actual.height as i32, 8));
            assert_eq!(
                log.face_name(),
                [b"Test".as_slice(), b"Other".as_slice()][visited]
            );
            visited += 1;
            13
        });
        assert_eq!((result, visited), (Ok(13), 2));
        visited = 0;
        assert_eq!(
            gdi.enum_fonts(dc, Some(b"test"), |_, _, _| {
                visited += 1;
                1
            }),
            Ok(1)
        );
        assert_eq!(visited, 2);
        visited = 0;
        assert_eq!(
            gdi.enum_fonts(dc, Some(b"test"), |_, _, _| {
                visited += 1;
                0
            }),
            Ok(0)
        );
        assert_eq!(visited, 1);

        let request = LogFont {
            height: 6,
            ..LogFont::default()
        }
        .with_face(b"Test")
        .unwrap();
        let old = gdi.create_font_indirect(&request).unwrap();
        let new = gdi.create_font_indirect(&request).unwrap();
        gdi.select_font(dc, old).unwrap();
        gdi.save_dc(dc).unwrap();
        assert!(gdi.remove_font_resource(b"a"));
        assert!(gdi.remove_font_resource(b"a"));
        assert!(!gdi.remove_font_resource(b"a"));
        assert_eq!(gdi.text_metrics(dc).unwrap().height, 6);
        gdi.select_font(dc, new).unwrap();
        assert_eq!(gdi.text_metrics(dc).unwrap().height, 8);
        gdi.select_font(dc, old).unwrap();
        assert_eq!(gdi.text_metrics(dc).unwrap().height, 6);
        gdi.select_default_font(dc).unwrap();
        assert_eq!(gdi.delete_object(Object::Font(old)), Err(Error::InUse));
        gdi.restore_dc(dc, -1).unwrap();
        assert_eq!(gdi.text_metrics(dc).unwrap().height, 6);
        gdi.select_default_font(dc).unwrap();
        gdi.delete_object(Object::Font(old)).unwrap();
        gdi.add_font_resource(b"a", &c).unwrap();
    }

    #[test]
    fn synthesized_styles_and_scaled_cell_render_through_text_out() {
        let resource = strike(6, 0, (60, 60), b"Test");
        let mut pixels = [0; 24 * 12];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(24, 12, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_background_mode(dc, BackgroundMode::Transparent)
            .unwrap();
        gdi.set_text_color(dc, ColorRef::WHITE).unwrap();
        gdi.add_font_resource(b"TEST.FON", &resource).unwrap();
        let request = LogFont {
            height: 12,
            width: 16,
            weight: 700,
            italic: 1,
            underline: 1,
            strike_out: 1,
            quality: LogFont::DRAFT_QUALITY,
            ..LogFont::default()
        };
        let font = gdi.create_font_indirect(&request).unwrap();
        gdi.select_font(dc, font).unwrap();
        let metrics = gdi.text_metrics(dc).unwrap();
        assert!(metrics.italic && metrics.underlined && metrics.strike_out);
        assert_eq!(
            (metrics.height, metrics.average_width, metrics.weight),
            (12, 16, 700)
        );
        gdi.text_out(dc, Point::new(0, 0), b"A").unwrap();
        let pixels = gdi.bitmap_pixels(bitmap).unwrap();
        assert_eq!(
            &pixels[..8],
            &[0, 0, 0xffffff, 0xffffff, 0xffffff, 0xffffff, 0, 0]
        );
        for line in [5, 10] {
            assert_eq!(&pixels[line * 24..line * 24 + 16], &[0xffffff; 16]);
        }
        assert_eq!(
            gdi.text_out(dc, Point::new(i32::MAX - 16, 0), b"A"),
            Err(Error::Overflow)
        );
    }
}
