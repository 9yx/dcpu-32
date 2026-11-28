use super::native::read_word;
use super::selection::{RecordedBrush, ReplayObjects, PATTERN_BYTES};
use crate::region::RegionDraw;
use crate::{DcHandle, Error, Gdi, Point, Rect, Region};

const FILL: u32 = 0x0228;
const FRAME: u32 = 0x0429;
const INVERT: u32 = 0x012a;
const PAINT: u32 = 0x012b;
const SELECT_CLIP: u32 = 0x012c;
const RECT_BYTES: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum RegionRecord<'a> {
    SelectClip(Option<RegionData<'a>>),
    Draw(RegionData<'a>, RegionDraw<RecordedBrush<'a>>),
}

#[derive(Clone, Copy)]
pub(crate) enum RegionData<'a> {
    Rectangles(&'a [Rect]),
    Bytes(&'a [u8]),
}

impl RegionData<'_> {
    fn byte_len(self) -> usize {
        match self {
            Self::Rectangles(rects) => rects.len() * RECT_BYTES,
            Self::Bytes(bytes) => bytes.len(),
        }
    }

    fn write(self, output: &mut [u8]) {
        match self {
            Self::Rectangles(rects) => {
                for (output, rect) in output.chunks_exact_mut(RECT_BYTES).zip(rects) {
                    for (field, coord) in output.chunks_exact_mut(4).zip([
                        rect.left,
                        rect.top,
                        rect.right,
                        rect.bottom,
                    ]) {
                        field.copy_from_slice(&coord.to_le_bytes());
                    }
                }
            }
            Self::Bytes(bytes) => output.copy_from_slice(bytes),
        }
    }

    fn load(self, region: &mut Region) -> Result<(), Error> {
        match self {
            Self::Rectangles(rects) => region.load_disjoint_rects(rects.iter().copied()),
            Self::Bytes(bytes) => {
                region.load_disjoint_rects(bytes.chunks_exact(RECT_BYTES).map(|rect| {
                    let coordinate =
                        |offset| i32::from_le_bytes(rect[offset..offset + 4].try_into().unwrap());
                    Rect::new(coordinate(0), coordinate(4), coordinate(8), coordinate(12))
                }))
            }
        }
    }
}

impl<'a> RegionRecord<'a> {
    pub(super) fn words(self) -> (u32, usize, [u32; 8]) {
        use RegionDraw::*;
        let mut words = [0; 8];
        let (opcode, count) = match self {
            Self::SelectClip(clip) => {
                words[0] = u32::from(clip.is_some());
                (SELECT_CLIP, 1)
            }
            Self::Draw(_, Fill(brush)) => {
                words[..4].copy_from_slice(&brush.words());
                (FILL, 4)
            }
            Self::Draw(_, Frame(brush, size)) => {
                [words[0], words[1]] = [size.x as u32, size.y as u32];
                words[2..6].copy_from_slice(&brush.words());
                (FRAME, 6)
            }
            Self::Draw(_, Paint) => (PAINT, 0),
            Self::Draw(_, Invert) => (INVERT, 0),
        };
        (opcode, count, words)
    }

    fn data(self) -> Option<RegionData<'a>> {
        match self {
            Self::SelectClip(clip) => clip,
            Self::Draw(region, _) => Some(region),
        }
    }

    fn brush(self) -> Option<RecordedBrush<'a>> {
        match self {
            Self::Draw(_, draw) => draw.brush(),
            Self::SelectClip(_) => None,
        }
    }

    pub(super) fn trailing_len(self) -> usize {
        let pattern = self.brush().and_then(RecordedBrush::pattern);
        self.data().map_or(0, RegionData::byte_len) + pattern.map_or(0, |_| PATTERN_BYTES)
    }

    pub(super) fn write(self, output: &mut [u8]) {
        let region = if let Some(pattern) = self.brush().and_then(RecordedBrush::pattern) {
            let (pixels, region) = output.split_at_mut(PATTERN_BYTES);
            pattern.write(pixels);
            region
        } else {
            output
        };
        if let Some(data) = self.data() {
            data.write(region);
        }
    }

    pub(super) fn decode(opcode: u32, payload: &'a [u8]) -> Result<Option<Self>, Error> {
        use RegionDraw::*;
        let (draw, bytes) = match opcode {
            SELECT_CLIP => {
                let (present, bytes) =
                    payload.split_at_checked(4).ok_or(Error::InvalidParameter)?;
                let clip = match read_word(present)? {
                    0 if bytes.is_empty() => None,
                    1 if bytes.len() % RECT_BYTES == 0 => Some(RegionData::Bytes(bytes)),
                    _ => return Err(Error::InvalidParameter),
                };
                return Ok(Some(Self::SelectClip(clip)));
            }
            FILL => {
                let (brush, bytes) = RecordedBrush::decode(payload)?;
                (Fill(brush), bytes)
            }
            FRAME => {
                let (size, bytes) = payload.split_at_checked(8).ok_or(Error::InvalidParameter)?;
                let size = Point::new(read_word(&size[..4])? as i32, read_word(&size[4..])? as i32);
                let (brush, bytes) = RecordedBrush::decode(bytes)?;
                (Frame(brush, size), bytes)
            }
            PAINT => (Paint, payload),
            INVERT => (Invert, payload),
            _ => return Ok(None),
        };
        if bytes.len() % RECT_BYTES != 0 {
            return Err(Error::InvalidParameter);
        }
        Ok(Some(Self::Draw(RegionData::Bytes(bytes), draw)))
    }

    #[inline(never)] // Allocate region workspace only for a region record.
    pub(super) fn validate(self) -> Result<(), Error> {
        if let Some(data) = self.data() {
            let mut region = Region::EMPTY;
            data.load(&mut region)?;
        }
        Ok(())
    }

    #[inline(never)] // The stream loop does not need a region workspace of its own.
    pub(super) fn play(
        self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        objects: &mut ReplayObjects,
    ) -> Result<(), Error> {
        let mut region = Region::EMPTY;
        if let Some(data) = self.data() {
            data.load(&mut region)?;
        }
        match self {
            Self::SelectClip(clip) => gdi.set_clip_region(dc, clip.map(|_| &region)).map(|_| ()),
            Self::Draw(_, draw) => {
                let draw = draw.map_brush(|brush| brush.resolve(objects, gdi))?;
                gdi.apply_region_draw(dc, &region, draw)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BrushHandle, ColorRef, CombineMode, Object, RegionKind, Rop3};

    #[test]
    fn records_region_operations_and_owned_brushes_and_replays_the_snapshot() {
        let mut recording = [0; 1200];
        let mut imported = [0; 1200];
        let mut surface = [0; 8 * 6];
        let red = ColorRef::rgb(255, 0, 0);
        let green = ColorRef::rgb(0, 255, 0);
        let blue = ColorRef::rgb(0, 0, 255);
        let white = ColorRef::WHITE;
        let mut pattern_pixels = [red.raw(); 64];
        pattern_pixels[3 * 8 + 1] = green.raw();

        let mut gdi = Gdi::new();
        let source = gdi.create_bitmap(8, 8, &mut pattern_pixels).unwrap();
        let pattern = gdi.create_pattern_brush(source).unwrap();
        let border = gdi.create_solid_brush(blue).unwrap();
        gdi.delete_bitmap(source).unwrap();
        let clip = gdi.create_rect_rgn(Rect::new(1, 0, 4, 2)).unwrap();
        let extension = gdi.create_rect_rgn(Rect::new(4, 1, 6, 3)).unwrap();
        gdi.combine_rgn(clip, clip, extension, CombineMode::Or)
            .unwrap();
        let banner = gdi.create_rect_rgn(Rect::new(0, 0, 8, 3)).unwrap();
        let empty = gdi.create_rect_rgn(Rect::default()).unwrap();
        let fill = gdi
            .create_rect_rgn(Rect::new(70_000, -79_997, 70_002, -79_996))
            .unwrap();
        let frame = gdi.create_rect_rgn(Rect::new(3, 3, 6, 6)).unwrap();
        let invert = gdi.create_rect_rgn(Rect::new(5, 2, 6, 3)).unwrap();

        let recorder = gdi.create_metafile(&mut recording).unwrap();
        gdi.save_dc(recorder).unwrap();
        gdi.select_clip_rgn(recorder, Some(clip)).unwrap();
        gdi.exclude_clip_rect(recorder, Rect::new(2, 0, 3, 1))
            .unwrap();
        gdi.offset_clip_rgn(recorder, Point::new(1, 0)).unwrap();
        gdi.intersect_clip_rect(recorder, Rect::new(0, 0, 6, 3))
            .unwrap();
        gdi.paint_rgn(recorder, banner).unwrap();
        gdi.restore_dc(recorder, -1).unwrap();
        gdi.select_clip_rgn(recorder, Some(empty)).unwrap();
        gdi.paint_rgn(recorder, banner).unwrap();
        gdi.select_clip_rgn(recorder, None).unwrap();
        gdi.set_window_origin(recorder, Point::new(70_000, -80_000))
            .unwrap();
        gdi.fill_rgn(recorder, fill, pattern).unwrap();
        gdi.set_window_origin(recorder, Point::default()).unwrap();
        gdi.frame_rgn(recorder, frame, border, 1, 1).unwrap();
        gdi.invert_rgn(recorder, invert).unwrap();
        gdi.offset_rgn(clip, Point::new(100, 100)).unwrap();
        for region in [clip, extension, banner, empty, fill, frame, invert] {
            gdi.delete_object(Object::Region(region)).unwrap();
        }
        gdi.delete_object(Object::Brush(pattern)).unwrap();
        gdi.delete_object(Object::Brush(border)).unwrap();
        let file = gdi.close_metafile(recorder).unwrap();
        let recorded = gdi.metafile_bytes(file).unwrap();
        let used = recorded.len();
        imported[..used].copy_from_slice(recorded);
        gdi.delete_metafile(file).unwrap();

        let file = gdi.get_metafile(&mut imported, used).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        let bitmap = gdi.create_bitmap(8, 6, &mut surface).unwrap();
        gdi.select_bitmap(dc, bitmap).unwrap();
        let caller_brush = gdi.create_solid_brush(white).unwrap();
        gdi.select_brush(dc, caller_brush).unwrap();
        let (r, g, b, w) = (red.raw(), green.raw(), blue.raw(), white.raw());
        let expected = [
            [0, 0, w, 0, w, 0, 0, 0],
            [0, 0, w, w, w, w, 0, 0],
            [0, 0, 0, 0, 0, 0, 0, 0],
            [r, g, 0, b, b, b, 0, 0],
            [0, 0, 0, b, 0, b, 0, 0],
            [0, 0, 0, b, b, b, 0, 0],
        ];
        for _ in 0..=crate::context::MAX_OBJECTS {
            gdi.set_bitmap_pixels(bitmap, &[0; 48]).unwrap();
            gdi.play_metafile(dc, file).unwrap();
            assert_eq!(gdi.bitmap_pixels(bitmap).unwrap(), expected.as_flattened());
        }
        assert_eq!(gdi.select_brush(dc, BrushHandle::BLACK), Ok(caller_brush));
        assert_eq!(gdi.clip_box(dc).unwrap().0, RegionKind::Simple);
        gdi.pat_blt(dc, Rect::new(7, 5, 8, 6), Rop3::WHITENESS)
            .unwrap();
        assert_eq!(gdi.get_pixel(dc, Point::new(7, 5)), Ok(white));
    }

    #[test]
    fn rejects_overlapping_import_and_keeps_a_capacity_failure_out_of_the_recording() {
        let mut malformed = [0; 56];
        malformed[..8].copy_from_slice(b"GDI32\0\x01\0");
        let words = [PAINT, 8, 0, 0, 2, 2, 1, 1, 3, 3];
        for (field, value) in malformed[8..48].chunks_exact_mut(4).zip(words) {
            field.copy_from_slice(&value.to_le_bytes());
        }
        let mut recording = [0; 40];
        let mut gdi = Gdi::new();
        assert_eq!(
            gdi.get_metafile(&mut malformed, 56),
            Err(Error::InvalidParameter)
        );
        let region = gdi.create_rect_rgn(Rect::new(0, 0, 2, 2)).unwrap();
        let recorder = gdi.create_metafile(&mut recording).unwrap();
        assert_eq!(
            gdi.select_clip_rgn(recorder, Some(region)),
            Err(Error::Capacity)
        );
        let point = Point::new(1, 1);
        gdi.move_to(recorder, point).unwrap();
        let file = gdi.close_metafile(recorder).unwrap();
        let dc = gdi.create_compatible_dc().unwrap();
        gdi.play_metafile(dc, file).unwrap();
        assert_eq!(gdi.current_position(dc), Ok(point));
    }
}
