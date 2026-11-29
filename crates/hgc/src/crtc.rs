const MASKS: [u8; 16] = [
    0xff, 0xff, 0xff, 0x0f, 0x7f, 0x1f, 0x7f, 0x7f, 0x03, 0x1f, 0x7f, 0x1f, 0x3f, 0xff, 0x3f, 0xff,
];
const ADDRESS_MASK: usize = 0x3fff;

#[derive(Default)]
pub(crate) struct Crtc {
    pub index: u8,
    reg: [u8; 16],
    light_pen: usize,
    start: usize,
    // The GB101 manual gives a 9/16 µs text period and a 1 µs graphics period.
    phase: usize,
    pub fields: u64,
}

pub(crate) struct Beam {
    pub address: usize,
    pub dot: usize,
    pub raster: usize,
    pub displayed: bool,
    pub hsync: bool,
    pub vsync: bool,
}

impl Crtc {
    pub fn read(&self) -> u8 {
        match self.index {
            14 | 15 => self.reg[usize::from(self.index)],
            16 => (self.light_pen >> 8) as u8,
            17 => self.light_pen as u8,
            _ => 0,
        }
    }

    pub fn write(&mut self, value: u8, video: bool) {
        let i = usize::from(self.index);
        if let Some(mask) = MASKS.get(i) {
            self.reg[i] = value & mask;
            if !video && matches!(i, 12 | 13) {
                self.start = self.address_register(12);
            }
        }
    }

    pub fn tick(&mut self, microseconds: u64, dots: usize) {
        if microseconds == 0 {
            return;
        }
        let period = self.line_dots(dots) * self.total_lines();
        let elapsed = (self.phase % period) as u128 + u128::from(microseconds) * 16;
        let crossed = elapsed / period as u128;
        self.phase = (elapsed % period as u128) as usize;
        self.fields = self.fields.wrapping_add(crossed as u64);
        if crossed != 0 {
            self.start = self.address_register(12);
        }
    }

    pub fn capture_light_pen(&mut self, dots: usize) {
        self.light_pen = self.beam(dots).address;
    }

    pub fn beam(&self, dots: usize) -> Beam {
        let line_dots = self.line_dots(dots);
        let period = line_dots * self.total_lines();
        let phase = self.phase % period;
        let line = phase / line_dots;
        let column = phase % line_dots / dots;
        let row = line / self.field_rasters();
        let raster = line % self.field_rasters();
        let hsync_start = usize::from(self.reg[2]);
        let hsync = hsync_start <= usize::from(self.reg[0])
            && in_pulse(
                column,
                hsync_start,
                usize::from(self.reg[3]),
                line_dots / dots,
            );
        let vsync_row = usize::from(self.reg[7]);
        let interlace_offset = if self.reg[8] & 1 != 0 && self.fields & 1 != 0 {
            line_dots / 2
        } else {
            0
        };
        let vsync_start = vsync_row * self.field_rasters() * line_dots + interlace_offset;
        let vsync = vsync_row <= usize::from(self.reg[4])
            && in_pulse(phase, vsync_start, 16 * line_dots, period);
        Beam {
            address: self.address(row, column),
            dot: phase % dots,
            raster: if self.reg[8] == 3 {
                raster * 2 + (self.fields & 1) as usize
            } else {
                raster
            },
            displayed: row < self.displayed_rows()
                && column < self.displayed_columns()
                && !hsync
                && !vsync,
            hsync,
            vsync,
        }
    }

    pub fn displayed_columns(&self) -> usize {
        usize::from(self.reg[1]).min(usize::from(self.reg[0]) + 1)
    }

    pub fn displayed_rows(&self) -> usize {
        usize::from(self.reg[6]).min(usize::from(self.reg[4]) + 1)
    }

    pub fn rasters(&self) -> usize {
        usize::from(self.reg[9]) + 1
    }

    pub fn address(&self, row: usize, column: usize) -> usize {
        (self.start + row * self.displayed_columns() + column) & ADDRESS_MASK
    }

    pub fn cursor(&self, address: usize, raster: usize) -> bool {
        let shape_start = usize::from(self.reg[10] & 31);
        let shape_end = usize::from(self.reg[11]);
        let shape = if shape_start <= shape_end {
            (shape_start..=shape_end).contains(&raster)
        } else {
            raster >= shape_start || raster <= shape_end
        };
        let visible = match self.reg[10] >> 5 {
            0 => true,
            1 => false,
            2 => self.fields & 16 == 0,
            _ => self.fields & 32 == 0,
        };
        visible && shape && address == self.address_register(14)
    }

    fn address_register(&self, high: usize) -> usize {
        usize::from(u16::from_be_bytes([self.reg[high], self.reg[high + 1]]))
    }

    fn line_dots(&self, dots: usize) -> usize {
        (usize::from(self.reg[0]) + 1) * dots
    }

    fn field_rasters(&self) -> usize {
        if self.reg[8] == 3 {
            self.rasters().div_ceil(2)
        } else {
            self.rasters()
        }
    }

    fn total_lines(&self) -> usize {
        (usize::from(self.reg[4]) + 1) * self.field_rasters() + usize::from(self.reg[5])
    }
}

fn in_pulse(pos: usize, start: usize, width: usize, period: usize) -> bool {
    (pos + period - start % period) % period < width
}
