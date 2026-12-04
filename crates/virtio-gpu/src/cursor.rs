use super::{pixel_offset, Rect, WIDTH};

#[derive(Default)]
pub(super) struct Cursor {
    pub image: Vec<u8>,
    pub viewport: (u32, u32),
    pub position: (u32, u32),
    pub hotspot: (u32, u32),
    saved: Vec<u8>,
}

impl Cursor {
    fn origin(&self) -> (i64, i64) {
        (
            i64::from(self.position.0) - i64::from(self.hotspot.0),
            i64::from(self.position.1) - i64::from(self.hotspot.1),
        )
    }

    pub fn bounds(&self) -> Option<Rect> {
        if self.image.is_empty() {
            return None;
        }
        let (ox, oy) = self.origin();
        let x = ox.max(0);
        let y = oy.max(0);
        let right = (ox + 64).min(i64::from(self.viewport.0));
        let bottom = (oy + 64).min(i64::from(self.viewport.1));
        (x < right && y < bottom).then(|| Rect {
            x: x as u32,
            y: y as u32,
            width: (right - x) as u32,
            height: (bottom - y) as u32,
        })
    }

    pub fn restore(&mut self, screen: &mut [u8]) -> Option<Rect> {
        if self.saved.is_empty() {
            return None;
        }
        let rect = self.bounds()?;
        let width = rect.width as usize * 4;
        for (row, old) in self.saved.chunks_exact(width).enumerate() {
            let dst = pixel_offset(rect.x, rect.y + row as u32, WIDTH);
            screen[dst..dst + width].copy_from_slice(old);
        }
        self.saved.clear();
        Some(rect)
    }

    pub fn draw(&mut self, screen: &mut [u8]) -> Option<Rect> {
        let rect = self.bounds()?;
        let (ox, oy) = self.origin();
        let width = rect.width as usize * 4;
        for row in 0..rect.height {
            let x = (i64::from(rect.x) - ox) as u32;
            let y = (i64::from(rect.y + row) - oy) as u32;
            let src = pixel_offset(x, y, 64);
            let dst = pixel_offset(rect.x, rect.y + row, WIDTH);
            let background = &mut screen[dst..dst + width];
            self.saved.extend_from_slice(background);
            for (p, c) in background
                .chunks_exact_mut(4)
                .zip(self.image[src..src + width].chunks_exact(4))
            {
                let alpha = u32::from(c[3]);
                for i in 0..3 {
                    p[i] = ((u32::from(c[i]) * alpha + u32::from(p[i]) * (255 - alpha) + 127) / 255)
                        as u8;
                }
            }
        }
        Some(rect)
    }
}
