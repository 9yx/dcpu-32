//! Packed OS/2 1.1 line and character attributes.
use crate::{Gpi, GpiError, GpiResult, LineStyle, MixMode, Point, SavedAttribute};
use crate::pmgre::{
    CHAR_ANGLE_MASK as CHAR_ANGLE, CHAR_BOX_MASK as CHAR_BOX, CHAR_DIRECTION_MASK as CHAR_DIRECTION,
    CHAR_MODE_MASK as CHAR_MODE, CHAR_SET_MASK as CHAR_SET, CHAR_SHEAR_MASK as CHAR_SHEAR,
};

const WIDTH: u32 = 0x10;
const GEOM: u32 = 0x20;
const TYPE: u32 = 0x40;
const END: u32 = 0x80;
const JOIN: u32 = 0x100;
const SUPPORTED: u32 = WIDTH | GEOM | TYPE | END | JOIN;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineAttribute {
    CosmeticWidth(i32),
    GeometricWidth(i32),
    End(i32),
    Join(i32),
}

impl LineAttribute {
    pub(crate) fn validate(self) -> GpiResult<()> {
        let valid = match self {
            Self::CosmeticWidth(width) | Self::GeometricWidth(width) => width >= 0,
            Self::End(value) | Self::Join(value) => (0..=3).contains(&value),
        };
        if valid { Ok(()) } else { Err(GpiError::INVALID_PARAMETER) }
    }

    pub(crate) fn validate_retained(self) -> GpiResult<()> {
        self.validate()?;
        if let Self::CosmeticWidth(width) = self {
            if width & 0xff != 0 || width >> 8 > i32::from(u16::MAX) {
                return Err(GpiError::INVALID_PARAMETER);
            }
        }
        Ok(())
    }
}

const UPRIGHT: Point = Point::new(0, 1);
pub const CM_DEFAULT: i32 = 0;
pub const CM_MODE1: i32 = 1;
pub const CM_MODE2: i32 = 2;
pub const CM_MODE3: i32 = 3;

pub const CHDIRN_DEFAULT: i32 = 0;
pub const CHDIRN_LEFTRIGHT: i32 = 1;
pub const CHDIRN_TOPBOTTOM: i32 = 2;
pub const CHDIRN_RIGHTLEFT: i32 = 3;
pub const CHDIRN_BOTTOMTOP: i32 = 4;

#[derive(Clone, Copy, Default)]
pub(super) struct CharPaint {
    pub(super) foreground: Option<i32>,
    pub(super) background: Option<i32>,
    pub(super) mix: Option<MixMode>,
    pub(super) back_mix: Option<MixMode>,
}

impl Gpi<'_> {
    pub fn set_line_attribute(&mut self, attr: LineAttribute) -> GpiResult<()> {
        self.apply_line_attribute(attr, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_line_attribute(&mut self, attr: LineAttribute, preserve: bool) -> GpiResult<()> {
        use crate::{path::{LineEnd, LineJoin}, SavedAttribute};
        attr.validate()?;
        if preserve && self.attr_depth >= self.attr_stack.len() {
            return Err(GpiError::STACK_OVERFLOW);
        }
        if let Some(recorder) = self.record_graphics()? {
            recorder.line_attribute(attr, preserve)?;
        }
        if preserve {
            self.push_attribute(match attr {
                LineAttribute::CosmeticWidth(_) => SavedAttribute::CosmeticWidth(self.state.cosmetic_width),
                LineAttribute::GeometricWidth(_) => SavedAttribute::GeometricWidth(self.state.geometric_width),
                LineAttribute::End(_) => SavedAttribute::LineEnd(self.state.line_end),
                LineAttribute::Join(_) => SavedAttribute::LineJoin(self.state.line_join),
            })?;
        }
        match attr {
            LineAttribute::CosmeticWidth(width) => self.state.cosmetic_width = if width == 0 { 1 << 16 } else { width },
            LineAttribute::GeometricWidth(width) => self.state.geometric_width = width,
            LineAttribute::End(value) => self.state.line_end = match value {
                1 => LineEnd::Flat,
                2 => LineEnd::Square,
                _ => LineEnd::Round,
            },
            LineAttribute::Join(value) => self.state.line_join = match value {
                2 => LineJoin::Round,
                3 => LineJoin::Mitre,
                _ => LineJoin::Bevel,
            },
        }
        Ok(())
    }

    pub(super) fn character_paint(&self) -> (i32, i32, MixMode, MixMode) {
        let paint = self.state.char_paint;
        let (mix, back_mix) = if self.dynamic_mix {
            (self.mix(), self.back_mix())
        } else {
            (paint.mix.unwrap_or(self.mix()), paint.back_mix.unwrap_or(self.back_mix()))
        };
        (
            paint.foreground.unwrap_or(self.foreground()),
            paint.background.unwrap_or(self.background()),
            mix,
            back_mix,
        )
    }

    /// Width and height in signed 16.16 world units.
    pub fn set_char_box(&mut self, width: i32, height: i32) -> GpiResult<()> {
        self.apply_char_box(Some(Point::new(width, height)), self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_char_box(&mut self, size: Option<Point>, preserve: bool) -> GpiResult<()> {
        self.apply_character_attributes(core::iter::once(SavedAttribute::CharacterBox(size)), preserve)
    }

    pub fn char_box(&self) -> GpiResult<Point> {
        if let Some(size) = self.state.char_box {
            return Ok(size);
        }
        let size = self.default_cell_extent(crate::transform::Space::Page)?;
        let fixed = |v: i32| v.checked_mul(1 << 16).ok_or(GpiError::INVALID_PARAMETER);
        Ok(Point::new(fixed(size.x)?, fixed(size.y)?))
    }

    pub fn set_char_shear(&mut self, shear: Point) -> GpiResult<()> {
        self.apply_char_shear(shear, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn resolve_char_shear(shear: Point) -> GpiResult<Point> {
        match shear {
            Point { x: 0, y: 0 } => Ok(UPRIGHT),
            Point { y: 0, .. } => Err(GpiError::INVALID_PARAMETER),
            value => Ok(value),
        }
    }

    pub(super) fn apply_char_shear(&mut self, shear: Point, preserve: bool) -> GpiResult<()> {
        let shear = Self::resolve_char_shear(shear)?;
        self.apply_character_attributes(core::iter::once(SavedAttribute::CharacterShear(shear)), preserve)
    }

    pub fn char_shear(&self) -> Point {
        self.state.char_shear
    }

    pub fn set_char_angle(&mut self, angle: Point) -> GpiResult<()> {
        self.apply_char_angle(angle, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_char_angle(&mut self, angle: Point, preserve: bool) -> GpiResult<()> {
        self.apply_character_attributes(core::iter::once(SavedAttribute::CharacterAngle(angle)), preserve)
    }

    pub fn char_angle(&self) -> Point {
        self.state.char_angle
    }

    pub fn set_char_mode(&mut self, mode: i32) -> GpiResult<()> {
        let mut bundle = [0; 16];
        let defaults = if (CM_MODE1..=CM_MODE3).contains(&mode) {
            bundle[14..16].copy_from_slice(&(mode as u16).to_le_bytes());
            0
        } else {
            CHAR_MODE
        };
        crate::pmgre::gre_entry7(self, 2, defaults, CHAR_MODE, &bundle, 0, 0x4218).map(|_| ())
    }

    pub fn char_mode(&self) -> i32 {
        i32::from(self.state.char_mode)
    }

    pub(super) fn apply_char_mode(&mut self, mode: u16, preserve: bool) -> GpiResult<()> {
        self.apply_character_attributes(core::iter::once(SavedAttribute::CharacterMode(mode)), preserve)
    }

    pub(super) fn apply_char_direction(&mut self, direction: u8, preserve: bool) -> GpiResult<()> {
        self.apply_character_attributes(core::iter::once(SavedAttribute::CharacterDirection(direction)), preserve)
    }

    pub(super) fn apply_character_attributes(
        &mut self, attributes: impl Iterator<Item = SavedAttribute> + Clone, preserve: bool,
    ) -> GpiResult<()> {
        let count = attributes.clone().count();
        if count == 0 {
            return Ok(());
        }
        if preserve && self.attr_depth + count > crate::ATTRIBUTE_DEPTH {
            return Err(GpiError::STACK_OVERFLOW);
        }
        let mut selected = None;
        for attribute in attributes.clone() {
            match attribute {
                SavedAttribute::CharacterColor(Some(index), _) => { self.resolve(index)?; }
                SavedAttribute::CharacterSet(id) => {
                    if id != 0 {
                        self.binding(id)?;
                    }
                    selected = Some(id);
                }
                _ => (),
            }
        }
        if self.surface.metafile_recorder().is_some() {
            let fonts = if let Some(id) = selected {
                [if preserve { self.metafile_font(self.char_set())? } else { None }, self.metafile_font(id)?]
            } else {
                [None, None]
            };
            if let Some(recorder) = self.record_graphics()? {
                recorder.character_attributes(attributes.clone(), preserve, fonts)?;
            }
        }
        for attribute in attributes {
            let previous = match attribute {
                SavedAttribute::CharacterBox(size) => SavedAttribute::CharacterBox(core::mem::replace(&mut self.state.char_box, size)),
                SavedAttribute::CharacterAngle(angle) => {
                    let angle = if angle == Point::default() { Point::new(1, 0) } else { angle };
                    SavedAttribute::CharacterAngle(core::mem::replace(&mut self.state.char_angle, angle))
                }
                SavedAttribute::CharacterShear(shear) => SavedAttribute::CharacterShear(core::mem::replace(&mut self.state.char_shear, shear)),
                SavedAttribute::CharacterMode(mode) => {
                    let mode = if (1..=3).contains(&mode) { mode } else { CM_MODE1 as u16 };
                    SavedAttribute::CharacterMode(core::mem::replace(&mut self.state.char_mode, mode))
                }
                SavedAttribute::CharacterDirection(direction) => {
                    SavedAttribute::CharacterDirection(core::mem::replace(&mut self.state.char_direction, direction))
                }
                SavedAttribute::CharacterSet(id) => {
                    SavedAttribute::CharacterSet(core::mem::replace(&mut self.state.char_set, id))
                }
                SavedAttribute::CharacterColor(index, background) => {
                    SavedAttribute::CharacterColor(self.replace_character_color(index, background), background)
                }
                SavedAttribute::CharacterMix(mode, background) => {
                    SavedAttribute::CharacterMix(self.replace_character_mix(mode, background), background)
                }
                _ => unreachable!(),
            };
            if preserve {
                self.push_attribute(previous)?;
            }
        }
        Ok(())
    }

    pub(super) fn replace_character_color(&mut self, value: Option<i32>, background: bool) -> Option<i32> {
        let paint = &mut self.state.char_paint;
        core::mem::replace(if background { &mut paint.background } else { &mut paint.foreground }, value)
    }

    pub(super) fn replace_character_mix(&mut self, value: Option<MixMode>, background: bool) -> Option<MixMode> {
        let paint = &mut self.state.char_paint;
        core::mem::replace(if background { &mut paint.back_mix } else { &mut paint.mix }, value)
    }

    pub(super) fn character_back_mix(index: u16) -> GpiResult<MixMode> {
        Ok(match index {
            0 | 5 => MixMode::Leave,
            1 => MixMode::Or,
            2 => MixMode::Overwrite,
            4 => MixMode::Xor,
            _ => return Err(GpiError::INVALID_MIX),
        })
    }

    pub fn set_char_direction(&mut self, direction: i32) -> GpiResult<()> {
        let value = u16::try_from(direction).map_err(|_| GpiError::INVALID_PARAMETER)?;
        let mut bundle = [0; 42];
        bundle[40..].copy_from_slice(&value.to_le_bytes());
        crate::pmgre::gre_entry7(self, 2, 0, CHAR_DIRECTION, &bundle, 0, 0x4218).map(|_| ())
    }

    pub fn char_direction(&self) -> i32 {
        i32::from(self.state.char_direction)
    }

    pub fn set_line_join(&mut self, value: i32) -> GpiResult<()> {
        let mut bundle = [0; 26];
        let value = u16::try_from(value).map_err(|_| GpiError::INVALID_PARAMETER)?;
        bundle[24..26].copy_from_slice(&value.to_le_bytes());
        let defaults = if value == 0 { JOIN } else { 0 };
        crate::pmgre::gre_entry7(self, 1, defaults, JOIN, &bundle, 0, 0x4218).map(|_| ())
    }

    pub fn line_join(&self) -> i32 {
        self.state.line_join as i32
    }

    pub fn set_attrs(
        &mut self,
        primitive: u32,
        mask: u32,
        defaults: u32,
        bundle: &[u8],
    ) -> GpiResult<()> {
        let word = |offset: usize| -> GpiResult<u16> {
            let b = bundle
                .get(offset..offset + 2)
                .ok_or(GpiError::INVALID_PARAMETER)?;
            Ok(u16::from_le_bytes([b[0], b[1]]))
        };
        let long = |offset: usize| -> GpiResult<i32> {
            let bytes = bundle
                .get(offset..offset + 4)
                .ok_or(GpiError::INVALID_PARAMETER)?;
            Ok(i32::from_le_bytes(bytes.try_into().unwrap()))
        };
        if primitive == 2 {
            if mask & !(0xf | CHAR_SET | CHAR_MODE | CHAR_BOX | CHAR_ANGLE | CHAR_SHEAR | CHAR_DIRECTION) != 0 {
                return Err(GpiError::UNSUPPORTED);
            }
            let supplied = mask & !defaults;
            let direction = if supplied & CHAR_DIRECTION != 0 {
                let direction = i32::from(word(40)?);
                if !(CHDIRN_DEFAULT..=CHDIRN_BOTTOMTOP).contains(&direction) {
                    return Err(GpiError::INVALID_PARAMETER);
                }
                direction
            } else {
                CHDIRN_DEFAULT
            };
            let cell = if supplied & CHAR_BOX != 0 {
                Some(Point::new(long(16)?, long(20)?))
            } else {
                None
            };
            let shear = if supplied & CHAR_SHEAR != 0 {
                Self::resolve_char_shear(Point::new(long(32)?, long(36)?))?
            } else {
                UPRIGHT
            };
            let angle = if supplied & CHAR_ANGLE != 0 {
                Point::new(long(24)?, long(28)?)
            } else {
                Point::new(1, 0)
            };
            let mode = if supplied & CHAR_MODE != 0 { word(14)? } else { 0 };
            let mut paint = self.state.char_paint;
            for (bit, field, fallback, offset) in [
                (1, &mut paint.foreground, -3, 0),
                (2, &mut paint.background, 0, 4),
            ] {
                if mask & bit != 0 {
                    let mut value = if supplied & bit == 0 {
                        fallback
                    } else {
                        long(offset)?
                    };
                    if bit == 2 && value == -3 {
                        value = fallback;
                    }
                    self.resolve(value)?;
                    *field = Some(value);
                }
            }
            if mask & 4 != 0 {
                let mode = if supplied & 4 == 0 { 2 } else { word(8)? };
                paint.mix = Some(MixMode::from_index(mode).ok_or(GpiError::INVALID_MIX)?);
            }
            if mask & 8 != 0 {
                paint.back_mix = Some(Self::character_back_mix(if supplied & 8 == 0 { 5 } else { word(10)? })?);
            }
            let id = if supplied & CHAR_SET != 0 {
                let id = u8::try_from(word(12)?).map_err(|_| GpiError::INVALID_PARAMETER)?;
                if id != 0 {
                    self.binding(id)?;
                }
                id
            } else {
                0
            };
            let preserve = self.attr_mode() == crate::AM_PRESERVE;
            // Pop restores the first selected field in the bundle first.
            self.apply_character_attributes([
                (mask & CHAR_DIRECTION != 0).then_some(SavedAttribute::CharacterDirection(direction as u8)),
                (mask & CHAR_SHEAR != 0).then_some(SavedAttribute::CharacterShear(shear)),
                (mask & CHAR_ANGLE != 0).then_some(SavedAttribute::CharacterAngle(angle)),
                (mask & CHAR_BOX != 0).then_some(SavedAttribute::CharacterBox(cell)),
                (mask & CHAR_MODE != 0).then_some(SavedAttribute::CharacterMode(mode)),
                (mask & CHAR_SET != 0).then_some(SavedAttribute::CharacterSet(id)),
                (mask & 8 != 0).then_some(SavedAttribute::CharacterMix(paint.back_mix, true)),
                (mask & 4 != 0).then_some(SavedAttribute::CharacterMix(paint.mix, false)),
                (mask & 2 != 0).then_some(SavedAttribute::CharacterColor(paint.background, true)),
                (mask & 1 != 0).then_some(SavedAttribute::CharacterColor(paint.foreground, false)),
            ].into_iter().flatten(), preserve)?;
            return Ok(());
        }
        if primitive != 1 || mask & !SUPPORTED != 0 {
            return Err(GpiError::UNSUPPORTED);
        }
        let supplied = mask & !defaults;
        let width = if supplied & WIDTH != 0 { long(12)? } else { 0 };
        let geom = if supplied & GEOM != 0 { long(16)? } else { 1 };
        let style = if supplied & TYPE != 0 { word(20)? } else { 7 };
        let end = if supplied & END != 0 {
            i32::from(word(22)?)
        } else {
            0
        };
        let join = if supplied & JOIN == 0 { 0 } else { i32::from(word(24)?) };
        if (supplied & WIDTH != 0 && width == 0)
            || (supplied & END != 0 && end == 0)
            || (supplied & JOIN != 0 && join == 0)
            || !(1..=9).contains(&style)
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if width < 0 || geom < 0 || !(0..=3).contains(&end) || !(0..=3).contains(&join) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.attr_mode() == crate::AM_PRESERVE && self.attr_depth + mask.count_ones() as usize > crate::ATTRIBUTE_DEPTH {
            return Err(GpiError::STACK_OVERFLOW);
        }
        // GpiPop restores the first field in the line bundle first.
        if mask & JOIN != 0 {
            self.set_line_attribute(LineAttribute::Join(join))?;
        }
        if mask & END != 0 {
            self.set_line_end(end)?;
        }
        if mask & TYPE != 0 {
            self.set_line_style(LineStyle::from_os2(i32::from(style)))?;
        }
        if mask & GEOM != 0 {
            self.set_line_width_geom(geom)?;
        }
        if mask & WIDTH != 0 {
            self.set_line_width(width)?;
        }
        Ok(())
    }

    pub fn query_attrs(&self, primitive: u32, mask: u32, bundle: &mut [u8]) -> GpiResult<u32> {
        if primitive == 2 {
            if mask & !(0xf | CHAR_SET | CHAR_MODE | CHAR_BOX | CHAR_ANGLE | CHAR_SHEAR | CHAR_DIRECTION) != 0 {
                return Err(GpiError::UNSUPPORTED);
            }
            let needed = if mask & CHAR_DIRECTION != 0 {
                42
            } else if mask & CHAR_SHEAR != 0 {
                40
            } else if mask & CHAR_ANGLE != 0 {
                32
            } else if mask & CHAR_BOX != 0 {
                24
            } else if mask & CHAR_MODE != 0 {
                16
            } else if mask & CHAR_SET != 0 {
                14
            } else if mask & 8 != 0 {
                12
            } else if mask & 4 != 0 {
                10
            } else if mask & 2 != 0 {
                8
            } else if mask & 1 != 0 {
                4
            } else {
                0
            };
            if bundle.len() < needed {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if mask & CHAR_BOX != 0 {
                let size = self.char_box()?;
                bundle[16..20].copy_from_slice(&size.x.to_le_bytes());
                bundle[20..24].copy_from_slice(&size.y.to_le_bytes());
            }
            if mask & CHAR_SET != 0 {
                bundle[12..14].copy_from_slice(&u16::from(self.char_set()).to_le_bytes());
            }
            if mask & CHAR_SHEAR != 0 {
                bundle[32..36].copy_from_slice(&self.char_shear().x.to_le_bytes());
                bundle[36..40].copy_from_slice(&self.char_shear().y.to_le_bytes());
            }
            if mask & CHAR_ANGLE != 0 {
                bundle[24..28].copy_from_slice(&self.char_angle().x.to_le_bytes());
                bundle[28..32].copy_from_slice(&self.char_angle().y.to_le_bytes());
            }
            if mask & CHAR_MODE != 0 {
                bundle[14..16].copy_from_slice(&self.state.char_mode.to_le_bytes());
            }
            if mask & CHAR_DIRECTION != 0 {
                let direction = self.char_direction().max(CHDIRN_LEFTRIGHT) as u16;
                bundle[40..42].copy_from_slice(&direction.to_le_bytes());
            }
            let (fg, bg, mix, back_mix) = self.character_paint();
            if mask & 1 != 0 {
                bundle[..4].copy_from_slice(&fg.to_le_bytes());
            }
            if mask & 2 != 0 {
                bundle[4..8].copy_from_slice(&bg.to_le_bytes());
            }
            if mask & 4 != 0 {
                bundle[8..10].copy_from_slice(&(mix as u16).to_le_bytes());
            }
            if mask & 8 != 0 {
                bundle[10..12].copy_from_slice(&(back_mix as u16).to_le_bytes());
            }
            let mut defaults = 0;
            for (bit, is_default) in [
                (1, fg == -3),
                (2, matches!(bg, -3 | 0)),
                (4, mix == MixMode::Overwrite),
                (8, back_mix == MixMode::Leave),
                (CHAR_SET, self.char_set() == 0),
                (CHAR_BOX, self.state.char_box.is_none()),
                (CHAR_MODE, self.char_mode() == CM_MODE1),
                (CHAR_SHEAR, self.char_shear() == UPRIGHT),
                (CHAR_ANGLE, self.char_angle() == Point::new(1, 0)),
                (CHAR_DIRECTION, self.char_direction() == CHDIRN_DEFAULT),
            ] {
                if is_default {
                    defaults |= bit;
                }
            }
            return Ok(defaults);
        }
        if primitive != 1 || mask & !SUPPORTED != 0 {
            return Err(GpiError::UNSUPPORTED);
        }
        let needed = if mask & JOIN != 0 {
            26
        } else if mask & END != 0 {
            24
        } else if mask & TYPE != 0 {
            22
        } else if mask & GEOM != 0 {
            20
        } else if mask & WIDTH != 0 {
            16
        } else {
            0
        };
        if bundle.len() < needed {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if mask & TYPE != 0 {
            let code = self.line_style().os2_code().ok_or(GpiError::UNSUPPORTED)?;
            bundle[20..22].copy_from_slice(&code.to_le_bytes());
        }
        if mask & WIDTH != 0 {
            bundle[12..16].copy_from_slice(&self.line_width().to_le_bytes());
        }
        if mask & GEOM != 0 {
            bundle[16..20].copy_from_slice(&self.line_width_geom().to_le_bytes());
        }
        if mask & END != 0 {
            bundle[22..24].copy_from_slice(&(self.line_end() as u16).to_le_bytes());
        }
        if mask & JOIN != 0 {
            bundle[24..26].copy_from_slice(&(self.line_join() as u16).to_le_bytes());
        }
        let mut defaults = 0;
        for (bit, matches) in [
            (1, self.foreground() == -3),
            (4, self.mix() == MixMode::Overwrite),
            (WIDTH, self.line_width() == 1 << 16),
            (GEOM, self.line_width_geom() == 1),
            (TYPE, self.line_style() == LineStyle::Solid),
            (END, self.line_end() == 3),
            (JOIN, self.state.line_join == crate::path::LineJoin::Bevel),
        ] {
            if matches {
                defaults |= bit;
            }
        }
        Ok(defaults)
    }
}
