use super::{pixel_offset, word, Rect, Reply, Resource, INVALID_PARAMETER, OUT_OF_MEMORY, WIDTH};

pub(crate) const PLANES: usize = 4;
const MAX_SOURCE: u32 = 512;

pub(super) struct Overlay {
    pixels: Vec<u8>,
    source: Rect,
    origin: (i64, i64),
    size: (i64, i64),
    opacity: u32,
}

impl Overlay {
    pub(super) fn snapshot(request: &[u8], resource: &Resource) -> Reply<Self> {
        let source = Rect::read(request, 32)?;
        let origin = (word(request, 48)? as i32 as i64, word(request, 52)? as i32 as i64);
        let size = (i64::from(word(request, 56)?), i64::from(word(request, 60)?));
        let opacity = word(request, 64)?;
        if !source.fits(resource.width, resource.height) || source.width > MAX_SOURCE
            || source.height > MAX_SOURCE || size.0 == 0 || size.1 == 0 || opacity > 255
        {
            return Err(INVALID_PARAMETER);
        }
        let row_bytes = source.width as usize * 4;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(row_bytes * source.height as usize).map_err(|_| OUT_OF_MEMORY)?;
        for y in source.y..source.y + source.height {
            let start = pixel_offset(source.x, y, resource.width);
            pixels.extend_from_slice(&resource.pixels[start..start + row_bytes]);
        }
        if !resource.has_alpha() {
            for pixel in pixels.chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        Ok(Self { pixels, source, origin, size, opacity })
    }

    pub(super) fn bounds(&self, viewport: Rect) -> Option<Rect> {
        let (x, y) = self.origin;
        let right = (x + self.size.0).min(i64::from(viewport.width));
        let bottom = (y + self.size.1).min(i64::from(viewport.height));
        let x = x.max(0);
        let y = y.max(0);
        (right > x && bottom > y).then(|| Rect {
            x: x as u32, y: y as u32, width: (right - x) as u32, height: (bottom - y) as u32,
        })
    }

    pub(super) fn move_to(&mut self, [x, y]: [i32; 2]) -> bool {
        let origin = (i64::from(x), i64::from(y));
        if self.origin == origin {
            return false;
        }
        self.origin = origin;
        true
    }

    pub(super) fn composite(&self, screen: &mut [u8], area: Rect) {
        for y in area.y..area.y + area.height {
            let src_y = ((i64::from(y) - self.origin.1) * i64::from(self.source.height) / self.size.1) as u32;
            for x in area.x..area.x + area.width {
                let src_x = ((i64::from(x) - self.origin.0) * i64::from(self.source.width) / self.size.0) as u32;
                let src = pixel_offset(src_x, src_y, self.source.width);
                let dst = pixel_offset(x, y, WIDTH);
                let pixel = &self.pixels[src..src + 4];
                let alpha = (u32::from(pixel[3]) * self.opacity + 127) / 255;
                for (destination, &channel) in screen[dst..dst + 3].iter_mut().zip(pixel) {
                    *destination = ((u32::from(channel) * alpha
                        + u32::from(*destination) * (255 - alpha) + 127) / 255) as u8;
                }
            }
        }
    }
}
