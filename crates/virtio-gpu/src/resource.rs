use super::{
    double_word, pixel_offset, word, Rect, Reply, INVALID_PARAMETER, OUT_OF_MEMORY, UNSPEC,
};

struct Segment {
    address: usize,
    end: usize, // exclusive offset in the logical backing store
}

pub(super) struct Resource {
    pub width: u32,
    pub height: u32,
    // Stored in BGRA byte order. Cursor and overlay composition can use alpha.
    pub pixels: Vec<u8>,
    format: u32,
    backing: Vec<Segment>,
    ram_start: usize,
    ram_end: usize,
}

impl Resource {
    pub(super) fn has_alpha(&self) -> bool {
        !matches!(self.format, 2 | 4 | 68 | 134)
    }

    pub fn new(format: u32, width: u32, height: u32, budget: usize) -> Reply<Self> {
        if width == 0 || height == 0 || !matches!(format, 1..=4 | 67 | 68 | 121 | 134) {
            return Err(INVALID_PARAMETER);
        }
        let bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .filter(|n| *n <= budget)
            .ok_or(OUT_OF_MEMORY)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(bytes).map_err(|_| OUT_OF_MEMORY)?;
        pixels.resize(bytes, 0);
        Ok(Self {
            width,
            height,
            format,
            pixels,
            backing: Vec::new(),
            ram_start: 0,
            ram_end: 0,
        })
    }

    pub fn attach(&mut self, req: &[u8], dma_start: usize, ram_size: usize) -> Reply<()> {
        let count = word(req, 28)? as usize;
        if !self.backing.is_empty() {
            return Err(UNSPEC);
        }
        if !(1..=16_384).contains(&count) || req.len() < 32 + 16 * count {
            return Err(INVALID_PARAMETER);
        }
        let mut backing = Vec::with_capacity(count);
        let mut logical_end: usize = 0;
        let mut ram_start = ram_size;
        let mut ram_end: usize = 0;
        for entry in req[32..32 + 16 * count].chunks_exact(16) {
            let address = usize::try_from(double_word(entry, 0)?).map_err(|_| INVALID_PARAMETER)?;
            let length = word(entry, 8)? as usize;
            let end = address
                .checked_add(length)
                .filter(|n| *n <= ram_size)
                .ok_or(INVALID_PARAMETER)?;
            if length == 0 || address < dma_start {
                return Err(INVALID_PARAMETER);
            }
            logical_end = logical_end.checked_add(length).ok_or(INVALID_PARAMETER)?;
            ram_start = ram_start.min(address);
            ram_end = ram_end.max(end);
            backing.push(Segment {
                address,
                end: logical_end,
            });
        }
        self.backing = backing;
        self.ram_start = ram_start;
        self.ram_end = ram_end;
        Ok(())
    }

    pub fn detach(&mut self) -> Reply<()> {
        if self.backing.is_empty() {
            return Err(UNSPEC);
        }
        self.backing = Vec::new();
        self.ram_end = 0;
        Ok(())
    }

    pub fn transfer(&mut self, r: Rect, offset: u64, ram: &[u8], dma_start: usize) -> Reply<()> {
        let backing_size = self.backing.last().ok_or(UNSPEC)?.end;
        if !r.fits(self.width, self.height)
            || self.ram_end > ram.len()
            || self.ram_start < dma_start
        {
            return Err(INVALID_PARAMETER);
        }
        let stride = self.width as usize * 4;
        let offset = usize::try_from(offset).map_err(|_| INVALID_PARAMETER)?;
        let row_bytes = r.width as usize * 4;
        let extent = (r.height - 1) as usize * stride + row_bytes;
        offset
            .checked_add(extent)
            .filter(|end| *end <= backing_size)
            .ok_or(INVALID_PARAMETER)?;

        // The wire offset already addresses the first source pixel of r.
        // Flatten full-width updates into a single contiguous transfer.
        let (rows, bytes) = if r.width == self.width {
            (1, extent)
        } else {
            (r.height, row_bytes)
        };
        let mut index = self.backing.partition_point(|entry| entry.end <= offset);
        for row in 0..rows {
            let mut source = offset + row as usize * stride;
            let dest = pixel_offset(r.x, r.y + row, self.width);
            let pixels = &mut self.pixels[dest..dest + bytes];
            let mut copied = 0;
            while copied < bytes {
                while self.backing[index].end <= source {
                    index += 1;
                }
                let entry = &self.backing[index];
                let start = if index == 0 {
                    0
                } else {
                    self.backing[index - 1].end
                };
                let address = entry.address + (source - start);
                let take = (entry.end - source).min(bytes - copied);
                pixels[copied..copied + take].copy_from_slice(&ram[address..address + take]);
                source += take;
                copied += take;
            }
            normalize(self.format, pixels);
        }
        Ok(())
    }
}

fn normalize(format: u32, pixels: &mut [u8]) {
    // The usual scanout uses B8G8R8X8. Its unused octet is ignored on
    // display but must become opaque if the resource is used as a cursor.
    match format {
        1 | 2 => (),
        3 | 4 => pixels.chunks_exact_mut(4).for_each(|p| p.reverse()),
        67 | 134 => pixels.chunks_exact_mut(4).for_each(|p| p.swap(0, 2)),
        68 | 121 => pixels.chunks_exact_mut(4).for_each(|p| p.rotate_left(1)),
        _ => unreachable!(),
    }
}

impl Resource {
    pub fn cursor_image(&self) -> Vec<u8> {
        let mut image = self.pixels.clone();
        if !self.has_alpha() {
            for alpha in image.iter_mut().skip(3).step_by(4) {
                *alpha = 255;
            }
        }
        image
    }
}
