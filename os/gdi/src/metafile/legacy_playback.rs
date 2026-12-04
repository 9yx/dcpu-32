use super::legacy::{self, Definition, Metafile, Record, RegionObject, RegionOperation};
use super::selection::{Kind, ReplayObjects};
use super::transfers::BlitRecord;
use super::{Command, LegacyPlaybackError, MetafileDevice, PathData, PatternData};
use crate::font::LogFont;
use crate::region::RegionDraw;
use crate::{BrushHandle, DcHandle, Error, Gdi, LogPen, Object, Region};

#[derive(Clone, Copy)]
enum Step<'a> {
    Noop,
    Fixed(Command<'a>),
    Define,
    Clip(RegionObject<'a>),
    Draw(RegionObject<'a>, RegionDraw<LegacyBrush<'a>>),
    SelectPen(u16, LogPen),
    SelectFont(u16, LogFont),
    SelectBrush(LegacyBrush<'a>),
    Transfer(BlitRecord<'a>),
}

#[derive(Clone, Copy)]
struct LegacyBrush<'a> {
    slot: u16,
    definition: Definition<'a>,
}

impl LegacyBrush<'_> {
    fn resolve(self, objects: &mut ReplayObjects, gdi: &mut Gdi<'_>) -> Result<BrushHandle, Error> {
        let brush = objects.resolve(gdi, u32::from(self.slot), Kind::Brush, |gdi| {
            match self.definition {
                Definition::Brush(log) => gdi.create_brush_indirect(log),
                Definition::Pattern(pattern) => {
                    PatternData::Pixels(&pattern.pixels()).realize(gdi, pattern.monochrome())
                }
                _ => Err(Error::InvalidParameter),
            }
            .map(Object::Brush)
        })?;
        match brush {
            Object::Brush(brush) => Ok(brush),
            _ => Err(Error::InvalidParameter),
        }
    }
}

impl<'a> Step<'a> {
    fn decode(
        metafile: Metafile<'a>,
        record: Record<'a>,
        defined: usize,
        depth: i32,
    ) -> Result<Self, LegacyPlaybackError> {
        use legacy::Command as Legacy;
        let command = record
            .command()
            .map_err(LegacyPlaybackError::Malformed)?
            .ok_or(LegacyPlaybackError::Unsupported(record.function()))?;
        let invalid = LegacyPlaybackError::Malformed(legacy::Error::InvalidObjectReference);
        let definition = |slot| {
            metafile
                .definition(slot, defined)
                .map_err(LegacyPlaybackError::Malformed)
        };
        let brush = |slot| match definition(slot)? {
            definition @ (Definition::Brush(_) | Definition::Pattern(_)) => {
                Ok(LegacyBrush { slot, definition })
            }
            _ => Err(invalid),
        };
        let fixed = match command {
            Legacy::MoveTo(point) => Command::MoveTo(point),
            Legacy::LineTo(point) => Command::LineTo(point),
            Legacy::Rectangle(rect) => Command::Rectangle(rect),
            Legacy::Ellipse(rect) => Command::Ellipse(rect),
            Legacy::Arc(rect, start, end) => Command::Arc(rect, start, end),
            Legacy::Pie(rect, start, end) => Command::Pie(rect, start, end),
            Legacy::RoundRect(rect, corner) => Command::RoundRect(rect, corner),
            Legacy::PatBlt(rect, rop) => Command::PatBlt(rect, rop),
            Legacy::SetPixel(point, color) => Command::SetPixel(point, color),
            Legacy::FloodFill(point, boundary) => Command::FloodFill(point, boundary),
            Legacy::SetMapMode(mode) => Command::SetMapMode(mode),
            Legacy::SetRop2(rop) => Command::SetRop2(rop),
            Legacy::SetRelAbs(mode) => Command::SetRelAbs(mode),
            Legacy::SetPolyFillMode(mode) => Command::SetPolyFillMode(mode),
            Legacy::SetWindowOrigin(value) => Command::SetWindowOrigin(value),
            Legacy::SetWindowExtent(value) => Command::SetWindowExtent(value),
            Legacy::SetViewportOrigin(value) => Command::SetViewportOrigin(value),
            Legacy::SetViewportExtent(value) => Command::SetViewportExtent(value),
            Legacy::OffsetWindowOrigin(value) => Command::OffsetWindowOrigin(value),
            Legacy::ScaleWindowExtent(num, den) => Command::ScaleWindowExtent(num, den),
            Legacy::OffsetViewportOrigin(value) => Command::OffsetViewportOrigin(value),
            Legacy::ScaleViewportExtent(num, den) => Command::ScaleViewportExtent(num, den),
            Legacy::SaveDc => Command::SaveDc,
            Legacy::RestoreDc(0) if depth == 0 => return Ok(Self::Noop),
            Legacy::RestoreDc(0) => Command::RestoreDc(-depth),
            Legacy::RestoreDc(level) if level > 0 && level <= depth => {
                Command::RestoreDc(level - depth - 1)
            }
            Legacy::RestoreDc(level) => Command::RestoreDc(level),
            Legacy::SetBkMode(mode) => Command::SetBkMode(mode),
            Legacy::SetBkColor(color) => Command::SetBkColor(color),
            Legacy::SetTextColor(color) => Command::SetTextColor(color),
            Legacy::SetTextCharacterExtra(extra) => Command::SetTextCharacterExtra(extra),
            Legacy::SetTextJustification(extra, breaks) => {
                Command::SetTextJustification(extra, breaks)
            }
            Legacy::TextOut(origin, text) => Command::TextOut(origin, text),
            Legacy::Escape(code, input) => Command::Escape(code, input),
            Legacy::Polygon(points) => Command::Polygon(PathData::Oem(points)),
            Legacy::Polyline(points) => Command::Polyline(PathData::Oem(points)),
            Legacy::SetStretchMode(mode) => Command::SetStretchBltMode(mode),
            Legacy::Transfer(transfer) => return Ok(Self::Transfer(transfer.record())),
            Legacy::ExcludeClipRect(rect) => Command::ExcludeClipRect(rect),
            Legacy::IntersectClipRect(rect) => Command::IntersectClipRect(rect),
            Legacy::OffsetClipRegion(delta) => Command::OffsetClipRegion(delta),
            Legacy::Define(_) if defined < usize::from(metafile.header().object_count) => {
                return Ok(Self::Define)
            }
            Legacy::Define(_) => return Err(invalid),
            Legacy::SelectObject(slot) => {
                return Ok(match definition(slot)? {
                    Definition::Region(region) => Self::Clip(region),
                    Definition::Pen(pen) => Self::SelectPen(slot, pen),
                    Definition::Font(font) => {
                        font.validate().map_err(LegacyPlaybackError::Drawing)?;
                        Self::SelectFont(slot, font)
                    }
                    definition => Self::SelectBrush(LegacyBrush { slot, definition }),
                })
            }
            Legacy::DrawRegion(region, operation) => {
                let Definition::Region(region) = definition(region)? else {
                    return Err(invalid);
                };
                let operation = match operation {
                    RegionOperation::Fill(slot) => RegionDraw::Fill(brush(slot)?),
                    RegionOperation::Frame(slot, size) => RegionDraw::Frame(brush(slot)?, size),
                    RegionOperation::Paint => RegionDraw::Paint,
                    RegionOperation::Invert => RegionDraw::Invert,
                };
                return Ok(Self::Draw(region, operation));
            }
        };
        Ok(Self::Fixed(fixed))
    }

    fn advance(self, defined: &mut usize, depth: &mut i32) -> Result<(), LegacyPlaybackError> {
        match self {
            Self::Define => *defined += 1,
            Self::Fixed(command) => command
                .update_depth(depth)
                .map_err(LegacyPlaybackError::Drawing)?,
            _ => {}
        }
        Ok(())
    }

    fn play(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        objects: &mut ReplayObjects,
        scratch: &mut [u32],
        driver: &mut Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), Error> {
        match self {
            Self::Fixed(command) => command.play(gdi, dc, scratch, driver),
            Self::Transfer(transfer) => transfer.play(gdi, dc, scratch),
            Self::Define | Self::Noop => Ok(()),
            Self::Clip(region) => play_region(gdi, dc, region, None),
            Self::Draw(region, operation) => {
                let operation = operation.map_brush(|brush| brush.resolve(objects, gdi))?;
                play_region(gdi, dc, region, Some(operation))
            }
            Self::SelectPen(slot, pen) => {
                objects.select(gdi, dc, u32::from(slot), Kind::Pen, |gdi| {
                    gdi.create_pen_indirect(pen).map(Object::Pen)
                })
            }
            Self::SelectFont(slot, font) => objects.select_font(gdi, dc, u32::from(slot), &font),
            Self::SelectBrush(brush) => {
                let brush = brush.resolve(objects, gdi)?;
                gdi.select_brush(dc, brush).map(|_| ())
            }
        }
    }
}

#[inline(never)] // Keep the region workspace off the stream loop's frame.
fn play_region(
    gdi: &mut Gdi<'_>,
    dc: DcHandle,
    source: RegionObject<'_>,
    operation: Option<RegionDraw<BrushHandle>>,
) -> Result<(), Error> {
    let mut region = Region::EMPTY;
    region.load_disjoint_rects(source.rectangles())?;
    match operation {
        Some(operation) => gdi.apply_region_draw(dc, &region, operation),
        None => gdi.set_clip_region(dc, Some(&region)).map(|_| ()),
    }
}

impl Gdi<'_> {
    /// Play an OEM metafile after checking its commands and object references.
    pub fn play_legacy_metafile(
        &mut self,
        dc: DcHandle,
        metafile: Metafile<'_>,
    ) -> Result<(), LegacyPlaybackError> {
        self.play_legacy_stream(dc, metafile, &mut [], &mut None)
    }

    pub(super) fn play_legacy_stream(
        &mut self,
        dc: DcHandle,
        metafile: Metafile<'_>,
        scratch: &mut [u32],
        driver: &mut Option<&mut MetafileDevice<'_>>,
    ) -> Result<(), LegacyPlaybackError> {
        self.metafiles
            .reject_recording(dc)
            .map_err(LegacyPlaybackError::Drawing)?;
        let mut objects = ReplayObjects::new(self, dc).map_err(LegacyPlaybackError::Drawing)?;
        let (mut defined, mut depth) = (0, 0);
        for record in metafile.records() {
            Step::decode(metafile, record, defined, depth)?.advance(&mut defined, &mut depth)?;
        }
        defined = 0;
        depth = 0;
        let result = (|| {
            for record in metafile.records() {
                let step = Step::decode(metafile, record, defined, depth)?;
                self.check_metafile_abort(dc)
                    .map_err(LegacyPlaybackError::Drawing)?;
                step.play(self, dc, &mut objects, scratch, driver)
                    .map_err(LegacyPlaybackError::Drawing)?;
                step.advance(&mut defined, &mut depth)?;
            }
            Ok(())
        })();
        let unwound = if depth > 0 {
            self.restore_dc(dc, -depth)
        } else {
            Ok(())
        };
        let released = objects.finish(self, dc);
        result
            .and(unwound.map_err(LegacyPlaybackError::Drawing))
            .and(released.map_err(LegacyPlaybackError::Drawing))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorRef, PenHandle, Point, Rect};

    // Written by the original Windows 1.01 CompuData OEM GDI under DOSBox-X.
    // The probe used CreateMetaFile on disk, two combined rectangles, a
    // clipping region, independent FrameRgn/InvertRgn regions and an 8x8 DDB.
    const REGIONS: &[u8; 364] = include_bytes!("../../tests/fixtures/win101-oem-region.met");
    const SHAPES: &[u8; 220] = include_bytes!("../../tests/fixtures/win101-oem-shapes.met");
    const PATHS: &[u8; 58] = include_bytes!("../../tests/fixtures/win101-oem-path.met");
    const FLOOD: &[u8; 30] = include_bytes!("../../tests/fixtures/win101-oem-flood.met");

    #[test]
    fn zero_restore_unwinds_only_the_metafiles_saves() {
        let words: [u16; 23] = [
            2, 5, 0, 18, 0, 4, 0,
            3, 0x0127, 0, 2, 0x001e, 2, 0x001e,
            4, 0x0214, 7, 8, 3, 0x0127, 0, 2, 0,
        ];
        let bytes = words.map(u16::to_le_bytes);
        let file = Metafile::parse(bytes.as_flattened()).unwrap();
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let caller = gdi.save_dc(dc).unwrap();
        gdi.move_to(dc, Point::new(4, 6)).unwrap();
        gdi.play_legacy_metafile(dc, file).unwrap();
        assert_eq!(gdi.current_position(dc), Ok(Point::new(4, 6)));
        gdi.restore_dc(dc, caller).unwrap();
        assert_eq!(gdi.current_position(dc), Ok(Point::default()));
    }

    #[test]
    fn plays_the_color_pattern_written_by_the_oem_ega_driver() {
        let stream = include_bytes!("../../tests/fixtures/win101-oem-ega-pattern.met");
        let image = Metafile::parse(stream).unwrap();
        let mut pixels = [0; 48];
        let mut mask = [0; 16];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(8, 8, 3, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.play_legacy_metafile(dc, image).unwrap();
        let mut packed = [0; 48];
        gdi.get_bitmap_bits(bitmap, &mut packed).unwrap();
        assert_eq!(packed, &stream[50..98]);

        let mono = gdi.create_packed_bitmap(8, 8, 1, 1, &mut mask).unwrap();
        gdi.select_bitmap(dc, mono).unwrap();
        gdi.set_background_color(dc, ColorRef::rgb(255, 255, 0))
            .unwrap();
        gdi.play_legacy_metafile(dc, image).unwrap();
        let mut packed = [0; 16];
        gdi.get_bitmap_bits(mono, &mut packed).unwrap();
        // Original playback keeps the white pattern bit and drops yellow,
        // even with yellow selected as the destination background.
        assert_eq!(
            packed,
            [0x20, 0, 0x40, 0, 0x80, 0, 1, 0, 2, 0, 4, 0, 8, 0, 16, 0]
        );
    }

    #[test]
    fn replays_scale_window_extent_by_its_gdi_ordinal() {
        use crate::MapMode;

        // A memory metafile from the OEM GDI with its second SetPixel
        // replaced by ScaleWindowExt (ordinal 16, four parameter words).
        // OEM playback returned true, a window extent of (8, 1), and DDB row 0x60.
        let mut stream = *include_bytes!("../../tests/fixtures/win101-oem-scale-window.met");
        let mut pixels = [0; 8];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(8, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        gdi.set_map_mode(dc, MapMode::Anisotropic).unwrap();
        gdi.set_window_extent(dc, Point::new(4, 1)).unwrap();
        gdi.set_viewport_extent(dc, Point::new(4, 1)).unwrap();

        let len = stream.len();
        let file = gdi.get_metafile(&mut stream, len).unwrap();
        gdi.play_metafile(dc, file).unwrap();

        assert_eq!(gdi.window_extent(dc), Ok(Point::new(8, 1)));
        assert_eq!(gdi.viewport_extent(dc), Ok(Point::new(4, 1)));
        let white = ColorRef::WHITE.raw();
        assert_eq!(
            gdi.bitmap_pixels(bitmap),
            Ok(&[0, white, white, 0, 0, 0, 0, 0][..])
        );
    }

    #[test]
    fn clipped_pixel_and_flood_fill_do_not_stop_metafile_playback() {
        let mut oem = *include_bytes!("../../tests/fixtures/win101-oem-clipped-drawing.met");
        let mut native = [0; 192];
        let mut pixels = [0; 4];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_packed_bitmap(8, 2, 1, 1, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let clip = Region::rectangle(Rect::new(2, 0, 5, 2));
        gdi.set_clip_region(dc, Some(&clip)).unwrap();

        let white = ColorRef::WHITE;
        let clipped = Point::new(6, 0);
        assert_eq!(
            gdi.set_pixel(dc, clipped, white),
            Err(Error::InvalidParameter)
        );
        assert_eq!(
            gdi.flood_fill(dc, clipped, ColorRef::BLACK, &mut [], &mut []),
            Err(Error::InvalidParameter)
        );
        let recorder = gdi.create_metafile(&mut native).unwrap();
        for (x, y) in [(4, 0), (6, 0), (3, 1), (-1, 0), (2, 0)] {
            gdi.set_pixel(recorder, Point::new(x, y), white).unwrap();
        }
        gdi.flood_fill(recorder, clipped, ColorRef::BLACK, &mut [], &mut [])
            .unwrap();
        gdi.set_pixel(recorder, Point::new(4, 1), white).unwrap();
        let native = gdi.close_metafile(recorder).unwrap();
        let len = oem.len();
        let file = gdi.get_metafile(&mut oem, len).unwrap();

        for handle in [file, native] {
            let mut packed = [0; 4];
            gdi.set_bitmap_bits(bitmap, &packed).unwrap();
            gdi.play_metafile(dc, handle).unwrap();
            gdi.get_bitmap_bits(bitmap, &mut packed).unwrap();
            assert_eq!(packed, [0x28, 0, 0x18, 0]);
        }
    }

    #[test]
    fn replays_oem_and_native_flood_fill_with_destination_scratch() {
        let mut native_bytes = [0; 64];
        let mut oem_bytes = *FLOOD;
        let mut storage = [0; 64];
        let mut gdi = Gdi::new();
        let start = Point::new(3, 4);
        let boundary = ColorRef::rgb(128, 0, 0);
        let recorder = gdi.create_metafile(&mut native_bytes).unwrap();
        assert_eq!(
            gdi.flood_fill(recorder, start, boundary, &mut [], &mut []),
            Ok(0)
        );
        let native = gdi.close_metafile(recorder).unwrap();
        let oem = gdi.get_metafile(&mut oem_bytes, FLOOD.len()).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(8, 8, &mut storage).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();

        let mut before = [0; 64];
        for neighbor in [
            Point::new(2, 4),
            Point::new(4, 4),
            Point::new(3, 3),
            Point::new(3, 5),
        ] {
            before[neighbor.y as usize * 8 + neighbor.x as usize] = boundary.raw();
        }
        let mut expected = before;
        expected[4 * 8 + 3] = ColorRef::WHITE.raw();
        for file in [native, oem] {
            gdi.set_bitmap_pixels(bitmap, &before).unwrap();
            assert_eq!(
                gdi.play_metafile_with_scratch(dc, file, &mut [0; 65]),
                Err(Error::ScratchTooSmall)
            );
            assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), before);
            gdi.play_metafile_with_scratch(dc, file, &mut [0; 66])
                .unwrap();
            assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), expected);
        }
    }

    #[test]
    fn native_and_oem_vertex_records_match_direct_rasterization() {
        let polygon = [
            Point::new(2, 2),
            Point::new(11, 3),
            Point::new(9, 9),
            Point::new(1, 8),
        ];
        let polyline = [Point::new(1, 13), Point::new(8, 13), Point::new(9, 17)];
        let mut recording = [0; 160];
        let mut oem = *PATHS;
        let mut corrupt = *PATHS;
        corrupt[40..42].copy_from_slice(&4u16.to_le_bytes());
        let mut direct_pixels = [0; 16 * 20];
        let mut native_pixels = [0; 16 * 20];
        let mut oem_pixels = [0; 16 * 20];
        let mut gdi = Gdi::new();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        let origin = Point::new(70_000, -80_000);
        gdi.set_window_origin(recorder, origin).unwrap();
        let shifted = |point: Point| Point::new(point.x + origin.x, point.y + origin.y);
        gdi.polygon(recorder, &polygon.map(shifted), &mut [])
            .unwrap();
        gdi.polyline(recorder, &polyline.map(shifted)).unwrap();
        let native = gdi.close_metafile(recorder).unwrap();
        let size = gdi.metafile_bytes(native).unwrap().len();
        let buffer = gdi.delete_metafile(native).unwrap();
        let native = gdi.get_metafile(buffer, size).unwrap();
        let file = gdi.get_metafile(&mut oem, PATHS.len()).unwrap();

        let pen = gdi
            .create_styled_pen(crate::PenStyle::Dash, 0, ColorRef::WHITE)
            .unwrap();
        let brush = gdi.create_solid_brush(ColorRef::rgb(0, 128, 0)).unwrap();
        let mut bitmaps = [None; 3];
        for (index, pixels) in [&mut direct_pixels, &mut native_pixels, &mut oem_pixels]
            .into_iter()
            .enumerate()
        {
            let bitmap = gdi.create_bitmap(16, 20, pixels).unwrap();
            let dc = gdi.create_compatible_dc().unwrap();
            gdi.select_bitmap(dc, bitmap).unwrap();
            gdi.select_pen(dc, pen).unwrap();
            gdi.select_brush(dc, brush).unwrap();
            let malformed = Metafile::parse(&corrupt).unwrap();
            assert_eq!(
                gdi.play_legacy_metafile(dc, malformed),
                Err(LegacyPlaybackError::Malformed(
                    legacy::Error::InvalidCommandLength
                ))
            );
            assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 16 * 20]);
            match index {
                0 => {
                    gdi.polygon(dc, &polygon, &mut [Point::default(); 4])
                        .unwrap();
                    gdi.polyline(dc, &polyline).unwrap();
                }
                1 => gdi.play_metafile(dc, native).unwrap(),
                _ => gdi.play_metafile(dc, file).unwrap(),
            }
            assert_eq!(gdi.current_position(dc), Ok(Point::default()));
            bitmaps[index] = Some(bitmap);
        }
        let [direct, native, oem] =
            bitmaps.map(|bitmap| gdi.bitmap_pixels(bitmap.unwrap()).unwrap());
        assert_eq!(direct[5 * 16 + 5], ColorRef::rgb(0, 128, 0).raw());
        assert_eq!(native, direct);
        assert_eq!(oem, direct);
    }

    #[test]
    fn replays_oem_shapes_and_reversed_mapping_parameters() {
        use crate::{FillMode, MapMode, RelAbs, Rop2, Rop3};
        use legacy::Command as Recorded;

        let mut storage = *SHAPES;
        let image = Metafile::parse(SHAPES).unwrap();
        let ellipse = Rect::new(1, 1, 11, 8);
        let round = Rect::new(13, 1, 24, 9);
        let corner = Point::new(4, 6);
        let (arc, arc_start, arc_end) = (
            Rect::new(1, 11, 12, 22),
            Point::new(12, 16),
            Point::new(6, 11),
        );
        let (pie, pie_start, pie_end) = (
            Rect::new(14, 11, 25, 22),
            Point::new(25, 16),
            Point::new(19, 11),
        );
        let fill = Rect::new(28, 4, 32, 9);
        let point = Point::new(34, 7);
        let color = ColorRef::rgb(0x12, 0x34, 0x56);
        let expected = [
            Recorded::SaveDc,
            Recorded::SetMapMode(MapMode::Anisotropic),
            Recorded::SetWindowOrigin(Point::new(-3, 5)),
            Recorded::SetWindowExtent(Point::new(20, 25)),
            Recorded::SetViewportOrigin(Point::new(7, -9)),
            Recorded::SetViewportExtent(Point::new(40, 50)),
            Recorded::OffsetWindowOrigin(Point::new(11, -13)),
            Recorded::ScaleWindowExtent(Point::new(2, 5), Point::new(3, 7)),
            Recorded::OffsetViewportOrigin(Point::new(17, -19)),
            Recorded::ScaleViewportExtent(Point::new(3, 7), Point::new(4, 8)),
            Recorded::RestoreDc(-1),
            Recorded::SetRop2(Rop2::COPY_PEN),
            Recorded::SetRelAbs(RelAbs::Absolute),
            Recorded::SetPolyFillMode(FillMode::Winding),
            Recorded::Ellipse(ellipse),
            Recorded::RoundRect(round, corner),
            Recorded::Arc(arc, arc_start, arc_end),
            Recorded::Pie(pie, pie_start, pie_end),
            Recorded::PatBlt(fill, Rop3::PATCOPY),
            Recorded::SetPixel(point, color),
        ];
        assert!(image
            .records()
            .map(|record| record.command().unwrap().unwrap())
            .eq(expected));

        let mut direct_pixels = [0; 40 * 24];
        let mut replay_pixels = [0; 40 * 24];
        let mut gdi = Gdi::new();
        let direct = gdi.create_compatible_dc().unwrap();
        let replay = gdi.create_compatible_dc().unwrap();
        let direct_bitmap = gdi.create_bitmap(40, 24, &mut direct_pixels).unwrap();
        let replay_bitmap = gdi.create_bitmap(40, 24, &mut replay_pixels).unwrap();
        gdi.select_bitmap(direct, direct_bitmap).unwrap();
        gdi.select_bitmap(replay, replay_bitmap).unwrap();
        let white = gdi.create_pen(ColorRef::WHITE).unwrap();
        gdi.select_pen(direct, white).unwrap();
        gdi.select_pen(replay, white).unwrap();
        gdi.ellipse(direct, ellipse).unwrap();
        gdi.round_rect(direct, round, corner).unwrap();
        gdi.arc(direct, arc, arc_start, arc_end).unwrap();
        gdi.pie(direct, pie, pie_start, pie_end).unwrap();
        gdi.pat_blt(direct, fill, Rop3::PATCOPY).unwrap();
        gdi.set_pixel(direct, point, color).unwrap();

        let file = gdi.get_metafile(&mut storage, SHAPES.len()).unwrap();
        gdi.play_metafile(replay, file).unwrap();
        assert_eq!(
            gdi.bitmap_pixels(replay_bitmap),
            gdi.bitmap_pixels(direct_bitmap)
        );
        assert_eq!(gdi.map_mode(replay), Ok(MapMode::Text));
        assert_eq!(gdi.poly_fill_mode(replay), Ok(FillMode::Winding));

        let mut corrupt = *SHAPES;
        corrupt[0xc2..0xc4].copy_from_slice(&0x00cc_u16.to_le_bytes());
        assert_eq!(
            gdi.play_legacy_metafile(replay, Metafile::parse(&corrupt).unwrap()),
            Err(LegacyPlaybackError::Malformed(
                legacy::Error::InvalidRasterOperation
            )),
        );
    }

    #[test]
    fn plays_oem_region_objects_and_brushes_through_get_metafile() {
        let mut storage = *REGIONS;
        let mut pixels = [0; 256];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let file = gdi.get_metafile(&mut storage, REGIONS.len()).unwrap();
        // Repeat through object table capacity after restoring the destination's
        // clip. Every play must release its own pen and brush realization.
        for _ in 0..=crate::context::MAX_OBJECTS {
            gdi.select_clip_rgn(dc, None).unwrap();
            gdi.set_bitmap_pixels(bitmap, &[0; 256]).unwrap();
            gdi.play_metafile(dc, file).unwrap();
        }
        let white = ColorRef::WHITE.raw();
        let magenta = ColorRef::rgb(255, 0, 255).raw();
        for (index, &pixel) in gdi.bitmap_pixels(bitmap).unwrap().iter().enumerate() {
            let (x, y) = (index % 16, index / 16);
            let filled = (1..6).contains(&x) && (2..6).contains(&y)
                || (7..9).contains(&x) && (4..8).contains(&y);
            let frame = x < 5 && (10..14).contains(&y) && (matches!(x, 0 | 4) || y != 12);
            let line = y == 1 && (11..15).contains(&x);
            let invert = x < 2 && (6..8).contains(&y);
            let pattern = x < 4 && (8..10).contains(&y) && (x + y) % 2 == 0;
            let expected = if filled || frame {
                magenta
            } else if line || invert || pattern {
                white
            } else {
                0
            };
            assert_eq!(pixel, expected, "OEM metafile pixel at ({x}, {y})");
        }
        assert_eq!(gdi.select_pen(dc, PenHandle::NULL), Ok(PenHandle::BLACK));
        assert_eq!(
            gdi.select_brush(dc, BrushHandle::BLACK),
            Ok(BrushHandle::WHITE)
        );
        assert_eq!(gdi.clip_box(dc).unwrap().1, Rect::new(0, 0, 9, 14));
    }

    #[test]
    fn rejects_invalid_oem_bands_and_object_references_before_drawing() {
        let mut pixels = [0; 256];
        let mut gdi = Gdi::new();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(16, 16, &mut pixels).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        for (offset, value, error) in [
            (0x05a + 4 + 10, 1, legacy::Error::InvalidRegion),
            (0x0a0 + 4, 6, legacy::Error::InvalidObjectReference),
            (0x0a0 + 6, 2, legacy::Error::InvalidObjectReference),
        ] {
            let mut corrupt = *REGIONS;
            corrupt[offset] = value;
            let metafile = Metafile::parse(&corrupt).unwrap();
            assert_eq!(
                gdi.play_legacy_metafile(dc, metafile),
                Err(LegacyPlaybackError::Malformed(error))
            );
            assert_eq!(gdi.current_position(dc), Ok(Point::default()));
            assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), [0; 256]);
        }
    }
}
