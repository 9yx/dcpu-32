use dcpu32_gdi::{BrushHandle, ColorRef, DcHandle, Error, Gdi, Object, Rop3};

use crate::{Point, Rect, User, COLOR_WINDOWTEXT, GRAY_PATTERN};

use crate::text_layout::OEM_TEXT_BUFFER_BYTES;
const GRAY_MASK: Rop3 = Rop3::from_index(0xfa);

/// Count zero measures the text up to its first NUL. A zero width or height
/// makes USER measure both dimensions with the screen's system font.
pub struct GrayString<'s> {
    pub data: &'s [u8],
    pub count: i32,
    pub origin: Point,
    pub size: Point,
    pub brush: Option<BrushHandle>,
}

/// Draw into the supplied memory DC at its origin, with black as foreground.
/// The caller may also capture typed data. USER owns the DC and its bitmap.
pub type GrayStringProc<'p, 'a> =
    dyn FnMut(&mut Gdi<'a>, DcHandle, &[u8], i32) -> Result<bool, Error> + 'p;

impl User {
    /// Paint a checkerboard mask using an explicit brush or COLOR_WINDOWTEXT.
    /// A callback returning false for count -1 copies its ungrayed image and
    /// returns false. The scratch buffer comes back after the operation.
    pub fn gray_string<'a>(
        &self,
        gdi: &mut Gdi<'a>,
        screen: DcHandle,
        destination: DcHandle,
        request: GrayString<'_>,
        output: Option<&mut GrayStringProc<'_, 'a>>,
        scratch: &mut Option<&'a mut [u8]>,
    ) -> Result<bool, Error> {
        gdi.dc_from_raw(destination.raw())?;
        let memory = gdi.create_compatible_dc_from(screen)?;
        let mut bitmap = None;
        let result = (|| {
            let count = if request.count == 0 {
                let length = request.data.iter().position(|&byte| byte == 0);
                i32::try_from(length.unwrap_or(request.data.len())).map_err(|_| Error::Overflow)?
            } else {
                request.count
            };
            let measure = request.size.x == 0 || request.size.y == 0;
            let text = if measure || output.is_none() {
                // The OEM USER copies at most 128 bytes to the GDI text calls.
                let length = usize::try_from(count).unwrap_or(OEM_TEXT_BUFFER_BYTES);
                request
                    .data
                    .get(..length.min(OEM_TEXT_BUFFER_BYTES))
                    .ok_or(Error::InvalidParameter)?
            } else {
                &[]
            };
            let size = if measure { gdi.text_extent(memory, text)? } else { request.size };
            if size.x < 0 || size.y < 0 {
                return Err(Error::InvalidParameter);
            }
            if size.x == 0 || size.y == 0 {
                return Ok(false);
            }
            let origin = request.origin;
            let right = origin.x.checked_add(size.x).ok_or(Error::Overflow)?;
            let bottom = origin.y.checked_add(size.y).ok_or(Error::Overflow)?;
            let bounds = Rect::new(origin.x, origin.y, right, bottom);
            let handle = gdi.create_scratch_mono_bitmap(size.x as u32, size.y as u32, scratch)?;
            bitmap = Some(handle);
            gdi.select_bitmap(memory, handle)?;
            let mask = Rect::new(0, 0, size.x, size.y);
            gdi.pat_blt(memory, mask, Rop3::WHITENESS)?;
            let drawn = if let Some(output) = output {
                let state = gdi.save_dc(memory)?;
                let drawn = output(gdi, memory, request.data, count).and_then(|drawn| {
                    if drawn {
                        gdi.pattern_mask_blt(memory, mask, GRAY_PATTERN, GRAY_MASK)?;
                    }
                    Ok(drawn)
                });
                let restore = gdi.restore_dc(memory, state);
                drawn.and_then(|drawn| restore.map(|()| drawn))?
            } else {
                gdi.text_out(memory, Point::default(), text)?;
                gdi.pattern_mask_blt(memory, mask, GRAY_PATTERN, GRAY_MASK)?;
                true
            };
            if drawn || count == -1 {
                self.blit_brush_mask(gdi, destination, bounds, memory, Point::default(), request.brush, true)?;
            }
            Ok(drawn)
        })();
        let delete_dc = gdi.delete_dc(memory);
        let reclaim = bitmap.map(|handle| gdi.delete_packed_bitmap(handle)).transpose();
        let reclaim = reclaim.map(|buffer| {
            if let Some(buffer) = buffer {
                *scratch = Some(buffer);
            }
        });
        delete_dc.and(reclaim).and(result)
    }

    /// USER.353 paints the brush through black or white source bits. The source
    /// DC supplies the selected bitmap. A missing brush uses COLOR_WINDOWTEXT.
    pub fn blit_brush_mask(
        &self, gdi: &mut Gdi<'_>, destination: DcHandle, bounds: Rect,
        source: DcHandle, origin: Point, brush: Option<BrushHandle>, paint_black: bool,
    ) -> Result<(), Error> {
        let rop = Rop3::new(if paint_black { 0x00b8_074a } else { 0x00e2_0746 })?;
        gdi.set_text_color(destination, ColorRef::BLACK)?;
        gdi.set_background_color(destination, ColorRef::WHITE)?;
        let ink = match brush {
            Some(brush) => brush,
            None => gdi.create_solid_brush(self.get_sys_color(COLOR_WINDOWTEXT))?,
        };
        let draw = gdi.select_brush(destination, ink).and_then(|previous| {
            let draw = gdi.bit_blt(destination, bounds, source, origin, rop);
            draw.and(gdi.select_brush(destination, previous).map(|_| ()))
        });
        if brush.is_none() {
            let release = gdi.delete_object(Object::Brush(ink));
            draw.and(release)
        } else {
            draw
        }
    }
}
