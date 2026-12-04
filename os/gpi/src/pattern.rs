//! OS/2 area shading patterns. The reference point is in world coordinates
//! while each row of the native device pattern repeats in device pels.
use crate::{
    bitmap::Bitmap, font::Glyph, logical_font::SetBinding, Gpi, GpiResult, MixMode, Point, Rgb,
};

pub(crate) struct FillPattern<'a> {
    origin: Point,
    source: Source<'a>,
}

enum Source<'a> {
    Builtin(u8),
    Glyph(Glyph<'a>),
    Bitmap(&'a Bitmap<'a>),
}

impl FillPattern<'_> {
    pub(crate) fn sample(&self, p: Point, ink: Rgb) -> Option<Rgb> {
        let x = i64::from(p.x) - i64::from(self.origin.x);
        let y = i64::from(p.y) - i64::from(self.origin.y);
        let symbol = match &self.source {
            Source::Bitmap(bitmap) => return bitmap.tile(x, y, ink),
            Source::Glyph(g) => {
                return (g.width != 0
                    && g.height != 0
                    && g.pixel(
                        x.rem_euclid(i64::from(g.width)) as u16,
                        g.height - 1 - y.rem_euclid(i64::from(g.height)) as u16,
                    ))
                .then_some(ink)
            }
            Source::Builtin(symbol) => *symbol,
        };
        let lit = match symbol {
            1..=8 => {
                // Ordered 4x4 halftone screen, from 15/16 to 1/16 coverage.
                const RANK: [u8; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
                RANK[((y & 3) * 4 + (x & 3)) as usize] < 17 - 2 * symbol
            }
            9 => x & 3 == 0,
            10 => y & 3 == 0,
            11 => (2 * x - y).rem_euclid(8) < 2,
            12 => (x - 2 * y).rem_euclid(8) < 2,
            13 => (2 * x + y).rem_euclid(8) < 2,
            14 => (x + 2 * y).rem_euclid(8) < 2,
            15 | 64 => false,
            17 => (x + y) & 1 == 0,
            _ => true,
        };
        lit.then_some(ink)
    }
}

impl<'a> Gpi<'a> {
    pub fn set_pattern(&mut self, symbol: u8) -> GpiResult<()> {
        self.apply_pattern(symbol, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_pattern(&mut self, symbol: u8, preserve: bool) -> GpiResult<()> {
        if preserve {
            self.push_attribute(crate::SavedAttribute::Pattern(self.pattern()))?;
        }
        self.state.pattern = if self.pattern_set() == 0 && symbol > 17 && symbol != 64 {
            0
        } else {
            symbol
        };
        Ok(())
    }

    pub fn pattern(&self) -> u8 {
        self.state.pattern
    }
    pub fn set_pattern_ref_point(&mut self, p: Point) -> GpiResult<()> {
        self.apply_pattern_ref_point(p, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_pattern_ref_point(&mut self, p: Point, preserve: bool) -> GpiResult<()> {
        if preserve {
            self.push_attribute(crate::SavedAttribute::PatternReference(self.pattern_ref_point()))?;
        }
        self.state.pattern_ref = p;
        Ok(())
    }
    pub fn pattern_ref_point(&self) -> Point {
        self.state.pattern_ref
    }

    pub fn set_back_mix(&mut self, index: u16) {
        if !self.dynamic_mix {
            self.replace_mix(Self::back_mix_mode(index), None, true);
        }
    }

    pub(super) fn back_mix_mode(index: u16) -> MixMode {
        match index {
            1 => MixMode::Or,
            2 => MixMode::Overwrite,
            4 => MixMode::Xor,
            _ => MixMode::Leave,
        }
    }

    pub fn back_mix(&self) -> MixMode {
        if self.dynamic_mix { MixMode::Leave } else { self.state.back_mix }
    }

    pub(crate) fn plot_background(&mut self, p: Point) {
        if self.back_mix() != MixMode::Leave {
            self.plot_mix(p, self.resolve(self.background()).unwrap(), self.back_mix());
        }
    }

    pub(crate) fn fill_pattern(&self) -> GpiResult<FillPattern<'a>> {
        let symbol = self.pattern();
        let source = if self.pattern_set() == 0 {
            Source::Builtin(symbol)
        } else {
            match self.set_binding(self.pattern_set())? {
                SetBinding::Bitmap(b) => Source::Bitmap(b),
                SetBinding::Font { .. } => Source::Glyph(self.set_glyph(self.pattern_set(), symbol)?),
            }
        };
        let constant = matches!(source, Source::Builtin(0 | 15 | 16 | 64));
        let origin = if constant {
            Point::default()
        } else {
            self.to_device(self.pattern_ref_point())?
        };
        Ok(FillPattern { source, origin })
    }
}
