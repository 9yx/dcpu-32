//! Logical colour tables and their mapping onto an indexed device palette.
use crate::{Gpi, GpiError, GpiResult, Point, Rgb};

pub(crate) const STANDARD: [u32; 16] = [
    0x000000, 0x0000ff, 0xff0000, 0xff00ff, 0x00ff00, 0x00ffff, 0xffff00, 0xffffff, 0x808080,
    0x000080, 0x800000, 0x800080, 0x008000, 0x008080, 0x804000, 0xc0c0c0,
];

pub fn standard_rgb(index: usize) -> Option<u32> {
    STANDARD.get(index).copied()
}

pub(crate) const DEFAULT_LOADED: [u32; 8] = [0xffff, 0, 0, 0, 0, 0, 0, 0];

// Desktop system RGB defaults queried from OS/2 4.99, in order -10 through -26.
pub const SYSTEM_COLORS: [u32; 17] = [
    0x007f00, 0x0000ff, 0xffffff, 0xffffff, 0xdfdfdf, 0xffff3f, 0xffffff,
    0x000000, 0x000000, 0x000000, 0xffffff, 0xffffff, 0xdfdfdf, 0x7fbfff,
    0xbfbfbf, 0xdfdfdf, 0x00007f,
];

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ColorFormat {
    Default = 0,
    Indexed = 1,
    Consecutive = 2,
    Rgb = 3,
}

pub const RESET: u32 = 1;
pub const REALIZABLE: u32 = 2;
pub const PURE_COLOR: u32 = 4;
pub const REALIZED: u32 = 1;
pub const INDEX: u32 = 2;
pub const QLCT_RGB: i32 = -2;

fn options(value: u32, allowed: u32) -> GpiResult<()> {
    if value & !allowed != 0 {
        Err(GpiError::INVALID_PARAMETER)
    } else {
        Ok(())
    }
}

fn rgb(value: i32) -> GpiResult<Rgb> {
    if !(0..=0xffffff).contains(&value) {
        return Err(GpiError::INVALID_COLOR);
    }
    Ok(Rgb::from_u32(value as u32))
}

pub(crate) fn validate_table(
    flags: u32, format: ColorFormat, start: i32, mut table: impl ExactSizeIterator<Item = i32>,
) -> GpiResult<()> {
    options(flags, RESET | REALIZABLE | PURE_COLOR)?;
    let len = table.len();
    if len == 0 && flags & RESET == 0 && matches!(format, ColorFormat::Indexed | ColorFormat::Consecutive) {
        return Err(GpiError::INVALID_PARAMETER);
    }
    match format {
        ColorFormat::Indexed => {
            if len % 2 != 0 {
                return Err(GpiError::INVALID_PARAMETER);
            }
            while let Some(index) = table.next() {
                u8::try_from(index).map_err(|_| GpiError::INVALID_COLOR)?;
                rgb(table.next().ok_or(GpiError::INVALID_PARAMETER)?)?;
            }
        }
        ColorFormat::Consecutive => {
            if len != 0 && (u8::try_from(start).is_err() || len > 256 - start as usize) {
                return Err(GpiError::INVALID_COLOR);
            }
            for value in table {
                rgb(value)?;
            }
        }
        _ if len != 0 => return Err(GpiError::INVALID_PARAMETER),
        _ => (),
    }
    Ok(())
}

impl Gpi<'_> {
    fn color_loaded(&self, index: usize) -> bool {
        self.state.loaded_colors[index / 32] & (1 << (index % 32)) != 0
    }

    pub fn create_log_color_table(
        &mut self,
        flags: u32,
        format: ColorFormat,
        start: i32,
        table: &[i32],
    ) -> GpiResult<()> {
        self.apply_log_color_table(flags, format, start, table.iter().copied())
    }

    pub(crate) fn apply_log_color_table(
        &mut self, flags: u32, format: ColorFormat, start: i32,
        mut table: impl ExactSizeIterator<Item = i32> + Clone,
    ) -> GpiResult<()> {
        validate_table(flags, format, start, table.clone())?;
        if let Some(recorder) = self.surface.metafile_recorder() {
            recorder.color_table(flags, format, start, table.clone())?;
        }
        if flags & RESET != 0 || format == ColorFormat::Default {
            self.state.loaded_colors = DEFAULT_LOADED;
            self.state.palette = self.surface.default_logical_palette();
        }
        if format == ColorFormat::Indexed {
            while let Some(index) = table.next() {
                let value = table.next().ok_or(GpiError::INVALID_PARAMETER)?;
                self.set_logical_color(index as u8, Rgb::from_u32(value as u32))?;
            }
        } else if format == ColorFormat::Consecutive {
            for (i, value) in table.enumerate() {
                self.set_logical_color((start as usize + i) as u8, Rgb::from_u32(value as u32))?;
            }
        }
        if (self.state.color_format == ColorFormat::Rgb) != (format == ColorFormat::Rgb) {
            self.reset_paint_colors();
        }
        self.state.realizable = flags & REALIZABLE != 0 && format != ColorFormat::Rgb;
        self.state.color_format = if format == ColorFormat::Consecutive {
            ColorFormat::Indexed
        } else {
            format
        };
        Ok(())
    }

    pub fn realize_color_table(&mut self) -> GpiResult<()> {
        crate::pmgre::gre_entry3(self, 0, crate::pmgre::REALIZE_COLOR_TABLE).map(|_| ())
    }

    pub fn unrealize_color_table(&mut self) -> GpiResult<()> {
        crate::pmgre::gre_entry3(self, 0, crate::pmgre::UNREALIZE_COLOR_TABLE).map(|_| ())
    }

    // Give application-defined colours first choice of registers. Preserve each
    // requested index when possible, and use spare registers for sparse indexes.
    fn projected_palette(&self, out: &mut [Rgb]) {
        out.copy_from_slice(self.surface.colors);
        let mut occupied = [false; 256];
        for custom in [true, false] {
            for (index, entry) in self.state.palette.iter().enumerate() {
                if !self.color_loaded(index)
                    || (STANDARD.get(index).copied() != Some(entry.rgb.to_u32())) != custom
                {
                    continue;
                }
                let slot = out.iter().position(|&c| c == entry.rgb)
                    .or_else(|| (index < out.len() && !occupied[index]).then_some(index))
                    .or_else(|| occupied[..out.len()].iter().rposition(|used| !used));
                if let Some(slot) = slot {
                    out[slot] = entry.rgb;
                    occupied[slot] = true;
                }
            }
        }
    }

    fn query_palette<'b>(&'b self, flags: u32, scratch: &'b mut [Rgb; 256]) -> &'b [Rgb] {
        if flags & REALIZED != 0 && self.surface.programmable.is_some() && self.state.realizable {
            let out = &mut scratch[..self.surface.colors.len()];
            self.projected_palette(out);
            out
        } else {
            self.device_palette()
        }
    }

    pub(super) fn refresh_color_matches(&mut self) {
        for entry in &mut self.state.palette {
            entry.nearest = self.surface.nearest(entry.rgb);
        }
    }

    pub(super) fn apply_color_table(&mut self, realize: bool) -> GpiResult<()> {
        if self.path.capturing() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.surface.programmable.is_none() {
            return Err(GpiError::UNSUPPORTED);
        }
        if realize {
            if !self.state.realizable {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let mut colors = [Rgb::BLACK; 256];
            let colors = &mut colors[..self.surface.colors.len()];
            self.projected_palette(colors);
            self.surface.programmable.as_deref_mut().unwrap().copy_from_slice(colors);
        } else {
            if !self.surface.realized {
                return Err(GpiError::INVALID_PARAMETER);
            }
            self.surface.programmable.as_deref_mut().unwrap().copy_from_slice(self.surface.colors);
        }
        self.surface.realized = realize;
        self.refresh_color_matches();
        Ok(())
    }

    fn color_high(&self) -> i32 {
        if self.state.color_format == ColorFormat::Rgb {
            return 0xffffff;
        }
        (0..256).rev().find(|&i| self.color_loaded(i)).unwrap_or(0) as i32
    }

    pub fn query_color_data(&self, out: &mut [i32]) -> GpiResult<()> {
        let data = [self.state.color_format as i32, 0, self.color_high()];
        out.copy_from_slice(data.get(..out.len()).ok_or(GpiError::INVALID_PARAMETER)?);
        Ok(())
    }

    pub fn query_nearest_color(&self, flags: u32, value: i32) -> GpiResult<Rgb> {
        options(flags, REALIZED)?;
        let mut scratch = [Rgb::BLACK; 256];
        let palette = self.query_palette(flags, &mut scratch);
        Ok(palette[usize::from(dcpu32_pmgre::nearest_index(palette, rgb(value)?))])
    }

    pub(super) fn index_for_color(&self, physical: Rgb) -> i32 {
        self.index_in_palette(physical, None)
    }

    fn index_in_palette(&self, physical: Rgb, preview: Option<&[Rgb]>) -> i32 {
        if self.state.color_format == ColorFormat::Rgb {
            return physical.to_u32() as i32;
        }
        self.state
            .palette
            .iter()
            .enumerate()
            .filter(|(i, _)| self.color_loaded(*i))
            .min_by_key(|(_, entry)| {
                (
                    physical.distance(preview.map_or(entry.nearest, |p| p[usize::from(dcpu32_pmgre::nearest_index(p, entry.rgb))])),
                    physical.distance(entry.rgb),
                )
            })
            .map_or(0, |(i, _)| i as i32)
    }

    /// Return the logical index (or an RGB value in direct mode) at a visible world point.
    pub fn query_pel(&self, point: Point) -> GpiResult<i32> {
        crate::pmgre::query_pel(self, point)
    }

    pub fn query_color_index(&self, flags: u32, value: i32) -> GpiResult<i32> {
        options(flags, REALIZED)?;
        let mut scratch = [Rgb::BLACK; 256];
        let palette = self.query_palette(flags, &mut scratch);
        let physical = palette[usize::from(dcpu32_pmgre::nearest_index(palette, rgb(value)?))];
        Ok(self.index_in_palette(physical, (flags & REALIZED != 0).then_some(palette)))

    }

    pub fn query_rgb_color(&self, flags: u32, index: i32) -> GpiResult<Rgb> {
        options(flags, REALIZED)?;
        if index == -3
            || (self.state.color_format != ColorFormat::Rgb
                && index >= 0
                && (index > 255 || !self.color_loaded(index as usize)))
        {
            return Err(GpiError::INVALID_COLOR);
        }
        if flags == 0 || !self.state.realizable || self.surface.programmable.is_none() {
            return self.resolve(index);
        }
        let requested = match index {
            -5 | -1 => Rgb::BLACK,
            -4 | -2 => Rgb::WHITE,
            -26..=-10 => Rgb::from_u32(self.system_colors[(-10 - index) as usize]),
            0..=255 => self.state.palette[index as usize].rgb,
            _ => return Err(GpiError::INVALID_COLOR),
        };
        self.query_nearest_color(flags, requested.to_u32() as i32)
    }

    pub fn query_real_colors(&self, flags: u32, start: usize, out: &mut [i32]) -> GpiResult<usize> {
        options(flags, REALIZED | INDEX)?;
        let pairs = flags & INDEX != 0;
        let width = if pairs { 2 } else { 1 };
        if out.len() % width != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let mut n = 0;
        let mut scratch = [Rgb::BLACK; 256];
        let palette = self.query_palette(flags, &mut scratch);
        for (&c, slot) in palette
            .iter()
            .skip(start)
            .zip(out.chunks_exact_mut(width))
        {
            if pairs {
                slot[0] = self.index_in_palette(c, (flags & REALIZED != 0).then_some(palette));
            }
            slot[width - 1] = c.to_u32() as i32;
            n += width;
        }
        Ok(n)
    }

    pub fn query_log_color_table(&self, flags: u32, start: i32, out: &mut [i32]) -> GpiResult<i32> {
        options(flags, INDEX)?;
        let pairs = flags & INDEX != 0;
        if start < 0 || (pairs && out.len() % 2 != 0) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let direct = self.state.color_format == ColorFormat::Rgb;
        if direct && pairs {
            return Ok(QLCT_RGB);
        }
        let mut n = 0;
        for index in start..=self.color_high() {
            if n == out.len() {
                break;
            }
            let value = if direct {
                index
            } else if self.color_loaded(index as usize) {
                self.state.palette[index as usize].rgb.to_u32() as i32
            } else if pairs {
                continue;
            } else {
                -1
            };
            if pairs {
                out[n] = index;
                n += 1;
            }
            out[n] = value;
            n += 1;
        }
        Ok(n as i32)
    }
}
