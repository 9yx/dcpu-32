//! Local font identifiers and raster strike selection in a presentation space.
use crate::{font::ImageFont, Gpi, GpiError, GpiResult};

#[derive(Default, PartialEq, Eq)]
pub struct FontAttrs<'a> {
    pub face: &'a [u8],
    pub match_id: u32,
    pub selection: u16,
    pub registry: u16,
    pub code_page: u16,
    pub height: i32,
    pub width: i32,
    pub font_type: u16,
    pub font_use: u16,
}

impl<'a> FontAttrs<'a> {
    pub(super) fn write(&self, out: &mut [u8]) {
        out.fill(0);
        out[..2].copy_from_slice(&58u16.to_le_bytes());
        out[2..4].copy_from_slice(&self.selection.to_le_bytes());
        out[8..8 + self.face.len()].copy_from_slice(self.face);
        out[40..42].copy_from_slice(&self.registry.to_le_bytes());
        out[42..44].copy_from_slice(&self.code_page.to_le_bytes());
        out[44..48].copy_from_slice(&self.height.to_le_bytes());
        out[48..52].copy_from_slice(&self.width.to_le_bytes());
        out[52..54].copy_from_slice(&self.font_type.to_le_bytes());
        out[56..58].copy_from_slice(&self.font_use.to_le_bytes());
    }

    /// The OS/2 1.1 FATTRS layout is packed on a two-byte boundary.
    pub fn parse(bytes: &'a [u8]) -> GpiResult<Self> {
        let b = bytes.get(..58).ok_or(GpiError::INVALID_PARAMETER)?;
        let word = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let long = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        if word(0) != 58 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let name = &b[8..40];
        Ok(Self {
            face: &name[..name.iter().position(|v| *v == 0).unwrap_or(32)],
            match_id: long(4),
            selection: word(2),
            registry: word(40),
            code_page: word(42),
            height: long(44) as i32,
            width: long(48) as i32,
            font_type: word(52),
            font_use: word(56),
        })
    }
}

#[derive(Clone, Copy, Default)]
pub struct FontCatalog<'a> {
    pub public: &'a [ImageFont<'a>],
    pub private: &'a [ImageFont<'a>],
}

#[derive(Clone, Copy)]
pub(crate) struct Binding {
    pub(crate) code_page: u16,
    index: usize,
    pub(crate) name: [u8; 8],
}

pub(crate) enum SetBinding<'a> {
    Font { binding: Binding, _module: Option<crate::font::FontModuleRef> },
    Bitmap(&'a crate::bitmap::Bitmap<'a>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SetId {
    pub id: u8,
    pub kind: u16,
    pub name: [u8; 8],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum FontMatch {
    Substitute = 1,
    Exact = 2,
}

impl<'a> FontCatalog<'a> {
    fn all(self) -> impl Iterator<Item = &'a ImageFont<'a>> {
        self.public.iter().chain(self.private)
    }
    fn font(self, index: usize) -> Option<&'a ImageFont<'a>> {
        if index < self.public.len() {
            self.public.get(index)
        } else {
            self.private.get(index - self.public.len())
        }
    }

    /// Return (written, remaining). lMatch is unique across both lists, even
    /// when separate modules use the same NE resource numbers.
    pub fn query_fonts(
        self,
        options: u16,
        face: Option<&[u8]>,
        stride: usize,
        out: &mut [u8],
    ) -> GpiResult<(usize, usize)> {
        if options == 0
            || options & !3 != 0
            || stride > 208
            || (!out.is_empty() && (stride == 0 || out.len() % stride != 0))
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let mut records = out.chunks_exact_mut(stride.max(1));
        let (mut written, mut remaining) = (0, 0);
        for (i, font) in self.all().enumerate() {
            let source = if i < self.public.len() { 1 } else { 2 };
            if options & source == 0 || face.is_some_and(|f| !font.face().eq_ignore_ascii_case(f)) {
                continue;
            }
            if let Some(record) = records.next() {
                font.query_font_metrics(record)?;
                stamp_id(i, record)?;
                written += 1;
            } else {
                remaining += 1;
            }
        }
        Ok((written, remaining))
    }
}

fn stamp_id(index: usize, out: &mut [u8]) -> GpiResult<()> {
    if let Some(field) = out.get_mut(204..) {
        let id = u32::try_from(index + 1).map_err(|_| GpiError::CAPACITY)?;
        field.copy_from_slice(&id.to_le_bytes()[..field.len()]);
    }
    Ok(())
}

impl<'a> Gpi<'a> {
    pub fn set_font_catalog(&mut self, catalog: FontCatalog<'a>) -> GpiResult<()> {
        if self
            .set_ids
            .iter()
            .any(|entry| matches!(entry, Some(SetBinding::Font { .. })))
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.fonts = catalog;
        Ok(())
    }

    pub fn query_fonts(
        &self,
        options: u16,
        face: Option<&[u8]>,
        stride: usize,
        out: &mut [u8],
    ) -> GpiResult<(usize, usize)> {
        self.fonts.query_fonts(options, face, stride, out)
    }

    pub fn load_private_fonts(&mut self, fonts: &'a [ImageFont<'a>]) -> GpiResult<()> {
        if fonts.is_empty() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if !self.fonts.private.is_empty() && !core::ptr::eq(self.fonts.private, fonts) {
            return Err(GpiError::CAPACITY);
        }
        self.fonts.private = fonts;
        Ok(())
    }

    pub fn unload_private_fonts(&mut self, fonts: &[ImageFont<'_>]) -> GpiResult<()> {
        if fonts.is_empty() || !core::ptr::eq(self.fonts.private, fonts) {
            return Err(GpiError::INVALID_HANDLE);
        }
        if self
            .set_ids
            .iter()
            .flatten()
            .any(|entry| matches!(entry, SetBinding::Font { binding, .. } if binding.index >= self.fonts.public.len()))
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.fonts.private = &[];
        Ok(())
    }

    pub fn create_log_font(
        &mut self,
        id: u8,
        name: Option<[u8; 8]>,
        attrs: &FontAttrs<'_>,
    ) -> GpiResult<FontMatch> {
        if !(1..=254).contains(&id) || self.set_ids[usize::from(id - 1)].is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let (binding, matched) = self.resolve_log_font(name, attrs, self.query_cp())?;
        let set = self.retain_font_binding(binding)?;
        if let Some(recorder) = self.surface.recorder.as_mut() {
            let font = self.fonts.font(binding.index).ok_or(GpiError::INVALID_HANDLE)?;
            let attrs = font.metafile_attributes(binding.code_page);
            recorder.create_font(id, binding.name, attrs)?;
        }
        self.set_ids[usize::from(id - 1)] = Some(set);
        Ok(matched)
    }

    pub(crate) fn resolve_log_font(
        &self, name: Option<[u8; 8]>, attrs: &FontAttrs<'_>, default_page: u16,
    ) -> GpiResult<(Binding, FontMatch)> {
        if attrs.code_page != 0 && !crate::codepage::supported(attrs.code_page)
            || attrs.height < 0 || attrs.width < 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let (index, matched) = if attrs.match_id != 0 {
            let i = (attrs.match_id - 1) as usize;
            self.fonts.font(i).ok_or(GpiError::INVALID_HANDLE)?;
            (i, FontMatch::Exact)
        } else if *attrs
            == (FontAttrs {
                code_page: attrs.code_page,
                ..FontAttrs::default()
            })
        {
            self.fonts.font(0).ok_or(GpiError::INVALID_HANDLE)?;
            (0, FontMatch::Exact)
        } else {
            let page = if attrs.code_page == 0 {
                default_page
            } else {
                attrs.code_page
            };
            let (i, score) = self
                .fonts
                .all()
                .enumerate()
                .map(|(i, f)| (i, f.match_score(attrs, page)))
                .min_by_key(|(_, s)| *s)
                .ok_or(GpiError::INVALID_HANDLE)?;
            (
                i,
                if score == (false, 0, false, 0, 0) {
                    FontMatch::Exact
                } else {
                    FontMatch::Substitute
                },
            )
        };
        Ok((Binding {
            code_page: attrs.code_page,
            index,
            name: name.unwrap_or_default(),
        }, matched))
    }

    pub(crate) fn retain_font_binding(&self, binding: Binding) -> GpiResult<SetBinding<'a>> {
        let font = self.fonts.font(binding.index).ok_or(GpiError::INVALID_HANDLE)?;
        let module = font.retain_public_module()?;
        Ok(SetBinding::Font { binding, _module: module })
    }

    pub(crate) fn binding(&self, id: u8) -> GpiResult<Binding> {
        match self.set_binding(id)? {
            SetBinding::Font { binding, .. } => Ok(*binding),
            _ => Err(GpiError::INVALID_HANDLE),
        }
    }

    pub(crate) fn set_binding(&self, id: u8) -> GpiResult<&SetBinding<'a>> {
        id.checked_sub(1)
            .and_then(|i| self.set_ids.get(usize::from(i)))
            .and_then(Option::as_ref)
            .ok_or(GpiError::INVALID_HANDLE)
    }

    pub fn set_char_set(&mut self, id: u8) -> GpiResult<()> {
        self.apply_char_set(id, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_char_set(&mut self, id: u8, preserve: bool) -> GpiResult<()> {
        self.apply_character_attributes(core::iter::once(crate::SavedAttribute::CharacterSet(id)), preserve)
    }

    pub(super) fn metafile_font(&self, id: u8) -> GpiResult<Option<crate::metafile::FontMapping<'a>>> {
        if id == 0 {
            return Ok(None);
        }
        let binding = self.binding(id)?;
        let font = self.fonts.font(binding.index).ok_or(GpiError::INVALID_HANDLE)?;
        Ok(Some((id, binding.name, font.metafile_attributes(binding.code_page))))
    }

    pub(super) fn metafile_fonts<'b>(
        fonts: FontCatalog<'a>, bindings: &'b [Option<SetBinding<'a>>],
    ) -> impl Iterator<Item = crate::metafile::FontMapping<'a>> + Clone + 'b
    where
        'a: 'b,
    {
        bindings.iter().enumerate().filter_map(move |(index, binding)| {
            let Some(SetBinding::Font { binding, .. }) = binding else { return None; };
            let font = fonts.font(binding.index)?;
            Some(((index + 1) as u8, binding.name, font.metafile_attributes(binding.code_page)))
        })
    }
    pub fn char_set(&self) -> u8 {
        self.state.char_set
    }

    pub fn set_marker_set(&mut self, id: u8) -> GpiResult<()> {
        self.apply_marker_set(id, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_marker_set(&mut self, id: u8, preserve: bool) -> GpiResult<()> {
        if id != 0 {
            self.binding(id)?;
        }
        if preserve {
            self.push_attribute(crate::SavedAttribute::MarkerSet(self.state.marker_set))?;
        }
        self.state.marker_set = id;
        Ok(())
    }

    pub fn marker_set(&self) -> u8 {
        self.state.marker_set
    }
    pub fn set_bitmap_id(
        &mut self,
        id: u8,
        bitmap: &'a crate::bitmap::Bitmap<'a>,
    ) -> GpiResult<()> {
        if !(1..=254).contains(&id) || self.set_ids[usize::from(id - 1)].is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.set_ids[usize::from(id - 1)] = Some(SetBinding::Bitmap(bitmap));
        Ok(())
    }

    pub fn query_bitmap_handle(&self, id: u8) -> GpiResult<&'a crate::bitmap::Bitmap<'a>> {
        match self.set_binding(id)? {
            SetBinding::Bitmap(bitmap) => Ok(bitmap),
            _ => Err(GpiError::INVALID_HANDLE),
        }
    }

    pub(super) fn bitmap_for_wire_handle(&self, handle: u32) -> Option<&'a crate::bitmap::Bitmap<'a>> {
        self.set_ids.iter().flatten().find_map(|binding| match *binding {
            SetBinding::Bitmap(bitmap) if core::ptr::from_ref(bitmap).addr() == handle as usize => Some(bitmap),
            _ => None,
        })
    }

    pub fn set_pattern_set(&mut self, id: u8) -> GpiResult<()> {
        self.apply_pattern_set(id, self.attr_mode() == crate::AM_PRESERVE)
    }

    pub(super) fn apply_pattern_set(&mut self, id: u8, preserve: bool) -> GpiResult<()> {
        self.validate_pattern_set(id)?;
        if preserve {
            self.push_attribute(crate::SavedAttribute::PatternSet(self.state.pattern_set))?;
        }
        self.state.pattern_set = id;
        Ok(())
    }

    fn validate_pattern_set(&self, id: u8) -> GpiResult<()> {
        if id != 0 {
            if let SetBinding::Font { binding, .. } = self.set_binding(id)? {
                let font = self.fonts.font(binding.index).ok_or(GpiError::INVALID_HANDLE)?;
                if font.is_outline() {
                    return Err(GpiError::UNSUPPORTED);
                }
            }
        }
        Ok(())
    }

    pub fn pattern_set(&self) -> u8 {
        self.state.pattern_set
    }

    pub(crate) fn set_glyph(&self, id: u8, symbol: u8) -> GpiResult<crate::font::Glyph<'a>> {
        let (font, glyph) = self.font_set_glyph(id, symbol)?;
        if font.is_outline() {
            return Err(GpiError::UNSUPPORTED);
        }
        Ok(glyph)
    }

    pub(super) fn font_set_glyph(
        &self, id: u8, symbol: u8,
    ) -> GpiResult<(&'a ImageFont<'a>, crate::font::Glyph<'a>)> {
        let binding = self.binding(id)?;
        let font = self
            .fonts
            .font(binding.index)
            .ok_or(GpiError::INVALID_HANDLE)?;
        let page = if binding.code_page == 0 {
            self.query_cp()
        } else {
            binding.code_page
        };
        Ok((font, font.encoded_glyph(page, symbol)))
    }

    pub(crate) fn text_code_page(&self) -> u16 {
        match self.binding(self.char_set()) {
            Ok(binding) if binding.code_page != 0 => binding.code_page,
            _ => self.query_cp(),
        }
    }

    pub fn current_width_table(&self, first: u16, widths: &mut [i32]) -> GpiResult<()> {
        if first > 255 || widths.len() > 256 - usize::from(first) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let font = self.current_font()?;
        let page = self.text_code_page();
        let scale = if font.is_outline() {
            // GRE truncates the character-box ratio to 16.16 before measuring each glyph.
            Some(i64::from(self.char_box()?.x / font.horizontal_em()))
        } else {
            None
        };
        for (i, w) in widths.iter_mut().enumerate() {
            let advance = font.encoded_glyph(page, (usize::from(first) + i) as u8).advance;
            *w = match scale {
                Some(scale) => {
                    let width = i64::from(advance) * scale;
                    ((width + width.signum() * (1 << 15)) / (1 << 16)) as i32
                }
                None => advance,
            };
        }
        Ok(())
    }
    fn current_font_index(&self) -> GpiResult<usize> {
        if self.char_set() == 0 {
            Ok(0)
        } else {
            Ok(self.binding(self.char_set())?.index)
        }
    }
    pub fn current_font(&self) -> GpiResult<&'a ImageFont<'a>> {
        self.fonts
            .font(self.current_font_index()?)
            .ok_or(GpiError::INVALID_HANDLE)
    }
    pub fn current_font_metrics(&self, out: &mut [u8]) -> GpiResult<()> {
        self.current_font()?.query_font_metrics(out)?;
        stamp_id(self.current_font_index()?, out)
    }
    pub fn number_set_ids(&self) -> usize {
        self.set_ids.iter().flatten().count()
    }
    pub fn query_set_ids(&self, out: &mut [SetId]) -> GpiResult<()> {
        if out.len() > self.number_set_ids() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let ids = self.set_ids.iter().enumerate().filter_map(|(i, b)| {
            b.as_ref().map(|b| {
                let (kind, name) = match b {
                    SetBinding::Font { binding, .. } => (6, binding.name),
                    SetBinding::Bitmap(_) => (7, [0; 8]),
                };
                SetId {
                    id: (i + 1) as u8,
                    kind,
                    name,
                }
            })
        });
        for (slot, id) in out.iter_mut().zip(ids) {
            *slot = id;
        }
        Ok(())
    }
    pub fn delete_set_id(&mut self, id: i32) -> GpiResult<()> {
        let selected = |lcid: u8| lcid != 0 && (id == -1 || i32::from(lcid) == id);
        if selected(self.char_set())
            || selected(self.marker_set())
            || selected(self.pattern_set())
            || self.attr_stack[..self.attr_depth].iter().any(|entry| {
                matches!(*entry, crate::SavedAttribute::CharacterSet(set)
                    | crate::SavedAttribute::MarkerSet(set) | crate::SavedAttribute::PatternSet(set) if selected(set))
            })
            || self.saves[..self.depth]
                .iter()
                .flatten()
                .any(|s| selected(s.char_set) || selected(s.marker_set) || selected(s.pattern_set))
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if id == -1 {
            if let Some(recorder) = self.surface.recorder.as_mut() {
                recorder.delete_font(id)?;
            }
            self.set_ids.fill_with(|| None);
        } else {
            let id = u8::try_from(id).map_err(|_| GpiError::INVALID_HANDLE)?;
            let font = matches!(self.set_binding(id)?, SetBinding::Font { .. });
            if let Some(recorder) = self.surface.recorder.as_mut().filter(|_| font) {
                recorder.delete_font(i32::from(id))?;
            }
            self.set_ids[usize::from(id - 1)] = None;
        }
        Ok(())
    }
}
