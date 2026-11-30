use crate::context::{Brush, MAX_OBJECTS};
use crate::font::catalog::Realization;
use crate::font::LogFont;
use crate::{
    BrushHandle, BrushStyle, ColorRef, DcHandle, Error, FontHandle, Gdi, LogBrush, Object,
    PenHandle,
};

const PATTERN_PIXELS: usize = 8 * 8;
pub(super) const PATTERN_BYTES: usize = PATTERN_PIXELS * 4;

#[derive(Clone, Copy)]
pub(crate) enum PatternData<'a> {
    Pixels(&'a [u32; PATTERN_PIXELS]),
    Bytes(&'a [u8; PATTERN_BYTES]),
}

impl PatternData<'_> {
    pub(super) fn decode(bytes: &[u8]) -> Result<PatternData<'_>, Error> {
        let pixels: &[u8; PATTERN_BYTES] =
            bytes.try_into().map_err(|_| Error::InvalidParameter)?;
        if pixels.iter().skip(3).step_by(4).any(|&byte| byte != 0) {
            return Err(Error::InvalidParameter);
        }
        Ok(PatternData::Bytes(pixels))
    }

    pub(super) fn write(self, output: &mut [u8]) {
        match self {
            Self::Pixels(pixels) => {
                for (bytes, &pixel) in output.chunks_exact_mut(4).zip(pixels) {
                    bytes.copy_from_slice(&ColorRef::from_raw(pixel).raw().to_le_bytes());
                }
            }
            Self::Bytes(bytes) => output.copy_from_slice(bytes),
        }
    }

    pub(super) fn realize(
        self,
        gdi: &mut Gdi<'_>,
        monochrome: bool,
    ) -> Result<BrushHandle, Error> {
        let pixels = match self {
            Self::Pixels(pixels) => *pixels,
            Self::Bytes(bytes) => {
                let mut pixels = [0; PATTERN_PIXELS];
                for (pixel, bytes) in pixels.iter_mut().zip(bytes.chunks_exact(4)) {
                    *pixel = u32::from_le_bytes(bytes.try_into().unwrap());
                }
                pixels
            }
        };
        let logical = LogBrush {
            style: BrushStyle::Pattern,
            color: ColorRef::BLACK,
            hatch: 0,
        };
        gdi.add_brush(
            logical,
            Brush::Pattern {
                pixels,
                monochrome,
                alignment: Brush::UNREALIZED,
            },
        )
    }
}

pub(super) fn decode_log_brush(style: u32, color: u32, hatch: u32) -> Result<LogBrush, Error> {
    Ok(LogBrush {
        style: match style {
            0 => BrushStyle::Solid,
            1 => BrushStyle::Hollow,
            2 if hatch < 6 => BrushStyle::Hatched,
            _ => return Err(Error::InvalidParameter),
        },
        color: super::native::decode_color(color)?,
        hatch,
    })
}

#[derive(Clone, Copy)]
pub(crate) struct RecordedBrush<'a> {
    key: u32,
    definition: BrushDefinition<'a>,
}

#[derive(Clone, Copy)]
enum BrushDefinition<'a> {
    Logical(LogBrush),
    Pattern(bool, PatternData<'a>),
}

impl<'a> RecordedBrush<'a> {
    pub(crate) fn snapshot(key: BrushHandle, log: LogBrush, paint: &'a Brush) -> Self {
        let definition = match paint {
            Brush::Pattern {
                monochrome, pixels, ..
            } => BrushDefinition::Pattern(*monochrome, PatternData::Pixels(pixels)),
            _ => BrushDefinition::Logical(log),
        };
        Self {
            key: key.raw(),
            definition,
        }
    }

    pub(crate) fn selection(self) -> super::Command<'a> {
        match self.definition {
            BrushDefinition::Logical(log) => super::Command::SelectBrush(self.key, log),
            BrushDefinition::Pattern(mono, pattern) => {
                super::Command::SelectPattern(self.key, mono, pattern)
            }
        }
    }

    pub(super) fn words(self) -> [u32; 4] {
        match self.definition {
            BrushDefinition::Logical(log) => {
                [self.key, log.style as u32, log.color.raw(), log.hatch]
            }
            BrushDefinition::Pattern(mono, _) => {
                [self.key, BrushStyle::Pattern as u32, u32::from(mono), 0]
            }
        }
    }

    pub(super) fn pattern(self) -> Option<PatternData<'a>> {
        match self.definition {
            BrushDefinition::Logical(_) => None,
            BrushDefinition::Pattern(_, data) => Some(data),
        }
    }

    pub(super) fn decode(bytes: &'a [u8]) -> Result<(Self, &'a [u8]), Error> {
        let (header, trailing) = bytes.split_at_checked(16).ok_or(Error::InvalidParameter)?;
        let mut fields = [0; 4];
        for (field, bytes) in fields.iter_mut().zip(header.chunks_exact(4)) {
            *field = super::native::read_word(bytes)?;
        }
        let [key, style, color, hatch] = fields;
        let (definition, trailing) = if style == BrushStyle::Pattern as u32 {
            if color > 1 || hatch != 0 {
                return Err(Error::InvalidParameter);
            }
            let (pixels, region) = trailing
                .split_at_checked(PATTERN_BYTES)
                .ok_or(Error::InvalidParameter)?;
            (
                BrushDefinition::Pattern(color == 1, PatternData::decode(pixels)?),
                region,
            )
        } else {
            (
                BrushDefinition::Logical(decode_log_brush(style, color, hatch)?),
                trailing,
            )
        };
        Ok((Self { key, definition }, trailing))
    }

    pub(super) fn resolve(
        self,
        objects: &mut ReplayObjects,
        gdi: &mut Gdi<'_>,
    ) -> Result<BrushHandle, Error> {
        let object = objects.resolve(gdi, self.key, Kind::Brush, |gdi| {
            match self.definition {
                BrushDefinition::Logical(log) => gdi.create_brush_indirect(log),
                BrushDefinition::Pattern(mono, data) => data.realize(gdi, mono),
            }
            .map(Object::Brush)
        })?;
        match object {
            Object::Brush(brush) => Ok(brush),
            _ => Err(Error::InvalidParameter),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Kind {
    Pen,
    Brush,
    Font,
}

pub(super) struct ReplayObjects {
    original_pen: PenHandle,
    original_brush: BrushHandle,
    original_font: Option<FontHandle>,
    original_font_selection: Option<Realization>,
    bindings: [Option<(u32, Object)>; 3 * MAX_OBJECTS],
}

impl ReplayObjects {
    pub(super) fn new(gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<Self, Error> {
        let state = gdi.state_mut(dc)?;
        Ok(Self {
            original_pen: state.pen,
            original_brush: state.brush,
            original_font: state.font,
            original_font_selection: state.font_selection,
            bindings: [None; 3 * MAX_OBJECTS],
        })
    }

    pub(super) fn select_font(
        &mut self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        key: u32,
        font: &LogFont,
    ) -> Result<(), Error> {
        self.select(gdi, dc, key, Kind::Font, |gdi| {
            gdi.create_font_indirect(font).map(Object::Font)
        })
    }

    /// A key belongs to this metafile only. Re-selection uses the realized
    /// object, so a hatched or pattern brush keeps its first device alignment.
    pub(super) fn select(
        &mut self,
        gdi: &mut Gdi<'_>,
        dc: DcHandle,
        key: u32,
        kind: Kind,
        create: impl FnOnce(&mut Gdi<'_>) -> Result<Object, Error>,
    ) -> Result<(), Error> {
        let object = self.resolve(gdi, key, kind, create)?;
        gdi.select_object(dc, object).map(|_| ())
    }

    pub(super) fn resolve(
        &mut self,
        gdi: &mut Gdi<'_>,
        key: u32,
        kind: Kind,
        create: impl FnOnce(&mut Gdi<'_>) -> Result<Object, Error>,
    ) -> Result<Object, Error> {
        if let Some((_, object)) = self
            .bindings
            .iter()
            .flatten()
            .find(|&&(recorded, _)| recorded == key)
        {
            if !matches!(
                (kind, object),
                (Kind::Pen, Object::Pen(_))
                    | (Kind::Brush, Object::Brush(_))
                    | (Kind::Font, Object::Font(_))
            ) {
                return Err(Error::InvalidParameter);
            }
            Ok(*object)
        } else {
            let slot = self
                .bindings
                .iter_mut()
                .find(|entry| entry.is_none())
                .ok_or(Error::Capacity)?;
            let object = create(gdi)?;
            *slot = Some((key, object));
            Ok(object)
        }
    }

    /// The caller unwinds metafile-owned saved states before releasing objects.
    pub(super) fn finish(self, gdi: &mut Gdi<'_>, dc: DcHandle) -> Result<(), Error> {
        let state = gdi.state_mut(dc)?;
        state.pen = self.original_pen;
        state.brush = self.original_brush;
        state.font = self.original_font;
        state.font_selection = self.original_font_selection;
        let mut result = Ok(());
        for (_, object) in self.bindings.into_iter().flatten() {
            result = result.and(gdi.delete_object(object));
        }
        result
    }
}
