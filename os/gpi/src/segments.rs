//! Retained segments for the OS/2 1.1 GPI presentation space.
//!
//! A segment is a bounded list of drawing elements. The store records
//! `move`, `line`, `pel`, colour, label, and deletion elements and can replay
//! them through a caller-supplied integration callback, so the core stays
//! independent of the raster surface and of the allocator.
//!
//! Element positions follow the OS/2 element pointer. Position `0` is the
//! segment header, so the first element sits at position `1`. The pointer
//! points to the last element when insert mode appends.

use crate::metafile::{CallOrder, CoordinateFormat, Metafile, Order, OrderPreview, PathOrder, WorldBltOrder, MAX_ORDER_DATA};
use crate::bitmap::Bitmap;
use crate::aperture::{PickFrame, SegmentPicks};
use crate::{
    transform::{MatrixLf, MatrixMode},
    GpiError, GpiResult, PickData, Point,
};

/// Maximum number of segments held by one presentation space.
pub const SEGMENT_CAPACITY: usize = 16;

/// Maximum number of elements held by one segment.
pub const ELEMENT_CAPACITY: usize = 256;

struct PickHits {
    tags: [i32; ELEMENT_CAPACITY],
    count: usize,
}

impl PickHits {
    fn record(&mut self, tag: i32) -> GpiResult<bool> {
        if tag == 0 || self.tags[..self.count].contains(&tag) {
            return Ok(false);
        }
        if self.count == self.tags.len() {
            return Err(GpiError::CAPACITY);
        }
        self.tags[self.count] = tag;
        self.count += 1;
        Ok(true)
    }
}

struct PickOutput<'a> {
    rows: core::slice::ChunksExactMut<'a, [i32; 2]>,
    path: [[i32; 2]; SEGMENT_CAPACITY],
    stack: [PickFrame; SEGMENT_CAPACITY],
    list: SegmentPicks,
    required: u16,
    total: usize,
}

impl PickOutput<'_> {
    fn record(&mut self, depth: usize, offset: u16) -> GpiResult<()> {
        self.total = self.total.checked_add(1).ok_or(GpiError::CAPACITY)?;
        let [segment, tag] = self.path[depth];
        self.list.record(PickData { segment, element: offset, tag, depth: depth as u16 }, &self.stack[..depth]);
        if let Some(row) = self.rows.next() {
            row.fill([0, 0]);
            for (dst, src) in row.iter_mut().zip(self.path[..=depth].iter().rev()) {
                *dst = *src;
            }
        }
        Ok(())
    }
}

/// Whether drawing calls are drawn, retained, or both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum DrawMode {
    /// Draw only. Elements are not stored.
    Draw = 1,
    /// Retain only. Elements are stored and not drawn.
    #[default]
    Retain = 2,
    /// Draw and retain.
    DrawAndRetain = 3,
}

impl DrawMode {
    pub const fn retains(self) -> bool {
        matches!(self, Self::Retain | Self::DrawAndRetain)
    }

    pub const fn draws(self) -> bool {
        matches!(self, Self::Draw | Self::DrawAndRetain)
    }

    /// GPI ordinal: `DM_DRAW`, `DM_RETAIN`, `DM_DRAWANDRETAIN`.
    pub const fn from_index(index: u16) -> Option<Self> {
        Some(match index {
            1 => Self::Draw,
            2 => Self::Retain,
            3 => Self::DrawAndRetain,
            _ => return None,
        })
    }
}

/// Where a new element goes relative to the element pointer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum EditMode {
    /// Insert after the element pointer and move the pointer onto the new
    /// element.
    #[default]
    Insert = 1,
    /// Replace the element at the pointer. The pointer stays put.
    Replace = 2,
}

#[derive(Clone, Copy)]
pub enum SegmentChange {
    Open(u32),
    Close,
    Delete(u32),
    DeleteRange(u32, u32),
    DrawingMode(DrawMode),
    EditMode(EditMode),
    RemoveDynamics(u32, u32),
}

#[derive(Clone, Copy)]
pub enum SegmentDraw {
    Chain,
    From(u32, u32),
    Single(u32),
    Dynamics,
}

pub struct SegmentData<'a> {
    pub bytes: &'a [u8],
}

/// A view over consecutive parts of the same retained segment byte stream.
/// Parts contain payload only, without the original allocator's link header.
pub struct SegmentWindow<'a> {
    parts: &'a [&'a [u8]],
    offset: u32,
    remaining: u32,
    kind: u16,
    flags: u16,
}

impl<'a> SegmentWindow<'a> {
    #[inline]
    pub fn open(parts: &'a [&'a [u8]], kind: u16, flags: u16) -> GpiResult<Self> {
        if parts.is_empty() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let mut remaining = 0u32;
        for part in parts {
            let size = u16::try_from(part.len()).map_err(|_| GpiError::CAPACITY)?;
            remaining = remaining.checked_add(u32::from(size)).ok_or(GpiError::CAPACITY)?;
        }
        Ok(Self { parts, offset: 0, remaining, kind, flags: flags & 1 })
    }

    pub fn kind(&self) -> u16 {
        self.kind
    }

    pub fn flags(&self) -> u16 {
        self.flags
    }

    pub fn current(&self) -> &[u8] {
        self.parts.first().copied().unwrap_or_default()
    }

    pub fn offset(&self) -> u32 {
        self.offset
    }

    pub fn remaining(&self) -> u32 {
        self.remaining
    }

    pub fn is_last(&self) -> bool {
        self.parts.len() == 1
    }

    #[inline]
    pub fn next_part(&mut self) -> bool {
        let Some((part, following)) = self.parts.split_first() else { return false; };
        if following.is_empty() {
            return false;
        }
        let size = part.len() as u32;
        self.offset += size;
        self.remaining -= size;
        self.parts = following;
        true
    }
}

#[derive(Clone, Copy)]
pub enum SegmentByteEdit<'a> {
    Insert(&'a [u8]),
    Delete(usize),
    Write(&'a [u8]),
}

pub struct SegmentByteStorage<'a> {
    pub bytes: Option<&'a mut [u8]>,
}

pub struct SegmentMoveData {
    pub source: i32,
    pub source_offset: i32,
    pub destination: i32,
    pub destination_offset: i32,
    pub count: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum SegmentErrorContext {
    Segment = 0,
    Element = 1,
    Data = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SegmentError {
    pub id: u32,
    pub context: SegmentErrorContext,
    pub position: usize,
}

#[derive(Clone, Copy)]
pub enum ElementEdit {
    SetPointer(i32),
    OffsetPointer(i32),
    Delete,
    DeleteRange(i32, i32),
    Label(u32),
    SeekLabel(u32),
    DeleteBetweenLabels(u32, u32),
    EndProlog,
    Noop,
}

impl EditMode {
    /// GPI ordinal: `SEGE_INSERT`, `SEGE_REPLACE`.
    pub const fn from_index(index: u16) -> Option<Self> {
        Some(match index {
            1 => Self::Insert,
            2 => Self::Replace,
            _ => return None,
        })
    }
}

/// OS/2 segment attribute selectors.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum SegmentAttr {
    Detectable = 1,
    Visible = 2,
    Chained = 6,
    Dynamic = 8,
    FastChain = 9,
    PropDetectable = 10,
    PropVisible = 11,
}

impl SegmentAttr {
    pub const fn from_index(index: i32) -> Option<Self> {
        Some(match index {
            1 => Self::Detectable,
            2 => Self::Visible,
            6 => Self::Chained,
            8 => Self::Dynamic,
            9 => Self::FastChain,
            10 => Self::PropDetectable,
            11 => Self::PropVisible,
            _ => return None,
        })
    }

    const fn mask(self) -> u16 {
        1 << (self as u8)
    }
}

const INITIAL_ATTRS: u16 = SegmentAttr::Visible.mask()
    | SegmentAttr::Chained.mask()
    | SegmentAttr::Dynamic.mask()
    | SegmentAttr::FastChain.mask()
    | SegmentAttr::PropVisible.mask()
    | SegmentAttr::PropDetectable.mask();

fn set_flag(bits: &mut u16, attr: SegmentAttr, on: bool) {
    if on {
        *bits |= attr.mask();
    } else {
        *bits &= !attr.mask();
    }
}

/// Identity of a bitmap kept alive by a retained segment.
#[derive(Clone, Copy)]
pub struct SegmentBitmap<'a>(&'a Bitmap<'a>);

impl core::fmt::Debug for SegmentBitmap<'_> {
    fn fmt(&self, out: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Pointer::fmt(&core::ptr::from_ref(self.0), out)
    }
}

impl PartialEq for SegmentBitmap<'_> {
    fn eq(&self, other: &Self) -> bool {
        core::ptr::eq(self.0, other.0)
    }
}

impl Eq for SegmentBitmap<'_> {}

/// One retained drawing element.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Element<'a> {
    Orders(&'a GraphicsElement<'a>),
    Group(ElementGroup<'a>),
    RawOrder(&'a [u8], CoordinateFormat),
    Comment(&'a [u8]),
    Move(Point),
    PushPosition(Point),
    Line(Point),
    Marker(Point),
    Box { diagonal: Point, axes: Point, style: crate::BoxStyle },
    WorldBlt(WorldBltOrder),
    WorldBltFromBitmap(WorldBltOrder, SegmentBitmap<'a>),
    PointOrders(&'a [u8]),
    PointArc([Point; 2]),
    ArcParams(crate::arc::ArcParams, bool),
    FullArc(crate::BoxStyle, i32),
    Pel(Point),
    /// Set the foreground (line) colour index.
    Color(i32),
    Background(i32),
    PreservedColor { index: i32, background: bool },
    Mix { mode: u8, background: bool, preserve: bool },
    LineType(u8, bool),
    LineAttribute(crate::LineAttribute, bool),
    MarkerSymbol(u8, bool),
    MarkerSet(u8, bool),
    MarkerBox(Point, bool),
    CharacterBox(Point, bool),
    CharacterAngle(Point, bool),
    CharacterShear(Point, bool),
    CharacterMode(u8, bool),
    CharacterDirection(u8, bool),
    CharacterSet(u8, bool),
    Pattern(u8, bool),
    PatternSet(u8, bool),
    PatternReference(Point, bool),
    /// A 32-bit label element.
    Label(u32),
    Tag(i32),
    ModelTransform { matrix: MatrixLf, mode: MatrixMode, preserve: bool },
    Pop(u8),
    Call { id: u32, matrix: MatrixLf, mode: MatrixMode },
}

/// A caller-owned element. Its orders and optional description stay immutable
/// while a retained segment refers to them.
#[derive(Debug, PartialEq, Eq)]
pub struct GraphicsElement<'a> {
    pub kind: i32,
    pub description: &'a [u8],
    pub orders: &'a [u8],
    pub wide_coordinates: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ElementGroup<'a> {
    kind: i32,
    description: &'a [u8],
    content: GroupContent<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupContent<'a> {
    Recorded(&'a [Element<'a>]),
    Imported(&'a [u8], CoordinateFormat),
}

pub struct ElementStorage<'a> {
    pub elements: Option<&'a mut [Element<'a>]>,
}

struct ElementBracket<'a> {
    kind: i32,
    description: &'a [u8],
    elements: Option<&'a mut [Element<'a>]>,
    used: usize,
}

pub struct PointOrderStorage<'a> {
    pub bytes: Option<&'a mut [u8]>,
}

pub type PolylineStorage<'a> = PointOrderStorage<'a>;

/// Identifies the dynamic pass that can be removed from a surface.
#[derive(Clone, Copy)]
pub struct DynamicStart {
    erase_generation: u64,
}

/// Receives retained elements when a segment is drawn.
///
/// The callback runs in element order with the same arguments the original
/// drawing calls used, so an adapter can feed a presentation space without
/// the store depending on it.
pub trait SegmentTarget {
    fn begin_segment_draw(&mut self, _segments: &SegmentStore<'_>) -> GpiResult<()> {
        Ok(())
    }

    fn end_segment_draw(&mut self, _segments: &SegmentStore<'_>) -> GpiResult<()> {
        Ok(())
    }

    fn interruptible_draw(&mut self, draw: impl FnOnce(&mut Self) -> GpiResult<()>) -> GpiResult<()>
    where
        Self: Sized,
    {
        draw(self)
    }

    fn dynamic_start(&mut self, _reset_primitives: bool) -> Option<DynamicStart> {
        None
    }

    /// Deliver the segment through this target with its local transform.
    fn draw_elements(
        &mut self,
        elements: &[Element],
        transform: MatrixLf,
        _dynamic: bool,
    ) -> GpiResult<()>
    where
        Self: Sized,
    {
        emit_elements(self, elements, transform)
    }

    fn draw_segment_elements(
        &mut self,
        _segments: &SegmentStore<'_>,
        _active: u16,
        _id: u32,
        elements: &[Element],
        transform: MatrixLf,
        _view: Option<MatrixLf>,
        dynamic: bool,
        _force_visible: bool,
        _called: bool,
        visible: bool,
    ) -> GpiResult<()>
    where
        Self: Sized,
    {
        if visible {
            self.draw_elements(elements, transform, dynamic)
        } else {
            Ok(())
        }
    }

    fn raw_order(
        &mut self,
        _bytes: &[u8],
        _format: CoordinateFormat,
        _matrix: MatrixLf,
    ) -> GpiResult<()> {
        Err(GpiError::UNSUPPORTED)
    }

    fn graphics_orders(
        &mut self,
        _element: &GraphicsElement<'_>,
        _matrix: MatrixLf,
    ) -> GpiResult<()> {
        Err(GpiError::UNSUPPORTED)
    }

    fn full_arc(&mut self, style: crate::BoxStyle, scale: i32, matrix: MatrixLf) -> GpiResult<()> {
        let mut buffer = [0; 257];
        let (bytes, format) = element_bytes(Element::FullArc(style, scale), &mut buffer)?;
        self.raw_order(bytes, format, matrix)
    }

    fn world_blt_from_bitmap(
        &mut self, _command: WorldBltOrder, _bitmap: &Bitmap<'_>, _matrix: MatrixLf,
    ) -> GpiResult<()> {
        Err(GpiError::UNSUPPORTED)
    }

    fn move_to(&mut self, point: Point) -> GpiResult<()>;
    fn line_to(&mut self, point: Point) -> GpiResult<()>;
    fn pel(&mut self, point: Point) -> GpiResult<()>;
    fn set_color(&mut self, index: i32) -> GpiResult<()>;
    fn set_tag(&mut self, _tag: i32) -> GpiResult<()> {
        Err(GpiError::UNSUPPORTED)
    }
    fn label(&mut self, label: u32) -> GpiResult<()>;
}

struct Segment<'a> {
    id: u32,
    format: CoordinateFormat,
    drawn_start: core::cell::Cell<Option<DynamicStart>>,
    attrs: u16,
    from_metafile: bool,
    transform: MatrixLf,
    view: Option<MatrixLf>,
    elements: [Element<'a>; ELEMENT_CAPACITY],
    len: usize,
    native_bytes: Option<&'a [u8]>,
    decode_error: Option<GpiError>,
    header: [u8; SEGMENT_HEADER_BYTES as usize],
    header_len: usize,
}

// PMGPI offsets are relative to the first order after this header.
const SEGMENT_HEADER_BYTES: i32 = 14;
const HEADER_LEN: usize = SEGMENT_HEADER_BYTES as usize;
const HEADER_ATTRIBUTES: [(SegmentAttr, u16); 7] = [
    (SegmentAttr::Detectable, 0x01),
    (SegmentAttr::Visible, 0x02),
    (SegmentAttr::Chained, 0x04),
    (SegmentAttr::Dynamic, 0x10),
    (SegmentAttr::FastChain, 0x20),
    (SegmentAttr::PropDetectable, 0x40),
    (SegmentAttr::PropVisible, 0x80),
];

fn absolute_segment_offset(offset: i32) -> GpiResult<usize> {
    let absolute = i64::from(offset) + i64::from(SEGMENT_HEADER_BYTES);
    usize::try_from(absolute).map_err(|_| GpiError::INVALID_PARAMETER)
}

impl<'a> Segment<'a> {
    fn empty(id: u32, attrs: u16, format: CoordinateFormat) -> Self {
        let mut segment = Self {
            id,
            format,
            drawn_start: core::cell::Cell::new(None),
            attrs,
            from_metafile: false,
            transform: MatrixLf::IDENTITY,
            view: None,
            elements: [Element::Label(0); ELEMENT_CAPACITY],
            len: 0,
            native_bytes: None,
            decode_error: None,
            header: [0; HEADER_LEN],
            header_len: HEADER_LEN,
        };
        segment.header[8..12].copy_from_slice(&id.to_le_bytes());
        segment.write_header_attrs();
        segment
    }

    fn elements(&self) -> &[Element<'a>] {
        &self.elements[..self.len]
    }

    fn encoded_prefix_len(&self, count: usize) -> GpiResult<usize> {
        self.check_decoded()?;
        if let Some(bytes) = self.native_bytes {
            let mut offset = 0;
            for _ in 0..count {
                let (_, size) = decode_segment_element(&bytes[offset..], self.format, self.from_metafile)?;
                offset += size;
            }
            return Ok(offset);
        }
        let mut length = 0usize;
        for &element in self.elements().iter().take(count) {
            if !emit_element_bytes(element, Some(self.format), true, &mut |bytes| {
                let Some(total) = length.checked_add(bytes.len()) else { return false; };
                length = total;
                true
            })? {
                return Err(GpiError::CAPACITY);
            }
        }
        Ok(length)
    }

    fn native_len(&self) -> GpiResult<usize> {
        self.native_bytes.map_or_else(|| self.encoded_prefix_len(self.len), |bytes| Ok(bytes.len()))
    }

    fn wire_len(&self) -> GpiResult<usize> {
        self.header_len.checked_add(self.native_len()?).ok_or(GpiError::CAPACITY)
    }

    fn read_wire(&self, mut offset: usize, mut output: &mut [u8]) -> GpiResult<()> {
        if offset < self.header_len {
            let count = output.len().min(self.header_len - offset);
            output[..count].copy_from_slice(&self.header[offset..offset + count]);
            output = &mut output[count..];
            offset += count;
        }
        if !output.is_empty() {
            let length = output.len();
            let copied = self.read_encoded(offset - self.header_len, self.format, length, |at, bytes| {
                output[at..at + bytes.len()].copy_from_slice(bytes);
            })?;
            if copied != length {
                return Err(GpiError::INVALID_PARAMETER);
            }
        }
        Ok(())
    }

    fn header_attrs(&self) -> u16 {
        u16::from_le_bytes([self.header[12], self.header[13]])
    }

    fn write_header_attrs(&mut self) {
        let mut word = self.header_attrs();
        for (attr, mask) in HEADER_ATTRIBUTES {
            if self.attrs & attr.mask() != 0 {
                word |= mask;
            } else {
                word &= !mask;
            }
        }
        self.header[12..].copy_from_slice(&word.to_le_bytes());
    }

    fn replace_header(&mut self, header: &[u8]) {
        self.header_len = header.len();
        self.header[..header.len()].copy_from_slice(header);
        if self.header_len == HEADER_LEN {
            let word = self.header_attrs();
            for (attr, mask) in HEADER_ATTRIBUTES {
                set_flag(&mut self.attrs, attr, word & mask != 0);
            }
        }
    }

    fn check_decoded(&self) -> GpiResult<()> {
        if self.header_len < HEADER_LEN {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.decode_error.map_or(Ok(()), Err)
    }

    fn replace_native_bytes(&mut self, mut bytes: &'a [u8]) {
        self.native_bytes = Some(bytes);
        self.decode_error = None;
        self.len = 0;
        while !bytes.is_empty() {
            let result = decode_segment_element(bytes, self.format, self.from_metafile).and_then(|(element, used)| {
                self.insert(self.len, element)?;
                Ok(used)
            });
            match result {
                Ok(used) => bytes = &bytes[used..],
                Err(error) => {
                    self.len = 0;
                    self.decode_error = Some(error);
                    break;
                }
            }
        }
    }

    fn read_encoded(
        &self, offset: usize, target: CoordinateFormat, capacity: usize,
        mut emit: impl FnMut(usize, &[u8]),
    ) -> GpiResult<usize> {
        if offset == 0 && capacity == 0 {
            return Ok(0);
        }
        let mut skip = offset;
        let mut written = 0;
        let mut write = |bytes: &[u8]| write_element_chunk(bytes, &mut skip, &mut written, capacity, &mut emit);
        if let Some(bytes) = self.native_bytes {
            if target == self.format {
                write(bytes);
            } else {
                emit_orders(bytes, self.format, Some(target), &mut write)?;
            }
        } else {
            for &element in self.elements() {
                if !emit_element_bytes(element, Some(target), true, &mut write)? {
                    break;
                }
            }
        }
        if skip != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(written)
    }

    fn insert(&mut self, index: usize, element: Element<'a>) -> GpiResult<()> {
        if self.len == ELEMENT_CAPACITY {
            return Err(GpiError::STACK_OVERFLOW);
        }
        self.elements.copy_within(index..self.len, index + 1);
        self.elements[index] = element;
        self.len += 1;
        Ok(())
    }

    fn remove(&mut self, index: usize) -> Element<'a> {
        let removed = self.elements[index];
        self.elements.copy_within(index + 1..self.len, index);
        self.len -= 1;
        removed
    }
}

/// Bounded collection of retained segments with one open segment at a time.
pub struct SegmentStore<'a> {
    segments: [Option<Segment<'a>>; SEGMENT_CAPACITY],
    chain: [usize; SEGMENT_CAPACITY],
    chained: usize,
    dynamic_range: Option<(u32, u32)>,
    initial_attrs: u16,
    open: Option<usize>,
    bracket: Option<ElementBracket<'a>>,
    pointer: usize,
    segment_offset: Option<i32>,
    edit: EditMode,
    draw: DrawMode,
    draw_mode_explicit: bool,
    metafile_storage: Option<&'a mut [u8]>,
    last_error: core::cell::Cell<Option<SegmentError>>,
}

impl Default for SegmentStore<'_> {
    fn default() -> Self {
        Self::new()
    }
}

impl<'a> SegmentStore<'a> {
    pub const fn new() -> Self {
        Self {
            segments: [const { None }; SEGMENT_CAPACITY],
            chain: [0; SEGMENT_CAPACITY],
            chained: 0,
            dynamic_range: None,
            initial_attrs: INITIAL_ATTRS,
            open: None,
            bracket: None,
            pointer: 0,
            segment_offset: None,
            edit: EditMode::Insert,
            draw: DrawMode::Retain,
            draw_mode_explicit: false,
            metafile_storage: None,
            last_error: core::cell::Cell::new(None),
        }
    }

    pub(crate) fn reset_ps_segments(&mut self, clear: bool) {
        self.open = None;
        self.bracket = None;
        self.pointer = 0;
        self.segment_offset = None;
        if clear {
            self.last_error.set(None);
            for slot in &mut self.segments {
                *slot = None;
            }
            self.chained = 0;
            self.dynamic_range = None;
            self.initial_attrs = INITIAL_ATTRS;
            self.edit = EditMode::Insert;
            self.draw = DrawMode::Retain;
            self.draw_mode_explicit = false;
        }
    }

    pub fn initial_segment_attr(&self, attr: SegmentAttr) -> bool {
        self.initial_attrs & attr.mask() != 0
    }

    pub fn set_initial_segment_attr(&mut self, attr: SegmentAttr, on: bool) {
        set_flag(&mut self.initial_attrs, attr, on);
    }

    pub fn segment_attr(&self, id: u32, attr: SegmentAttr) -> GpiResult<bool> {
        Ok(self.find(id)?.attrs & attr.mask() != 0)
    }

    pub fn set_segment_attr(&mut self, id: u32, attr: SegmentAttr, on: bool) -> GpiResult<()> {
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        if attr == SegmentAttr::Chained && self.segment_attr(id, attr)? != on {
            if self.open == Some(slot) && self.bracket.is_some() {
                return Err(GpiError::INVALID_PARAMETER);
            }
            if on {
                self.append_chain(slot);
            } else {
                self.unlink(slot);
            }
        }
        let segment = self.segments[slot].as_mut().unwrap();
        set_flag(&mut segment.attrs, attr, on);
        segment.write_header_attrs();
        Ok(())
    }

    pub fn segment_transform(&self, id: u32) -> GpiResult<MatrixLf> {
        Ok(self.find(id)?.transform)
    }

    pub fn set_segment_transform(
        &mut self,
        id: u32,
        elements: &[i32],
        mode: MatrixMode,
    ) -> GpiResult<()> {
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        self.segments[slot]
            .as_mut()
            .unwrap()
            .transform
            .update(elements, mode)
    }

    fn append_chain(&mut self, slot: usize) {
        self.chain[self.chained] = slot;
        self.chained += 1;
    }

    fn unlink(&mut self, slot: usize) {
        if let Some(pos) = self.chain[..self.chained].iter().position(|&s| s == slot) {
            self.chain.copy_within(pos + 1..self.chained, pos);
            self.chained -= 1;
        }
    }

    pub fn draw_mode(&self) -> DrawMode {
        self.draw
    }

    pub(crate) fn metafile_draw_mode(&self) -> DrawMode {
        if self.draw_mode_explicit { self.draw } else { DrawMode::Draw }
    }

    /// Change the drawing mode. As in OS/2, this is refused while a segment
    /// is open.
    pub fn set_draw_mode(&mut self, mode: DrawMode) -> GpiResult<()> {
        if self.open.is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.draw = mode;
        self.draw_mode_explicit = true;
        Ok(())
    }

    /// Supply storage for future retained MET imports. Existing segments keep their bytes.
    pub fn provide_metafile_storage(&mut self, storage: &'a mut [u8]) {
        self.metafile_storage = Some(storage);
    }

    pub(crate) fn check_metafile_capacity(&self, count: usize, bytes: usize) -> GpiResult<()> {
        let free = self.segments.iter().filter(|slot| slot.is_none()).count();
        if count > free || bytes > self.metafile_storage.as_ref().map_or(0, |storage| storage.len()) {
            return Err(GpiError::CAPACITY);
        }
        Ok(())
    }

    /// Validate retained orders and measure or copy the bytes saved by MET import.
    pub(crate) fn metafile_order_bytes(
        mut bytes: &[u8], format: CoordinateFormat, mut output: Option<&mut [u8]>,
    ) -> GpiResult<usize> {
        let mut count = 0;
        let mut length = 0;
        while !bytes.is_empty() {
            let (_, used) = decode_segment_element(bytes, format, true)?;
            let (order, rest) = bytes.split_at(used);
            bytes = rest;
            // The import consumes the graphics marker without storing it.
            if order == [0x3e, 0] {
                continue;
            }
            count += 1;
            if count > ELEMENT_CAPACITY {
                return Err(GpiError::CAPACITY);
            }
            let end = length + used;
            if let Some(output) = output.as_deref_mut() {
                output.get_mut(length..end).ok_or(GpiError::CAPACITY)?.copy_from_slice(order);
            }
            length = end;
        }
        Ok(length)
    }

    pub(crate) fn retain_metafile_segment(
        &mut self, id: u32, flags: [u8; 2], format: CoordinateFormat, bytes: &[u8], view: MatrixLf,
    ) -> GpiResult<()> {
        let length = Self::metafile_order_bytes(bytes, format, None)?;
        self.check_metafile_capacity(1, length)?;
        let slot = self.segments.iter().position(Option::is_none).ok_or(GpiError::CAPACITY)?;
        let storage = self.metafile_storage.take().unwrap_or_default();
        if let Err(error) = Self::metafile_order_bytes(bytes, format, Some(&mut *storage)) {
            self.metafile_storage = Some(storage);
            return Err(error);
        }
        let (output, remaining) = storage.split_at_mut(length);
        self.metafile_storage = Some(remaining);

        let mut attrs = 0;
        for (attr, on) in [
            (SegmentAttr::Visible, flags[0] & 0x80 == 0),
            (SegmentAttr::PropVisible, flags[0] & 0x40 != 0),
            (SegmentAttr::Detectable, flags[0] & 0x20 != 0),
            (SegmentAttr::PropDetectable, flags[0] & 0x10 != 0),
            (SegmentAttr::Dynamic, flags[0] & 2 != 0),
            (SegmentAttr::FastChain, flags[0] & 1 != 0),
            (SegmentAttr::Chained, flags[1] & 0x80 == 0),
        ] {
            set_flag(&mut attrs, attr, on);
        }
        let mut segment = Segment::empty(id, attrs, format);
        segment.from_metafile = true;
        segment.view = Some(view);
        segment.replace_native_bytes(output);
        segment.check_decoded()?;
        self.segments[slot] = Some(segment);
        if attrs & SegmentAttr::Chained.mask() != 0 {
            self.append_chain(slot);
        }
        Ok(())
    }

    pub fn edit_mode(&self) -> EditMode {
        self.edit
    }

    /// Change the editing mode. Allowed at any time, even with a segment
    /// open.
    pub fn set_edit_mode(&mut self, mode: EditMode) -> GpiResult<()> {
        self.check_element_bracket()?;
        self.edit = mode;
        Ok(())
    }

    pub fn has_open_segment(&self) -> bool {
        self.open.is_some()
    }

    pub(crate) fn has_open_element(&self) -> bool {
        self.bracket.is_some()
    }

    pub fn open_segment(&self) -> Option<u32> {
        self.open
            .map(|index| self.segments[index].as_ref().unwrap().id)
    }

    /// Element pointer of the open segment. `0` is the segment header.
    pub fn element_pointer(&self) -> usize {
        self.pointer
    }

    pub fn query_element_pointer(&self) -> GpiResult<usize> {
        self.open_len()?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(self.pointer)
    }

    pub fn element_count(&self, id: u32) -> GpiResult<usize> {
        let segment = self.find(id)?;
        segment.check_decoded()?;
        Ok(segment.len)
    }

    /// Open an existing segment or create a new one.
    ///
    /// A new segment can be created in any drawing mode. An existing segment
    /// can only be reopened in [`DrawMode::Retain`], matching OS/2.
    pub fn open(&mut self, id: u32) -> GpiResult<()> {
        if id > i32::MAX as u32 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.open_with_format(id, CoordinateFormat::PcLong)
    }

    fn open_with_format(&mut self, id: u32, format: CoordinateFormat) -> GpiResult<()> {
        if self.open.is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if let Some(index) = self.lookup(id) {
            if self.draw != DrawMode::Retain {
                return Err(GpiError::INVALID_PARAMETER);
            }
            self.open = Some(index);
            self.pointer = 0;
            self.segment_offset = None;
            return Ok(());
        }
        if self.initial_segment_attr(SegmentAttr::Dynamic) && self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let slot = self
            .segments
            .iter()
            .position(Option::is_none)
            .ok_or(GpiError::STACK_OVERFLOW)?;
        self.segments[slot] = Some(Segment::empty(id, self.initial_attrs, format));
        if self.initial_segment_attr(SegmentAttr::Chained) {
            self.append_chain(slot);
        }
        self.open = Some(slot);
        self.pointer = 0;
        self.segment_offset = None;
        Ok(())
    }

    pub fn close(&mut self) -> GpiResult<()> {
        if self.bracket.is_some() {
            self.end_element()?;
        }
        if self.open.take().is_none() {
            return Err(GpiError::INVALID_HANDLE);
        }
        self.pointer = 0;
        self.segment_offset = None;
        Ok(())
    }

    fn check_element_bracket(&self) -> GpiResult<()> {
        if self.bracket.is_some() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(())
    }

    pub fn begin_element(
        &mut self, kind: i32, description: &'a [u8], storage: &mut ElementStorage<'a>,
    ) -> GpiResult<()> {
        self.check_element_bracket()?;
        let slot = self.open.ok_or(GpiError::INVALID_HANDLE)?;
        let description = description.split(|&byte| byte == 0).next().unwrap_or_default();
        if description.len() > 251 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let segment = self.segments[slot].as_ref().unwrap();
        segment.check_decoded()?;
        let retain = self.draw.retains() || segment.attrs & SegmentAttr::Chained.mask() == 0;
        let elements = if retain {
            self.check_element_insertion(segment)?;
            Some(storage.elements.take().ok_or(GpiError::CAPACITY)?)
        } else {
            None
        };
        self.bracket = Some(ElementBracket { kind, description, elements, used: 0 });
        Ok(())
    }

    pub fn end_element(&mut self) -> GpiResult<()> {
        let bracket = self.bracket.take().ok_or(GpiError::INVALID_PARAMETER)?;
        if let Some(elements) = bracket.elements {
            let group = ElementGroup {
                kind: bracket.kind,
                description: bracket.description,
                content: GroupContent::Recorded(&elements[..bracket.used]),
            };
            self.record_prepared(|_, _, _| Ok(Some(Element::Group(group))))?;
        }
        Ok(())
    }

    /// Record a drawing element in the open segment.
    ///
    /// Returns whether the element should also be drawn, according to the
    /// current drawing mode. Outside a segment nothing is retained and the
    /// caller should draw directly.
    pub fn record(&mut self, element: Element<'a>) -> GpiResult<bool> {
        self.record_with(element, |_| Ok(()))
    }

    pub fn set_tag(&mut self, ps: &mut crate::Gpi<'_>, tag: i32) -> GpiResult<()> {
        if ps.path.is_area() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.record_with(Element::Tag(tag), |_| ps.set_tag(tag))
            .map(|_| ())
    }

    pub fn set_model_transform(
        &mut self, ps: &mut crate::Gpi<'_>, elements: &[i32], mode: MatrixMode,
    ) -> GpiResult<()> {
        let matrix = MatrixLf::from_elements(elements)?;
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::ModelTransform { matrix, mode, preserve }, |_| {
            ps.apply_model_transform(&matrix.0, mode, preserve)
        })?;
        Ok(())
    }

    pub fn pop_attributes(&mut self, ps: &mut crate::Gpi<'_>, count: i32) -> GpiResult<()> {
        if !(1..=crate::ATTRIBUTE_DEPTH as i32).contains(&count) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.record_with(Element::Pop(count as u8), |_| ps.pop_attributes(count as usize))?;
        Ok(())
    }

    pub fn set_color(&mut self, ps: &mut crate::Gpi<'_>, color: i32, background: bool) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_prepared(|_, retain, visible| {
            // Retain-only setters copy the low three bytes of a positive color.
            let color = if retain && !visible && color >= 0 { color & 0x00ff_ffff } else { color };
            if retain {
                crate::metafile::color_order(0xa6 + u8::from(background), color)?;
            }
            if visible {
                ps.apply_color(color, background, preserve)?;
            }
            Ok(retain.then_some(match (preserve, background) {
                (true, _) => Element::PreservedColor { index: color, background },
                (false, true) => Element::Background(color),
                (false, false) => Element::Color(color),
            }))
        })?;
        Ok(())
    }

    pub fn set_mix(&mut self, ps: &mut crate::Gpi<'_>, mode: i32, background: bool) -> GpiResult<()> {
        let mode = crate::pmgre::mix_order_value(mode, background)?;
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::Mix { mode, background, preserve }, |_| {
            ps.apply_mix_index(u16::from(mode), background, preserve)
        })?;
        Ok(())
    }

    pub fn set_line_type(&mut self, ps: &mut crate::Gpi<'_>, code: u8) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::LineType(code, preserve), |_| {
            ps.apply_line_style(crate::LineStyle::from_os2(i32::from(code)), preserve)
        })?;
        Ok(())
    }

    pub fn set_line_attribute(&mut self, ps: &mut crate::Gpi<'_>, attr: crate::LineAttribute) -> GpiResult<()> {
        attr.validate()?;
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        let element = Element::LineAttribute(attr, preserve);
        self.record_prepared(|segments, retain, visible| {
            if retain {
                attr.validate_retained()?;
                segments.check_retained_format(element)?;
            }
            if visible {
                ps.apply_line_attribute(attr, preserve)?;
            }
            Ok(retain.then_some(element))
        })?;
        Ok(())
    }

    pub fn set_marker_symbol(&mut self, ps: &mut crate::Gpi<'_>, symbol: u8) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::MarkerSymbol(symbol, preserve), |_| ps.apply_marker(symbol, preserve))?;
        Ok(())
    }

    pub fn set_marker_set(&mut self, ps: &mut crate::Gpi<'_>, id: u8) -> GpiResult<()> {
        if id != 0 {
            ps.binding(id)?;
        }
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::MarkerSet(id, preserve), |_| ps.apply_marker_set(id, preserve))?;
        Ok(())
    }

    pub fn set_marker_box(&mut self, ps: &mut crate::Gpi<'_>, size: Point) -> GpiResult<()> {
        ps.validate_marker_box(size)?;
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        let element = Element::MarkerBox(size, preserve);
        self.record_prepared(|segments, retain, visible| {
            if retain {
                if (size.x | size.y) & 0xffff != 0 {
                    return Err(GpiError::INVALID_PARAMETER);
                }
                segments.check_retained_format(element)?;
            }
            if visible {
                ps.apply_marker_box(size, preserve)?;
            }
            Ok(retain.then_some(element))
        })?;
        Ok(())
    }

    pub fn set_character_box(&mut self, ps: &mut crate::Gpi<'_>, size: Point) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::CharacterBox(size, preserve), |_| ps.apply_char_box(Some(size), preserve))?;
        Ok(())
    }

    pub fn set_character_angle(&mut self, ps: &mut crate::Gpi<'_>, angle: Point) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::CharacterAngle(angle, preserve), |_| ps.apply_char_angle(angle, preserve))?;
        Ok(())
    }

    pub fn set_character_shear(&mut self, ps: &mut crate::Gpi<'_>, shear: Point) -> GpiResult<()> {
        crate::Gpi::resolve_char_shear(shear)?;
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::CharacterShear(shear, preserve), |_| ps.apply_char_shear(shear, preserve))?;
        Ok(())
    }

    pub fn set_character_mode(&mut self, ps: &mut crate::Gpi<'_>, mode: i32) -> GpiResult<()> {
        let mode = if (crate::CM_MODE1..=crate::CM_MODE3).contains(&mode) { mode as u8 } else { 0 };
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::CharacterMode(mode, preserve), |_| ps.apply_char_mode(u16::from(mode), preserve))?;
        Ok(())
    }

    pub fn set_character_direction(&mut self, ps: &mut crate::Gpi<'_>, direction: i32) -> GpiResult<()> {
        if !(crate::CHDIRN_DEFAULT..=crate::CHDIRN_BOTTOMTOP).contains(&direction) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        let direction = direction as u8;
        self.record_with(Element::CharacterDirection(direction, preserve), |_| ps.apply_char_direction(direction, preserve))?;
        Ok(())
    }

    pub fn set_character_set(&mut self, ps: &mut crate::Gpi<'_>, id: u8) -> GpiResult<()> {
        if id != 0 {
            ps.binding(id)?;
        }
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::CharacterSet(id, preserve), |_| ps.apply_char_set(id, preserve))?;
        Ok(())
    }

    pub fn set_pattern(&mut self, ps: &mut crate::Gpi<'_>, symbol: u8) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::Pattern(symbol, preserve), |_| ps.apply_pattern(symbol, preserve))?;
        Ok(())
    }

    pub fn set_pattern_set(&mut self, ps: &mut crate::Gpi<'_>, id: u8) -> GpiResult<()> {
        if id != 0 {
            ps.set_binding(id)?;
        }
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::PatternSet(id, preserve), |_| ps.apply_pattern_set(id, preserve))?;
        Ok(())
    }

    pub fn set_pattern_ref_point(&mut self, ps: &mut crate::Gpi<'_>, point: Point) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::PatternReference(point, preserve), |_| ps.apply_pattern_ref_point(point, preserve))?;
        Ok(())
    }

    pub fn move_to(&mut self, ps: &mut crate::Gpi<'_>, point: Point) -> GpiResult<()> {
        self.record_with(Element::Move(point), |_| ps.set_position(point))?;
        Ok(())
    }

    pub fn set_current_position(&mut self, ps: &mut crate::Gpi<'_>, point: Point) -> GpiResult<()> {
        if ps.attr_mode() != crate::AM_PRESERVE {
            return self.move_to(ps, point);
        }
        self.record_with(Element::PushPosition(point), |_| ps.push_position(point))?;
        Ok(())
    }

    pub fn line_to(&mut self, ps: &mut crate::Gpi<'_>, end: Point) -> GpiResult<()> {
        self.record_with(Element::Line(end), |_| ps.line(end))?;
        Ok(())
    }

    pub fn wc_bit_blt(
        &mut self, ps: &mut crate::Gpi<'_>, bitmap: Option<&'a Bitmap<'a>>,
        points: [Point; 4], rop: u8, options: u8,
    ) -> GpiResult<()> {
        let command = WorldBltOrder::new(points, rop, options)?;
        let element = if command.uses_source() {
            Element::WorldBltFromBitmap(command, SegmentBitmap(bitmap.ok_or(GpiError::INVALID_PARAMETER)?))
        } else {
            Element::WorldBlt(command)
        };
        self.record_prepared(|segments, retain, visible| {
            if retain {
                segments.check_retained_format(Element::WorldBlt(command))?;
            }
            if visible {
                command.draw(ps, bitmap)?;
            }
            Ok(retain.then_some(element))
        })?;
        Ok(())
    }

    pub fn poly_line(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        points: &[Point],
        storage: Option<&mut PolylineStorage<'a>>,
    ) -> GpiResult<()> {
        if points.is_empty() {
            return Ok(());
        }
        self.point_orders(points, storage, 0x81, 1, || ps.poly_line(points))
    }

    pub fn marker(&mut self, ps: &mut crate::Gpi<'_>, point: Point) -> GpiResult<()> {
        self.record_with(Element::Marker(point), |_| ps.marker(point))?;
        Ok(())
    }

    pub fn rounded_box(
        &mut self, ps: &mut crate::Gpi<'_>, diagonal: Point, axes: Point, style: crate::BoxStyle,
    ) -> GpiResult<()> {
        crate::validate_box_axes(axes)?;
        self.record_with(Element::Box { diagonal, axes, style }, |_| ps.rounded_box(diagonal, axes, style))?;
        Ok(())
    }

    pub fn poly_marker(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        points: &[Point],
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        if points.is_empty() {
            return Ok(());
        }
        self.point_orders(points, storage, 0xc2, 1, || ps.poly_marker(points))
    }

    pub fn poly_spline(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        points: &[Point],
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        if points.is_empty() || points.len() % 3 != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.point_orders(points, storage, 0xa5, 3, || ps.poly_spline(points))
    }

    pub fn poly_fillet(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        points: &[Point],
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        if points.len() < 2 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.point_orders(points, storage, 0x85, 1, || ps.poly_fillet(points))
    }

    pub fn poly_fillet_sharp(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        points: &[Point],
        sharpness: &[i32],
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        crate::arc::validate_sharp_fillets(points, sharpness)?;
        self.record_point_orders(
            storage,
            |bytes| crate::metafile::write_sharp_fillets(points, sharpness, bytes),
            || ps.poly_fillet_sharp(points, sharpness),
        )
    }

    pub fn character_string(
        &mut self, ps: &mut crate::Gpi<'_>, start: Option<Point>, text: &[u8],
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        self.record_point_orders(
            storage,
            |bytes| crate::metafile::write_text_order(start, text, CoordinateFormat::PcLong, bytes),
            || crate::metafile::draw_moving_text(ps, start, text),
        )
    }

    pub fn character_string_pos(
        &mut self, ps: &mut crate::Gpi<'_>, start: Option<Point>, text: &crate::pmgre::TextRun<'_>,
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        self.record_point_orders(
            storage,
            |bytes| crate::metafile::write_positioned_text(start, text, bytes),
            || ps.char_string_pos_at(
                start.unwrap_or_else(|| ps.position()), None, text.bytes, text.flags, text.rect, text.increments,
            ),
        )
    }

    fn point_orders(
        &mut self, points: &[Point], storage: Option<&mut PointOrderStorage<'a>>,
        opcode: u8, points_per_group: usize, draw: impl FnOnce() -> GpiResult<()>,
    ) -> GpiResult<()> {
        self.record_point_orders(
            storage,
            |bytes| crate::metafile::write_point_orders(opcode, points_per_group, points, bytes),
            draw,
        )
    }

    fn record_point_orders(
        &mut self,
        storage: Option<&mut PointOrderStorage<'a>>,
        write: impl FnOnce(&mut [u8]) -> GpiResult<usize>,
        draw: impl FnOnce() -> GpiResult<()>,
    ) -> GpiResult<()> {
        self.record_prepared(|segments, retain, visible| {
            let prepared = if retain {
                let storage = storage.ok_or(GpiError::CAPACITY)?;
                let bytes = storage.bytes.as_mut().ok_or(GpiError::CAPACITY)?;
                let len = write(bytes)?;
                segments.check_retained_format(Element::PointOrders(&bytes[..len]))?;
                Some((storage, len))
            } else {
                None
            };
            if visible {
                draw()?;
            }
            Ok(prepared.map(|(storage, len)| Element::PointOrders(&storage.bytes.take().unwrap()[..len])))
        })?;
        Ok(())
    }

    pub fn point_arc(&mut self, ps: &mut crate::Gpi<'_>, points: [Point; 2]) -> GpiResult<()> {
        self.record_with(Element::PointArc(points), |_| ps.point_arc(points[0], points[1]))?;
        Ok(())
    }

    pub fn partial_arc(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        center: Point,
        scale: i32,
        start: i32,
        sweep: i32,
        storage: Option<&mut PointOrderStorage<'a>>,
    ) -> GpiResult<()> {
        crate::arc::validate_partial_arc(scale, start, sweep)?;
        self.record_point_orders(
            storage,
            |bytes| crate::metafile::write_partial_arc(center, scale, start, sweep, bytes),
            || ps.partial_arc(center, scale, start, sweep),
        )
    }

    pub fn full_arc(&mut self, ps: &mut crate::Gpi<'_>, style: crate::BoxStyle, scale: i32) -> GpiResult<()> {
        crate::arc::validate_arc_scale(scale)?;
        self.record_with(Element::FullArc(style, scale), |_| ps.full_arc(style, scale))?;
        Ok(())
    }

    pub fn set_arc_params(
        &mut self,
        ps: &mut crate::Gpi<'_>,
        params: crate::arc::ArcParams,
    ) -> GpiResult<()> {
        let preserve = ps.attr_mode() == crate::AM_PRESERVE;
        self.record_with(Element::ArcParams(params, preserve), |_| {
            ps.apply_arc_params(params, preserve)
        })?;
        Ok(())
    }

    pub fn query_line_join(&self, ps: &crate::Gpi<'_>) -> GpiResult<i32> {
        self.check_attribute_query()?;
        Ok(ps.line_join())
    }

    pub fn query_char_box(&self, ps: &crate::Gpi<'_>) -> GpiResult<Point> {
        self.check_attribute_query()?;
        ps.char_box()
    }

    pub fn query_char_shear(&self, ps: &crate::Gpi<'_>) -> GpiResult<Point> {
        self.check_attribute_query()?;
        Ok(ps.char_shear())
    }

    pub fn query_char_angle(&self, ps: &crate::Gpi<'_>) -> GpiResult<Point> {
        self.check_attribute_query()?;
        Ok(ps.char_angle())
    }

    pub fn query_char_mode(&self, ps: &crate::Gpi<'_>) -> GpiResult<i32> {
        self.check_attribute_query()?;
        Ok(ps.char_mode())
    }

    pub fn query_char_direction(&self, ps: &crate::Gpi<'_>) -> GpiResult<i32> {
        self.check_attribute_query()?;
        Ok(ps.char_direction())
    }

    pub fn query_tag(&self, ps: &crate::Gpi<'_>) -> GpiResult<i32> {
        self.check_attribute_query()?;
        Ok(ps.tag())
    }

    #[inline]
    pub fn check_attribute_query(&self) -> GpiResult<()> {
        if self.open.is_some() && self.draw == DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(())
    }

    pub fn comment(&mut self, data: &'a [u8]) -> GpiResult<()> {
        self.record(Element::Comment(data)).map(|_| ())
    }

    pub fn segment_characteristics(
        &mut self, ps: &crate::Gpi<'_>, id: i32, parameters: &[u8], storage: &mut SegmentByteStorage<'a>,
    ) -> GpiResult<()> {
        if ps.is_micro() || !self.has_open_segment() {
            return Err(GpiError::UNSUPPORTED);
        }
        if !(1..=255).contains(&parameters.len()) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let len = parameters.len() + 3;
        self.record_prepared_with_retention(true, |segments, _, _| {
            let format = segments.open_format().ok_or(GpiError::INVALID_HANDLE)?;
            let bytes = storage.bytes.as_mut().and_then(|bytes| bytes.get_mut(..len))
                .ok_or(GpiError::CAPACITY)?;
            bytes[..3].copy_from_slice(&[0x04, (len - 2) as u8, id as u8]);
            bytes[3..].copy_from_slice(parameters);
            let bytes = &storage.bytes.take().unwrap()[..len];
            Ok(Some(Element::RawOrder(bytes, format)))
        }).map(|_| ())
    }

    #[inline]
    pub fn segment_error(&self) -> Option<SegmentError> {
        self.last_error.get()
    }

    fn remember_error(&self, id: u32, context: SegmentErrorContext, position: usize, error: GpiError) -> GpiError {
        if error != GpiError::STOP_DRAW_OCCURRED {
            self.last_error.set(Some(SegmentError { id, context, position }));
        }
        error
    }

    pub fn element(
        &mut self,
        element: &'a GraphicsElement<'a>,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        if ps.is_micro() {
            return Err(GpiError::UNSUPPORTED);
        }
        self.check_element_bracket()?;
        let id = self.open_segment().unwrap_or(0);
        let report = |(offset, error)| self.remember_error(id, SegmentErrorContext::Element, offset, error);
        Metafile::validate_element_at(element.orders, element.wide_coordinates).map_err(report)?;
        self.record_prepared(|segments, retain, visible| {
            let recorded = Element::Orders(element);
            if retain {
                segments.check_retained_format(recorded).map_err(|error| {
                    segments.remember_error(id, SegmentErrorContext::Element, 0, error)
                })?;
            }
            if visible {
                Metafile::draw_element_at(element.orders, element.wide_coordinates, ps)
                    .map_err(|(offset, error)| segments.remember_error(id, SegmentErrorContext::Element, offset, error))?;
            }
            Ok(retain.then_some(recorded))
        })?;
        Ok(())
    }

    /// Process complete GOCA orders. The count is updated after each successful order.
    pub fn put_data(
        &mut self,
        format: CoordinateFormat,
        bytes: &'a [u8],
        consumed: &mut usize,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        *consumed = 0;
        if ps.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        ps.with_stop_checks(|ps| {
            if bytes.len() > MAX_ORDER_DATA {
                return Err(GpiError::CAPACITY);
            }
            if let Some(slot) = self.open {
                let segment = self.segments[slot].as_ref().unwrap();
                if (self.draw.retains() || segment.attrs & SegmentAttr::Chained.mask() == 0)
                    && (self.edit != EditMode::Insert || self.pointer != segment.len)
                {
                    return Err(GpiError::INVALID_PARAMETER);
                }
            }
            let id = self.open_segment().unwrap_or(0);
            while let Some(order) = crate::metafile::first_order(&bytes[*consumed..]) {
                ps.check_drawing()?;
                let report = |error| self.remember_error(id, SegmentErrorContext::Data, *consumed, error);
                if order[0] == 0xd2 {
                    self.check_element_bracket().map_err(report)?;
                    let Some((group, len, calls)) = read_group(&bytes[*consumed..], order, format, false).map_err(report)? else {
                        break;
                    };
                    let GroupContent::Imported(orders, _) = group.content else { unreachable!() };
                    let result = self.record_with(Element::Group(group), |segments| {
                        if !calls {
                            let mut preview = OrderPreview::new(ps, false);
                            segment_orders(orders, format, |order| match order {
                                SegmentOrder::Draw(order) => preview.advance(order),
                                SegmentOrder::BitmapBlt(command) => {
                                    let handle = command.bitmap_handle();
                                    if segments.retained_bitmap(handle).is_none()
                                        && ps.bitmap_for_wire_handle(handle).is_none()
                                    {
                                        return Err(GpiError::INVALID_HANDLE);
                                    }
                                    Ok(())
                                }
                                SegmentOrder::Call(_) => unreachable!(),
                            })?;
                        }
                        segments.draw_imported_group(orders, format, ps, 0, false, false, true, false)
                    });
                    result.map_err(|error| self.remember_error(id, SegmentErrorContext::Data, *consumed, error))?;
                    *consumed += len;
                    continue;
                }
                if let Some((call, len)) = CallOrder::read(&bytes[*consumed..], format).map_err(report)? {
                    let CallOrder { id: child, matrix, mode } = call;
                    let result = self.record_with(Element::Call { id: child, matrix, mode }, |segments| {
                        segments.play_call(child, matrix, mode, ps, 0, false, false)
                    });
                    result.map_err(|error| self.remember_error(id, SegmentErrorContext::Data, *consumed, error))?;
                    *consumed += len;
                    continue;
                }
                if order[0] == 0xd6 {
                    let command = WorldBltOrder::read_segment(order, format).map_err(report)?;
                    if command.bitmap_handle() != 0 {
                        if usize::from(order[1]) == order.len() {
                            if bytes.len() - *consumed < order.len() + 2 {
                                break;
                            }
                            return Err(report(GpiError::INVALID_PARAMETER));
                        }
                        let bitmap = self.retained_bitmap(command.bitmap_handle());
                        let element = bitmap.map_or(Element::WorldBlt(command), |bitmap| {
                            Element::WorldBltFromBitmap(command, SegmentBitmap(bitmap))
                        });
                        let result = self.record_with(element, |segments| {
                            segments.draw_bitmap_order(command, ps)
                        });
                        result.map_err(|error| self.remember_error(id, SegmentErrorContext::Data, *consumed, error))?;
                        *consumed += order.len();
                        continue;
                    }
                }
                let element = match order[0] {
                    0x01 => Element::Comment(&order[2..]),
                    0xd3 => Element::Label(u32::from_le_bytes(
                        order[2..]
                            .try_into()
                            .map_err(|_| report(GpiError::INVALID_PARAMETER))?,
                    )),
                    _ => Element::RawOrder(order, format),
                };
                let result = self.record_with(element, |_| draw_data_orders(order, format, ps));
                result.map_err(|error| self.remember_error(id, SegmentErrorContext::Data, *consumed, error))?;
                *consumed += order.len();
            }
            Ok(())
        })
    }

    fn record_with(
        &mut self,
        element: Element<'a>,
        draw: impl FnOnce(&Self) -> GpiResult<()>,
    ) -> GpiResult<bool> {
        if matches!(element, Element::Label(_) | Element::Group(_)) {
            self.check_element_bracket()?;
        }
        if matches!(element, Element::Comment(data) if data.len() > 255) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if let Element::RawOrder(bytes, format) = element {
            if crate::metafile::first_order(bytes) != Some(bytes) {
                return Err(GpiError::INVALID_PARAMETER);
            }
            Metafile::formatted_orders(bytes, format, &mut |_| Ok(()))?;
        }
        if let Element::Orders(e) = element {
            crate::metafile::Metafile::validate_element(e.orders, e.wide_coordinates)?;
        }
        if let Element::PointOrders(bytes) = element {
            if bytes.is_empty() {
                return Err(GpiError::INVALID_PARAMETER);
            }
            Metafile::validate_element(bytes, true)?;
        }
        let active = self.open.map_or(0, |open| 1u16 << open);
        self.check_element_calls(&element, active, &mut 0, false)?;
        self.record_prepared(|segments, retain, visible| {
            if retain {
                segments.check_retained_format(element)?;
            }
            if visible {
                draw(segments)?;
            }
            Ok(retain.then_some(element))
        })
    }

    fn retained_bitmap(&self, handle: u32) -> Option<&'a Bitmap<'a>> {
        self.segments.iter().flatten()
            .flat_map(Segment::elements)
            .flat_map(element_members)
            .find_map(|element| match *element {
                Element::WorldBltFromBitmap(_, SegmentBitmap(bitmap))
                    if core::ptr::from_ref(bitmap).addr() == handle as usize => Some(bitmap),
                _ => None,
            })
    }

    fn draw_bitmap_order(&self, command: WorldBltOrder, ps: &mut crate::Gpi<'_>) -> GpiResult<()> {
        let handle = command.bitmap_handle();
        let bitmap = self.retained_bitmap(handle)
            .or_else(|| ps.bitmap_for_wire_handle(handle))
            .ok_or(GpiError::INVALID_HANDLE)?;
        command.draw(ps, Some(bitmap))
    }

    fn open_format(&self) -> Option<CoordinateFormat> {
        self.open.map(|slot| self.segments[slot].as_ref().unwrap().format)
    }

    fn check_retained_format(&self, element: Element<'_>) -> GpiResult<()> {
        if self.open_format() == Some(CoordinateFormat::PcShort) {
            emit_element_bytes(element, Some(CoordinateFormat::PcShort), false, &mut |_| true)?;
        }
        Ok(())
    }

    fn record_prepared(
        &mut self,
        prepare: impl FnOnce(&Self, bool, bool) -> GpiResult<Option<Element<'a>>>,
    ) -> GpiResult<bool> {
        self.record_prepared_with_retention(false, prepare)
    }

    fn record_prepared_with_retention(
        &mut self, retain_control: bool,
        prepare: impl FnOnce(&Self, bool, bool) -> GpiResult<Option<Element<'a>>>,
    ) -> GpiResult<bool> {
        let Some(slot) = self.open else {
            prepare(self, false, true)?;
            return Ok(true);
        };
        let segment = self.segments[slot].as_ref().unwrap();
        segment.check_decoded()?;
        let chained = segment.attrs & SegmentAttr::Chained.mask() != 0;
        let retain = retain_control || !chained || self.draw.retains();
        let visible =
            chained && self.draw.draws() && segment.attrs & SegmentAttr::Visible.mask() != 0;
        if retain {
            if let Some(bracket) = &self.bracket {
                if bracket.elements.as_ref().is_none_or(|elements| bracket.used == elements.len()) {
                    return Err(GpiError::CAPACITY);
                }
            } else {
                self.check_element_insertion(segment)?;
            }
        }
        if let Some(element) = prepare(self, retain, visible)? {
            if let Some(bracket) = &mut self.bracket {
                bracket.elements.as_mut().unwrap()[bracket.used] = element;
                bracket.used += 1;
                return Ok(visible);
            }
            let segment = self.segments[slot].as_mut().unwrap();
            match self.edit {
                EditMode::Insert => {
                    segment.insert(self.pointer, element)?;
                    self.pointer += 1;
                }
                EditMode::Replace => segment.elements[self.pointer - 1] = element,
            }
            segment.native_bytes = None;
            self.segment_offset = None;
        }
        Ok(visible)
    }

    fn check_element_insertion(&self, segment: &Segment<'_>) -> GpiResult<()> {
        match self.edit {
            EditMode::Replace if self.pointer == 0 => Err(GpiError::INVALID_PARAMETER),
            EditMode::Insert if segment.len == ELEMENT_CAPACITY => Err(GpiError::STACK_OVERFLOW),
            _ => Ok(()),
        }
    }

    /// Move the element pointer. Positions run from `0` (header) through
    /// `element_count`.
    pub fn set_element_pointer(&mut self, position: i32) -> GpiResult<()> {
        let len = self.open_len()?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.pointer = position.clamp(0, len as i32) as usize;
        self.segment_offset = None;
        Ok(())
    }

    pub fn offset_element_pointer(&mut self, offset: i32) -> GpiResult<()> {
        if self.open.is_none() {
            return Ok(());
        }
        self.set_element_pointer((self.pointer as i32).saturating_add(offset))
    }

    pub fn query_element(&self) -> GpiResult<Element<'a>> {
        let pointer = self.query_element_pointer()?;
        let i = self.open.unwrap();
        let segment = self.segments[i].as_ref().unwrap();
        pointer
            .checked_sub(1)
            .and_then(|i| segment.elements().get(i))
            .copied()
            .ok_or(GpiError::INVALID_PARAMETER)
    }

    pub fn query_element_type(&self, description: &mut [u8]) -> GpiResult<(i32, usize)> {
        let (kind, text, length) = self.query_element_info()?;
        if !description.is_empty() {
            let n = text.len().min(description.len() - 1);
            description[..n].copy_from_slice(&text[..n]);
            description[n] = 0;
        }
        Ok((kind, length))
    }

    pub fn query_element_info(&self) -> GpiResult<(i32, &'a [u8], usize)> {
        let element = self.query_element()?;
        let target = self.element_query_format(element);
        let encoded_size = if target.is_some() {
            let mut size = 0;
            emit_element_bytes(element, target, false, &mut |bytes| {
                size += bytes.len();
                true
            })?;
            Some(size)
        } else {
            None
        };
        if let Element::Group(group) = element {
            return Ok((group.kind, group.description, encoded_size.ok_or(GpiError::INVALID_HANDLE)?));
        }
        if let Element::Orders(element) = element {
            let text = element.description.split(|&byte| byte == 0).next().unwrap_or_default();
            return Ok((element.kind, text, encoded_size.unwrap_or(element.orders.len())));
        }
        let mut buffer = [0; 257];
        let (bytes, _) = element_bytes(element, &mut buffer)?;
        let opcode = *bytes.first().ok_or(GpiError::INVALID_PARAMETER)?;
        let kind = match opcode {
            _ if matches!(element, Element::Call { .. }) => 0x07,
            0xfe => u16::from_be_bytes([opcode, *bytes.get(1).ok_or(GpiError::INVALID_PARAMETER)?]),
            _ => u16::from(opcode),
        };
        Ok((i32::from(kind), &[], encoded_size.unwrap_or(bytes.len())))
    }

    fn element_query_format(&self, element: Element<'_>) -> Option<CoordinateFormat> {
        let format = self.open_format();
        format.filter(|&format| format == CoordinateFormat::PcShort || matches!(element, Element::Group(_)))
    }

    pub fn query_element_bytes(&self, offset: usize, out: &mut [u8]) -> GpiResult<usize> {
        self.query_element_into(offset, out.len(), |index, bytes| {
            out[index..index + bytes.len()].copy_from_slice(bytes);
        })
    }

    pub fn query_element_into(
        &self, offset: usize, capacity: usize, mut emit: impl FnMut(usize, &[u8]),
    ) -> GpiResult<usize> {
        let element = self.query_element()?;
        let target = self.element_query_format(element);
        let mut skip = offset;
        let mut written = 0;
        emit_element_bytes(element, target, false, &mut |bytes| {
            write_element_chunk(bytes, &mut skip, &mut written, capacity, &mut emit)
        })?;
        if skip != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(written)
    }

    pub fn with_element_bytes<T>(&self, read: impl FnOnce(&[u8]) -> GpiResult<T>) -> GpiResult<T> {
        let mut buffer = [0; 257];
        let (bytes, _) = element_bytes(self.query_element()?, &mut buffer)?;
        read(bytes)
    }

    /// Length of the retained GOCA orders in the segment's native format.
    pub fn segment_data_len(&self, id: u32) -> GpiResult<usize> {
        self.find(id)?.native_len()
    }

    /// PMGPI measures the byte stream relative to the original header boundary,
    /// including when a byte edit has shortened the header itself.
    pub fn native_segment_length(&self, id: u32) -> GpiResult<i32> {
        let length = i64::try_from(self.find(id)?.wire_len()?).map_err(|_| GpiError::CAPACITY)?;
        i32::try_from(length - i64::from(SEGMENT_HEADER_BYTES)).map_err(|_| GpiError::CAPACITY)
    }

    fn segment_for_byte_editing(&self) -> GpiResult<&Segment<'a>> {
        let slot = self.open.ok_or(GpiError::INVALID_HANDLE)?;
        let segment = self.segments[slot].as_ref().unwrap();
        if segment.attrs & SegmentAttr::Chained.mask() != 0 && self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(segment)
    }

    /// Set the byte cursor independently of the current element number.
    pub fn set_segment_offset(&mut self, offset: i32) -> GpiResult<()> {
        let segment = self.segment_for_byte_editing()?;
        let absolute = absolute_segment_offset(offset)?;
        if absolute > segment.header_len && absolute > segment.wire_len()? {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.segment_offset = Some(offset);
        Ok(())
    }

    /// Read the byte cursor, or the start of the element selected by element editing.
    pub fn query_segment_offset(&self) -> GpiResult<i32> {
        let segment = self.segment_for_byte_editing()?;
        if let Some(offset) = self.segment_offset {
            return Ok(offset);
        }
        let Some(count) = self.pointer.checked_sub(1) else {
            return Ok(-SEGMENT_HEADER_BYTES);
        };
        i32::try_from(segment.encoded_prefix_len(count)?).map_err(|_| GpiError::CAPACITY)
    }

    /// Edit bytes at the cursor. A header edit stages the header and payload,
    /// while an edit starting in the payload stages only the payload.
    pub fn edit_segment_bytes(
        &mut self, edit: SegmentByteEdit<'_>, storage: &mut Option<&'a mut [u8]>,
    ) -> GpiResult<()> {
        self.check_element_bracket()?;
        let segment = self.segment_for_byte_editing()?;
        let cursor = self.query_segment_offset()?;
        let base = if cursor < 0 { 0 } else { HEADER_LEN };
        let offset = absolute_segment_offset(cursor)? - base;
        let length = segment.wire_len()?.checked_sub(base).ok_or(GpiError::INVALID_PARAMETER)?;
        let output = storage.as_deref_mut().ok_or(GpiError::CAPACITY)?;
        let edited = match edit {
            SegmentByteEdit::Insert(bytes) if offset <= length => {
                length.checked_add(bytes.len()).ok_or(GpiError::CAPACITY)?
            }
            SegmentByteEdit::Delete(count) if offset < length => length - count.min(length - offset),
            SegmentByteEdit::Write(bytes) if offset < length && bytes.len() <= length - offset => length,
            _ => return Err(GpiError::INVALID_PARAMETER),
        };
        if output.len() < length.max(edited) {
            return Err(GpiError::CAPACITY);
        }
        segment.read_wire(base, &mut output[..length])?;
        match edit {
            SegmentByteEdit::Insert(bytes) => {
                output.copy_within(offset..length, offset + bytes.len());
                output[offset..offset + bytes.len()].copy_from_slice(bytes);
            }
            SegmentByteEdit::Delete(_) => output.copy_within(offset + length - edited..length, offset),
            SegmentByteEdit::Write(bytes) => output[offset..offset + bytes.len()].copy_from_slice(bytes),
        }
        self.commit_byte_edit(self.open.unwrap(), edited, storage, cursor, base == 0);
        Ok(())
    }

    /// Copy bytes over an existing destination range, including overlapping ranges
    /// of the same segment. Return the number of source bytes available to copy.
    pub fn move_segment_bytes(
        &mut self, source: (u32, i32), destination: (u32, i32), count: usize,
        storage: &mut Option<&'a mut [u8]>,
    ) -> GpiResult<usize> {
        self.check_element_bracket()?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let from = self.find(source.0)?;
        let slot = self.lookup(destination.0).ok_or(GpiError::INVALID_HANDLE)?;
        let to = self.segments[slot].as_ref().unwrap();
        let from_at = absolute_segment_offset(source.1)?;
        let to_at = absolute_segment_offset(destination.1)?;
        let from_len = from.wire_len()?;
        let to_len = to.wire_len()?;
        if from_at >= from_len || to_at >= to_len {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let count = count.min(from_len - from_at);
        if count > to_len - to_at {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let cursor = if self.open == Some(slot) { self.query_segment_offset()? } else { 0 };
        let base = if destination.1 < 0 { 0 } else { HEADER_LEN };
        let length = to_len - base;
        let offset = to_at - base;
        let output = storage.as_deref_mut().ok_or(GpiError::CAPACITY)?;
        if output.len() < length {
            return Err(GpiError::CAPACITY);
        }
        to.read_wire(base, &mut output[..length])?;
        from.read_wire(from_at, &mut output[offset..offset + count])?;
        self.commit_byte_edit(slot, length, storage, cursor, base == 0);
        Ok(count)
    }

    fn commit_byte_edit(
        &mut self, slot: usize, length: usize, storage: &mut Option<&'a mut [u8]>, offset: i32, includes_header: bool,
    ) {
        let bytes = &storage.take().unwrap()[..length];
        let segment = self.segments[slot].as_mut().unwrap();
        let was_chained = segment.attrs & SegmentAttr::Chained.mask() != 0;
        let payload = if includes_header {
            let (header, payload) = bytes.split_at(bytes.len().min(HEADER_LEN));
            segment.replace_header(header);
            payload
        } else {
            bytes
        };
        segment.replace_native_bytes(payload);
        let is_chained = segment.attrs & SegmentAttr::Chained.mask() != 0;
        if self.open == Some(slot) {
            if segment.decode_error.is_none() {
                self.pointer = self.pointer.min(segment.len);
            }
            self.segment_offset = Some(offset);
        }
        if was_chained != is_chained {
            if is_chained {
                self.append_chain(slot);
            } else {
                self.unlink(slot);
            }
        }
    }

    /// Read bytes of a closed segment, converting to the requested coordinate format.
    /// None selects the segment's native coordinate format.
    pub fn get_data(
        &self,
        id: u32,
        offset: &mut usize,
        format: &mut Option<CoordinateFormat>,
        out: &mut [u8],
    ) -> GpiResult<usize> {
        self.get_data_into(id, offset, format, out.len(), |index, bytes| {
            out[index..index + bytes.len()].copy_from_slice(bytes);
        })
    }

    /// Emit consecutive chunks to caller-owned storage, up to capacity bytes.
    pub fn get_data_into(
        &self,
        id: u32,
        offset: &mut usize,
        format: &mut Option<CoordinateFormat>,
        capacity: usize,
        emit: impl FnMut(usize, &[u8]),
    ) -> GpiResult<usize> {
        let segment = self.find(id)?;
        if self.open_segment() == Some(id) || segment.header_len < HEADER_LEN {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let target = format.unwrap_or(segment.format);
        let written = segment.read_encoded(*offset, target, capacity, emit)?;
        *offset += written;
        *format = Some(target);
        Ok(written)
    }

    /// Search forward, starting immediately after the current element.
    pub fn set_element_pointer_at_label(&mut self, label: u32) -> GpiResult<()> {
        self.check_element_bracket()?;
        let slot = self.open.ok_or(GpiError::INVALID_HANDLE)?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let segment = self.segments[slot].as_ref().unwrap();
        segment.check_decoded()?;
        let remaining = &segment.elements()[self.pointer..];
        let offset = remaining
            .iter()
            .position(|element| *element == Element::Label(label))
            .ok_or(GpiError::INVALID_PARAMETER)?;
        self.pointer += offset + 1;
        self.segment_offset = None;
        Ok(())
    }

    /// Delete the element at the pointer and move the pointer to the
    /// preceding element. Requires an open segment in retain mode.
    pub fn delete_element(&mut self) -> GpiResult<Element<'a>> {
        let len = self.open_len()?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.pointer == 0 || self.pointer > len {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let slot = self.open.unwrap();
        let removed = self.segments[slot]
            .as_mut()
            .unwrap()
            .remove(self.pointer - 1);
        self.segments[slot].as_mut().unwrap().native_bytes = None;
        self.pointer -= 1;
        self.segment_offset = None;
        Ok(removed)
    }

    pub fn delete_element_range(&mut self, first: i32, last: i32) -> GpiResult<()> {
        self.check_element_bracket()?;
        let slot = self.open.ok_or(GpiError::INVALID_HANDLE)?;
        if self.draw != DrawMode::Retain {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let s = self.segments[slot].as_mut().unwrap();
        s.check_decoded()?;
        if s.len == 0 {
            return Ok(());
        }
        let start = first.clamp(1, s.len as i32) as usize - 1;
        let end = last.clamp(1, s.len as i32) as usize;
        if end <= start {
            return Err(GpiError::INVALID_PARAMETER);
        }
        s.elements.copy_within(end..s.len, start);
        s.len -= end - start;
        s.native_bytes = None;
        self.pointer = start;
        self.segment_offset = None;
        Ok(())
    }

    pub fn delete_between_labels(&mut self, first: u32, last: u32) -> GpiResult<()> {
        let original = self.pointer;
        let original_offset = self.segment_offset;
        self.set_element_pointer_at_label(first)?;
        let start = self.pointer;
        if let Err(e) = self.set_element_pointer_at_label(last) {
            self.pointer = original;
            self.segment_offset = original_offset;
            return Err(e);
        }
        let end = self.pointer;
        self.pointer = start;
        if end > start + 1 {
            self.delete_element_range(start as i32 + 1, end as i32 - 1)?;
        }
        Ok(())
    }

    pub fn edit_element(&mut self, edit: ElementEdit) -> GpiResult<()> {
        match edit {
            ElementEdit::SetPointer(position) => self.set_element_pointer(position),
            ElementEdit::OffsetPointer(delta) => self.offset_element_pointer(delta),
            ElementEdit::Delete => {
                if self.query_element_pointer()? == 0 {
                    return Ok(());
                }
                self.delete_element().map(|_| ())
            }
            ElementEdit::DeleteRange(first, last) => {
                self.query_element_pointer()?;
                let (first, last) = (first.min(last), first.max(last));
                if last <= 0 || first > self.open_len()? as i32 {
                    return self.set_element_pointer(0);
                }
                self.delete_element_range(first, last)
            }
            ElementEdit::Label(label) => self.record(Element::Label(label)).map(|_| ()),
            ElementEdit::SeekLabel(label) => self.set_element_pointer_at_label(label),
            ElementEdit::DeleteBetweenLabels(first, last) => self.delete_between_labels(first, last),
            ElementEdit::EndProlog | ElementEdit::Noop => {
                let bytes: &[u8] = match edit {
                    ElementEdit::EndProlog => &[0x3e, 0],
                    _ => &[0],
                };
                let format = self.open_format().unwrap_or(CoordinateFormat::PcShort);
                self.record(Element::RawOrder(bytes, format)).map(|_| ())
            }
        }
    }

    pub fn segment_names(&self, first: u32, last: u32) -> impl Iterator<Item = u32> {
        let range = first..=last.max(first);
        let mut names = [0; SEGMENT_CAPACITY];
        let mut count = 0;
        for segment in self.segments.iter().flatten() {
            if segment.id != 0 && range.contains(&segment.id) {
                names[count] = segment.id;
                count += 1;
            }
        }
        names[..count].sort_unstable();
        names.into_iter().take(count)
    }

    pub fn delete_segments(&mut self, first: u32, last: u32) -> GpiResult<()> {
        if first == 0 || last == 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.delete_named_segments(first, last)
    }

    fn delete_named_segments(&mut self, first: u32, last: u32) -> GpiResult<()> {
        for id in self.segment_names(first, last) {
            self.delete_segment(id)?;
        }
        Ok(())
    }

    /// Delete a segment. An open segment is closed first.
    pub fn delete_segment(&mut self, id: u32) -> GpiResult<()> {
        let index = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        if self.open == Some(index) {
            self.close()?;
        }
        self.unlink(index);
        self.segments[index] = None;
        Ok(())
    }

    /// Replay the segment through `target` in element order.
    pub fn draw_segment<T: SegmentTarget>(&self, id: u32, target: &mut T) -> GpiResult<()> {
        target.interruptible_draw(|target| {
            let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
            target.begin_segment_draw(self)?;
            self.replay(slot, target, 0, false, false, false)?;
            target.end_segment_draw(self)
        })
    }

    /// Return the total matching tags, padding each recorded segment/tag path to max_depth.
    pub fn correlate_segment(
        &self,
        id: u32,
        selection: i32,
        center: Point,
        max_hits: usize,
        max_depth: usize,
        output: &mut [[i32; 2]],
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<usize> {
        if id == 0 || id > i32::MAX as u32 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        self.correlate_slots(&[slot], selection, center, max_hits, max_depth, output, ps)
    }

    pub fn correlate_chain(
        &self,
        selection: i32,
        center: Point,
        max_hits: usize,
        max_depth: usize,
        output: &mut [[i32; 2]],
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<usize> {
        self.correlate_slots(
            &self.chain[..self.chained],
            selection,
            center,
            max_hits,
            max_depth,
            output,
            ps,
        )
    }

    pub fn correlate_from(
        &self,
        first: u32,
        last: u32,
        selection: i32,
        center: Point,
        max_hits: usize,
        max_depth: usize,
        output: &mut [[i32; 2]],
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<usize> {
        if first == 0 || last == 0 || first > i32::MAX as u32 || last > i32::MAX as u32 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let slots = &self.chain[self.chain_position(first)?..self.chained];
        let count = slots
            .iter()
            .position(|&slot| self.segments[slot].as_ref().unwrap().id == last)
            .map_or(slots.len(), |pos| pos + 1);
        self.correlate_slots(
            &slots[..count],
            selection,
            center,
            max_hits,
            max_depth,
            output,
            ps,
        )
    }

    fn correlate_slots(
        &self,
        slots: &[usize],
        selection: i32,
        center: Point,
        max_hits: usize,
        max_depth: usize,
        output: &mut [[i32; 2]],
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<usize> {
        if ps.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        if !(0..=1).contains(&selection)
            || max_depth == 0
            || max_hits > output.len() / max_depth
            || ps.path.capturing()
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let mut pick = PickOutput {
            rows: output[..max_hits * max_depth].chunks_exact_mut(max_depth),
            path: [[0; 2]; SEGMENT_CAPACITY],
            stack: [PickFrame::default(); SEGMENT_CAPACITY],
            list: SegmentPicks::new(),
            required: if selection == 0 {
                SegmentAttr::Visible.mask() | SegmentAttr::Detectable.mask()
            } else {
                0
            },
            total: 0,
        };
        let saved = ps.state;
        let result = (|| {
            ps.set_pick_aperture_position(center)?;
            let clip = ps.active_device_clip()
                .intersection(ps.device_aperture()?)
                .unwrap_or_default();
            for &slot in slots {
                if self.segments[slot].as_ref().unwrap().id == 0 {
                    break;
                }
                ps.state = saved;
                ps.state.clip = clip;
                ps.state.clip_default = false;
                ps.picking = Some(false);
                ps.with_attribute_frame(false, |ps| self.pick_segment(slot, 0, 0, &mut pick, ps))?;
            }
            Ok(pick.total)
        })();
        ps.state = saved;
        ps.picking = None;
        if result.is_ok() {
            ps.segment_picks = Some(pick.list);
        }
        result
    }

    fn pick_segment(
        &self,
        slot: usize,
        active: u16,
        inherited: u16,
        pick: &mut PickOutput<'_>,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        let view = self.segments[slot].as_ref().unwrap().view;
        ps.with_segment_view(view, |ps| self.pick_segment_elements(slot, active, inherited, pick, ps))
    }

    fn pick_segment_elements(
        &self,
        slot: usize,
        active: u16,
        inherited: u16,
        pick: &mut PickOutput<'_>,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        let bit = 1u16 << slot;
        if active & bit != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let segment = self.segments[slot].as_ref().unwrap();
        if (segment.attrs | inherited) & pick.required != pick.required {
            return Ok(());
        }
        segment.check_decoded()?;
        let mut inherited = inherited;
        for (propagate, attr) in [
            (SegmentAttr::PropVisible, SegmentAttr::Visible),
            (SegmentAttr::PropDetectable, SegmentAttr::Detectable),
        ] {
            if segment.attrs & propagate.mask() != 0 {
                inherited |= attr.mask();
            }
        }
        let depth = active.count_ones() as usize;
        let mut hits = PickHits {
            tags: [0; ELEMENT_CAPACITY],
            count: 0,
        };
        let mut collect = |ps: &mut crate::Gpi<'_>, pick: &mut PickOutput<'_>, offset| -> GpiResult<()> {
            if ps.picking == Some(true) {
                ps.picking = Some(false);
                let tag = ps.tag();
                if hits.record(tag)? {
                    pick.path[depth] = [segment.id as i32, tag];
                    pick.record(depth, offset)?;
                }
            }
            Ok(())
        };
        let visit_call = |call: CallOrder, ps: &mut crate::Gpi<'_>, pick: &mut PickOutput<'_>, offset| {
            let child = self.callable_slot(call.id)?;
            let parent_tag = ps.state.tag;
            pick.path[depth] = [segment.id as i32, parent_tag];
            pick.stack[depth] = PickFrame { offset, tag: parent_tag };
            ps.with_segment_call(call.matrix, call.mode, |ps| {
                ps.with_attribute_frame(true, |ps| self.pick_segment(child, active | bit, inherited, pick, ps))
            })
        };

        if active == 0 {
            ps.state.tag = 0;
        }
        ps.state.model = segment.transform.then(ps.state.model)?;
        let mut position = Some(0usize);
        let mut native = segment.native_bytes;
        for outer in segment.elements() {
            let group_prefix = match *outer {
                Element::Group(group) => native.and_then(crate::metafile::first_order)
                    .map_or(6 + group.description.len(), <[u8]>::len),
                _ => 0,
            };
            let mut cursor = position.map(|pos| pos + group_prefix);
            for element in element_members(outer) {
                let offset = cursor.unwrap_or_default() as u16;
                match *element {
                    Element::Call { id, matrix, mode } => {
                        let offset = cursor.map_or(0, |pos| (pos + if group_prefix == 0 && native.is_none() { 6 } else { 0 }) as u16);
                        visit_call(CallOrder { id, matrix, mode }, ps, pick, offset)?;
                    }
                    Element::Orders(raw) => {
                        Metafile::orders(raw.orders, raw.wide_coordinates, &mut |order| {
                            order.draw(ps)?;
                            collect(ps, pick, offset)
                        })?;
                    }
                    Element::Group(ElementGroup { content: GroupContent::Imported(bytes, format), .. }) => {
                        segment_orders_at(bytes, format, segment.from_metafile, |at, order| {
                            let offset = cursor.map_or(0, |base| (base + at) as u16);
                            match order {
                                SegmentOrder::Call(call) => visit_call(call, ps, pick, offset),
                                SegmentOrder::BitmapBlt(command) => {
                                    self.draw_bitmap_order(command, ps)?;
                                    collect(ps, pick, offset)
                                }
                                SegmentOrder::Draw(order) => {
                                    order.draw(ps)?;
                                    collect(ps, pick, offset)
                                }
                            }
                        })?;
                    }
                    Element::WorldBlt(command) if command.bitmap_handle() != 0 => {
                        self.draw_bitmap_order(command, ps)?;
                        collect(ps, pick, offset)?;
                    }
                    Element::RawOrder(bytes, format) if segment.from_metafile => {
                        Metafile::retained_orders(bytes, format, &mut |order| {
                            order.draw(ps)?;
                            collect(ps, pick, offset)
                        })?;
                    }
                    _ => {
                        emit_elements(ps, core::slice::from_ref(element), MatrixLf::IDENTITY)?;
                        collect(ps, pick, offset)?;
                    }
                }
                if group_prefix != 0 && !core::ptr::eq(outer, element) {
                    cursor = cursor.zip(pick_wire_length(*element, segment.format, false)).map(|(pos, size)| pos + size);
                }
            }
            let length = if let Some(bytes) = native {
                let (_, length) = decode_segment_element(bytes, segment.format, segment.from_metafile)?;
                native = Some(&bytes[length..]);
                Some(length)
            } else {
                pick_wire_length(*outer, segment.format, true)
            };
            position = position.zip(length).map(|(pos, size)| pos + size);
        }
        Ok(())
    }

    /// Draw an instance with a temporary model matrix. The caller's model
    /// transformation is restored even if an element fails.
    pub fn call_segment_matrix(
        &self,
        id: u32,
        elements: &[i32],
        mode: MatrixMode,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        let active = self.open.map_or(0, |open| 1u16 << open);
        self.check_calls(slot, active, &mut 0)?;
        self.play_call(id, MatrixLf::from_elements(elements)?, mode, ps, 0, false, false)
    }

    pub fn record_segment_call(
        &mut self,
        id: u32,
        elements: &[i32],
        mode: MatrixMode,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        self.record_segment_call_status(id, elements, mode, ps).map(|_| ())
    }

    pub fn record_segment_call_status(
        &mut self,
        id: u32,
        elements: &[i32],
        mode: MatrixMode,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<i32> {
        if ps.is_micro() {
            return Err(GpiError::UNSUPPORTED);
        }
        let matrix = MatrixLf::from_elements(elements)?;
        let mut status = 1;
        self.record_with(Element::Call { id, matrix, mode }, |segments| {
            status = ps.draw_status_with_picks(false, |ps| {
                segments.play_call(id, matrix, mode, ps, 0, false, false)
            })?;
            Ok(())
        })?;
        Ok(status)
    }

    fn play_call(
        &self, id: u32, matrix: MatrixLf, mode: MatrixMode, ps: &mut crate::Gpi<'_>,
        active: u16, dynamic: bool, force_visible: bool,
    ) -> GpiResult<()> {
        if ps.is_micro() {
            return Err(GpiError::UNSUPPORTED);
        }
        let slot = self.callable_slot(id)?;
        ps.with_segment_call(matrix, mode, |ps| {
            let direct_pick = if ps.direct_pick.as_ref().is_some_and(|pick| pick.collect_tags) {
                ps.direct_pick.take()
            } else {
                None
            };
            let result = self.replay(slot, ps, active, dynamic, force_visible, true);
            if direct_pick.is_some() {
                ps.direct_pick = direct_pick;
            }
            result
        })
    }

    fn callable_slot(&self, id: u32) -> GpiResult<usize> {
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        let segment = self.segments[slot].as_ref().unwrap();
        if segment.attrs & SegmentAttr::Chained.mask() != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(slot)
    }

    fn draw_imported_group(
        &self, bytes: &[u8], format: CoordinateFormat, ps: &mut crate::Gpi<'_>,
        active: u16, dynamic: bool, force_visible: bool, visible: bool, retained_metafile: bool,
    ) -> GpiResult<()> {
        segment_orders_at(bytes, format, retained_metafile, |_, order| {
            ps.check_drawing()?;
            match order {
                SegmentOrder::Call(CallOrder { id, matrix, mode }) => {
                    self.play_call(id, matrix, mode, ps, active, dynamic, force_visible)
                }
                SegmentOrder::BitmapBlt(command) => self.draw_bitmap_order(command, ps),
                SegmentOrder::Draw(order) => order.draw_with_visibility(ps, visible),
            }
        })
    }

    pub fn remove_dynamics(
        &mut self,
        first: u32,
        last: u32,
        ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        self.check_element_bracket()?;
        if ps.path.capturing()
            || first == 0
            || last == 0
            || first > i32::MAX as u32
            || last > i32::MAX as u32
        {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.dynamic_range = Some((first, last));
        self.remove_drawn_dynamics(self.dynamic_range, ps)?;
        ps.reset_segment_primitives();
        Ok(())
    }

    fn remove_drawn_dynamics(
        &self, range: Option<(u32, u32)>, ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        if !ps.display_enabled {
            return Ok(());
        }
        let interruptible = core::mem::replace(&mut ps.interruptible, false);
        let saved = ps.state;
        let result = self.remove_drawn_dynamics_uninterruptible(range, ps);
        ps.state = saved;
        ps.interruptible = interruptible;
        result
    }

    fn remove_drawn_dynamics_uninterruptible(
        &self, range: Option<(u32, u32)>, ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        for &slot in self.dynamic_slots(range) {
            let segment = self.segments[slot].as_ref().unwrap();
            if segment.drawn_start.get()
                .is_some_and(|start| start.erase_generation == ps.erase_generation)
            {
                segment.check_decoded()?;
                if segment.attrs & SegmentAttr::FastChain.mask() == 0 {
                    ps.reset_segment_primitives();
                }
                let visible = segment.attrs & SegmentAttr::Visible.mask() != 0;
                ps.draw_segment_elements(
                    self, 1 << slot, segment.id, segment.elements(), segment.transform, segment.view, true,
                    segment.attrs & SegmentAttr::PropVisible.mask() != 0, false, visible,
                )?;
                if visible {
                    segment.drawn_start.set(None);
                }
            }
        }
        Ok(())
    }

    pub fn draw_dynamics(&self, ps: &mut crate::Gpi<'_>) -> GpiResult<()> {
        if ps.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        ps.interruptible_draw(|ps| {
            self.check_element_bracket()?;
            if ps.path.capturing() {
                return Err(GpiError::INVALID_PARAMETER);
            }
            self.draw_dynamic_range(self.dynamic_range, ps)?;
            ps.reset_segment_primitives();
            Ok(())
        })
    }

    fn draw_dynamic_range(
        &self, range: Option<(u32, u32)>, ps: &mut crate::Gpi<'_>,
    ) -> GpiResult<()> {
        for &slot in self.dynamic_slots(range) {
            let segment = self.segments[slot].as_ref().unwrap();
            if segment.attrs & SegmentAttr::Dynamic.mask() != 0 {
                self.replay(slot, ps, 0, true, false, false)?;
            }
        }
        Ok(())
    }

    fn dynamic_slots(&self, range: Option<(u32, u32)>) -> &[usize] {
        let Some((first, last)) = range else { return &self.chain[..self.chained]; };
        let Ok(start) = self.chain_position(first) else { return &[]; };
        let end = self.chain_position(last).ok()
            .filter(|&position| position >= start)
            .map_or(self.chained, |position| position + 1);
        &self.chain[start..end]
    }

    pub fn draw_chain(&self, target: &mut impl SegmentTarget) -> GpiResult<()> {
        target.interruptible_draw(|target| {
            target.begin_segment_draw(self)?;
            for &slot in &self.chain[..self.chained] {
                let segment = self.segments[slot].as_ref().unwrap();
                if segment.attrs & SegmentAttr::Dynamic.mask() == 0 {
                    self.replay(slot, target, 0, false, false, false)?;
                }
            }
            target.end_segment_draw(self)
        })
    }

    pub fn draw_from(
        &self,
        first: u32,
        last: u32,
        target: &mut impl SegmentTarget,
    ) -> GpiResult<()> {
        target.interruptible_draw(|target| {
            let start = self.chain_position(first)?;
            target.begin_segment_draw(self)?;
            for &slot in &self.chain[start..self.chained] {
                let segment = self.segments[slot].as_ref().unwrap();
                if segment.attrs & SegmentAttr::Dynamic.mask() == 0 {
                    self.replay(slot, target, 0, false, false, false)?;
                }
                if segment.id == last {
                    break;
                }
            }
            target.end_segment_draw(self)
        })
    }

    fn chain_position(&self, id: u32) -> GpiResult<usize> {
        let slot = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        self.chain[..self.chained]
            .iter()
            .position(|&s| s == slot)
            .ok_or(GpiError::INVALID_HANDLE)
    }

    /// Move immediately before or after a reference. Before zero means last,
    /// after zero means first (the two ends of the picture chain).
    pub fn set_priority(&mut self, id: u32, reference: u32, after: bool) -> GpiResult<()> {
        let from = self.chain_position(id)?;
        if id == reference {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let insert = if reference == 0 {
            if after {
                0
            } else {
                self.chained
            }
        } else {
            self.chain_position(reference)? + usize::from(after)
        };
        if insert > from {
            self.chain[from..insert].rotate_left(1);
        } else {
            self.chain[insert..=from].rotate_right(1);
        }
        Ok(())
    }

    pub fn query_priority(&self, id: u32, higher: bool) -> GpiResult<Option<u32>> {
        let pos = if id == 0 {
            if higher {
                self.chained.checked_sub(1)
            } else {
                Some(0)
            }
        } else {
            let i = self.chain_position(id)?;
            if higher {
                Some(i + 1)
            } else {
                i.checked_sub(1)
            }
        };
        Ok(pos
            .and_then(|i| self.chain[..self.chained].get(i))
            .map(|&s| self.segments[s].as_ref().unwrap().id))
    }

    fn check_calls(&self, slot: usize, active: u16, checked: &mut u16) -> GpiResult<()> {
        let bit = 1u16 << slot;
        if active & bit != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if *checked & bit == 0 {
            let segment = self.segments[slot].as_ref().unwrap();
            for element in segment.elements() {
                self.check_element_calls(element, active | bit, checked, segment.from_metafile)?;
            }
            *checked |= bit;
        }
        Ok(())
    }

    fn check_element_calls(
        &self, element: &Element<'_>, active: u16, checked: &mut u16, retained_metafile: bool,
    ) -> GpiResult<()> {
        let mut check = |id| {
            let child = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
            self.check_calls(child, active, checked)
        };
        for &member in element_members(element) {
            match member {
                Element::Call { id, .. } => check(id)?,
                Element::Group(ElementGroup { content: GroupContent::Imported(bytes, format), .. }) => {
                    segment_orders_at(bytes, format, retained_metafile, |_, order| {
                        if let SegmentOrder::Call(call) = order { check(call.id)?; }
                        Ok(())
                    })?;
                }
                _ => (),
            }
        }
        Ok(())
    }

    fn replay(
        &self, slot: usize, target: &mut impl SegmentTarget, active: u16,
        dynamic: bool, force_visible: bool, called: bool,
    ) -> GpiResult<()> {
        let bit = 1u16 << slot;
        if active & bit != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let segment = self.segments[slot].as_ref().unwrap();
        let visible = force_visible || segment.attrs & SegmentAttr::Visible.mask() != 0;
        if !visible && !segment.from_metafile && called {
            return Ok(());
        }
        segment.check_decoded().map_err(|error| {
            self.remember_error(segment.id, SegmentErrorContext::Segment, 1, error)
        })?;
        let start = if dynamic && active == 0 {
            target.dynamic_start(segment.attrs & SegmentAttr::FastChain.mask() == 0)
        } else {
            None
        };
        target.draw_segment_elements(
            self, active | bit, segment.id, segment.elements(), segment.transform, segment.view, dynamic,
            force_visible || segment.attrs & SegmentAttr::PropVisible.mask() != 0, called, visible,
        )?;
        if let Some(start) = start {
            segment.drawn_start.set(Some(start));
        }
        Ok(())
    }

    fn lookup(&self, id: u32) -> Option<usize> {
        if id == 0 {
            return None;
        }
        self.segments
            .iter()
            .position(|s| s.as_ref().is_some_and(|s| s.id == id))
    }

    fn find(&self, id: u32) -> GpiResult<&Segment<'a>> {
        let index = self.lookup(id).ok_or(GpiError::INVALID_HANDLE)?;
        Ok(self.segments[index].as_ref().unwrap())
    }

    fn open_len(&self) -> GpiResult<usize> {
        self.check_element_bracket()?;
        let slot = self.open.ok_or(GpiError::INVALID_HANDLE)?;
        let segment = self.segments[slot].as_ref().unwrap();
        segment.check_decoded()?;
        Ok(segment.len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Recorder {
        events: [Option<Element<'static>>; 8],
        colors: [Option<i32>; 4],
        labels: [Option<u32>; 4],
        len: usize,
        color_len: usize,
        label_len: usize,
    }

    impl SegmentTarget for Recorder {
        fn move_to(&mut self, point: Point) -> GpiResult<()> {
            self.events[self.len] = Some(Element::Move(point));
            self.len += 1;
            Ok(())
        }
        fn line_to(&mut self, point: Point) -> GpiResult<()> {
            self.events[self.len] = Some(Element::Line(point));
            self.len += 1;
            Ok(())
        }
        fn pel(&mut self, point: Point) -> GpiResult<()> {
            self.events[self.len] = Some(Element::Pel(point));
            self.len += 1;
            Ok(())
        }
        fn set_color(&mut self, index: i32) -> GpiResult<()> {
            self.colors[self.color_len] = Some(index);
            self.color_len += 1;
            Ok(())
        }
        fn label(&mut self, label: u32) -> GpiResult<()> {
            self.labels[self.label_len] = Some(label);
            self.label_len += 1;
            Ok(())
        }
    }

    #[test]
    fn insert_mode_appends_and_replays_in_order() {
        let mut store = SegmentStore::new();
        store.open(4).unwrap();
        assert!(!store.record(Element::Move(Point::new(1, 2))).unwrap());
        assert!(!store.record(Element::Color(1)).unwrap());
        assert!(!store.record(Element::Line(Point::new(5, 2))).unwrap());
        store.close().unwrap();

        let mut target = Recorder::default();
        store.draw_segment(4, &mut target).unwrap();
        assert_eq!(target.events[0], Some(Element::Move(Point::new(1, 2))));
        assert_eq!(target.events[1], Some(Element::Line(Point::new(5, 2))));
        assert_eq!(target.events[2], None);
        assert_eq!(target.colors[0], Some(1));
    }

    #[test]
    fn replace_mode_overwrites_element_at_pointer() {
        let mut store = SegmentStore::new();
        store.open(1).unwrap();
        store.record(Element::Move(Point::new(0, 0))).unwrap();
        store.record(Element::Line(Point::new(3, 0))).unwrap();
        store.set_edit_mode(EditMode::Replace).unwrap();
        store.set_element_pointer(2).unwrap();
        store.record(Element::Pel(Point::new(3, 1))).unwrap();
        assert_eq!(store.element_pointer(), 2);
        assert_eq!(store.element_count(1), Ok(2));
        store.close().unwrap();

        let mut target = Recorder::default();
        store.draw_segment(1, &mut target).unwrap();
        assert_eq!(target.events[1], Some(Element::Pel(Point::new(3, 1))));
    }

    #[test]
    fn labels_locate_elements_and_deletion_moves_pointer_back() {
        let mut store = SegmentStore::new();
        store.open(2).unwrap();
        store.record(Element::Move(Point::new(0, 0))).unwrap();
        store.record(Element::Label(10)).unwrap();
        store.record(Element::Line(Point::new(4, 4))).unwrap();
        store.set_element_pointer(0).unwrap();
        store.set_element_pointer_at_label(10).unwrap();
        assert_eq!(store.element_pointer(), 2);
        assert_eq!(store.delete_element(), Ok(Element::Label(10)));
        assert_eq!(store.element_pointer(), 1);
        assert!(store.set_element_pointer_at_label(99).is_err());
        assert_eq!(store.element_pointer(), 1);
        store.close().unwrap();

        let mut target = Recorder::default();
        store.draw_segment(2, &mut target).unwrap();
        assert_eq!(target.len, 2);
        assert_eq!(target.labels[0], None);
    }

    #[test]
    fn draw_modes_control_retention_and_existing_segments() {
        let mut store = SegmentStore::new();
        store.set_draw_mode(DrawMode::Draw).unwrap();
        assert!(store.open(3).is_err());
        store.set_initial_segment_attr(SegmentAttr::Dynamic, false);
        store.open(3).unwrap();
        assert!(store.record(Element::Pel(Point::new(1, 1))).unwrap());
        store.close().unwrap();
        assert_eq!(store.element_count(3), Ok(0));
        assert_eq!(store.open(3), Err(GpiError::INVALID_PARAMETER));

        store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
        assert_eq!(store.open(3), Err(GpiError::INVALID_PARAMETER));
        store.set_draw_mode(DrawMode::Retain).unwrap();
        store.open(3).unwrap();
        store.record(Element::Move(Point::new(0, 0))).unwrap();
        assert_eq!(
            store.set_draw_mode(DrawMode::Retain),
            Err(GpiError::INVALID_PARAMETER)
        );
        store.close().unwrap();
        assert_eq!(store.element_count(3), Ok(1));

        store.set_draw_mode(DrawMode::DrawAndRetain).unwrap();
        store.open(5).unwrap();
        assert!(store.record(Element::Pel(Point::new(1, 1))).unwrap());
        store.close().unwrap();
        assert_eq!(store.element_count(5), Ok(1));
    }

    #[test]
    fn deletion_closes_open_segment_and_replay_reports_missing() {
        let mut store = SegmentStore::new();
        store.open(7).unwrap();
        store.record(Element::Line(Point::new(2, 2))).unwrap();
        store.delete_segment(7).unwrap();
        assert_eq!(store.open_segment(), None);
        assert_eq!(store.element_count(7), Err(GpiError::INVALID_HANDLE));
        let mut target = Recorder::default();
        assert_eq!(
            store.draw_segment(7, &mut target),
            Err(GpiError::INVALID_HANDLE)
        );
    }
}

fn element_members<'b, 'a>(element: &'b Element<'a>) -> &'b [Element<'a>] {
    match element {
        Element::Group(ElementGroup { content: GroupContent::Recorded(elements), .. }) => elements,
        _ => core::slice::from_ref(element),
    }
}

fn count_clip_paths(elements: &[Element<'_>]) -> GpiResult<usize> {
    let mut count = 0;
    for member in elements.iter().flat_map(element_members) {
        let (bytes, format) = match *member {
            Element::RawOrder(bytes, format)
            | Element::Group(ElementGroup { content: GroupContent::Imported(bytes, format), .. }) => (bytes, format),
            Element::Orders(order) => (
                order.orders,
                if order.wide_coordinates { CoordinateFormat::PcLong } else { CoordinateFormat::PcShort },
            ),
            _ => continue,
        };
        segment_orders_at(bytes, format, true, |_, order| {
            count += usize::from(matches!(order, SegmentOrder::Draw(Order::Path(PathOrder::Clip(_)))));
            Ok(())
        })?;
    }
    Ok(count)
}

fn draw_data_orders(bytes: &[u8], format: CoordinateFormat, ps: &mut crate::Gpi<'_>) -> GpiResult<()> {
    let mut preview = OrderPreview::new(ps, false);
    Metafile::formatted_orders(bytes, format, &mut |op| preview.advance(op))?;
    Metafile::formatted_orders(bytes, format, &mut |op| op.draw(ps))
}

enum SegmentOrder<'a> {
    Draw(Order<'a>),
    Call(CallOrder),
    BitmapBlt(WorldBltOrder),
}

fn segment_orders<'a>(
    bytes: &'a [u8], format: CoordinateFormat, mut emit: impl FnMut(SegmentOrder<'a>) -> GpiResult<()>,
) -> GpiResult<()> {
    segment_orders_at(bytes, format, false, |_, order| emit(order))
}

fn segment_orders_at<'a>(
    mut bytes: &'a [u8], format: CoordinateFormat, retained_metafile: bool,
    mut emit: impl FnMut(usize, SegmentOrder<'a>) -> GpiResult<()>,
) -> GpiResult<()> {
    let len = bytes.len();
    while !bytes.is_empty() {
        let offset = len - bytes.len();
        let order = crate::metafile::first_order(bytes).ok_or(GpiError::INVALID_PARAMETER)?;
        let used = if let Some((call, used)) = CallOrder::read(bytes, format)? {
            emit(offset, SegmentOrder::Call(call))?;
            used
        } else {
            if order[0] == 0xd6 {
                let command = WorldBltOrder::read_segment(order, format)?;
                if command.bitmap_handle() != 0 {
                    if usize::from(order[1]) == order.len() {
                        return Err(GpiError::INVALID_PARAMETER);
                    }
                    emit(offset, SegmentOrder::BitmapBlt(command))?;
                    bytes = &bytes[order.len()..];
                    continue;
                }
            }
            let mut draw = |order| emit(offset, SegmentOrder::Draw(order));
            if retained_metafile {
                Metafile::retained_orders(order, format, &mut draw)?;
            } else {
                Metafile::formatted_orders(order, format, &mut draw)?;
            }
            order.len()
        };
        bytes = &bytes[used..];
    }
    Ok(())
}

fn pick_wire_length(element: Element<'_>, format: CoordinateFormat, bracket: bool) -> Option<usize> {
    let mut length = 0usize;
    emit_element_bytes(element, Some(format), bracket, &mut |bytes| {
        length += bytes.len();
        true
    }).ok()?;
    Some(length)
}

fn read_group<'a>(
    bytes: &'a [u8], header: &'a [u8], format: CoordinateFormat, retained_metafile: bool,
) -> GpiResult<Option<(ElementGroup<'a>, usize, bool)>> {
    let error = GpiError::INVALID_PARAMETER;
    let kind = i32::from_le_bytes(header.get(2..6).ok_or(error)?.try_into().unwrap());
    let description = header[6..].split(|&byte| byte == 0).next().unwrap_or_default();
    let mut cursor = header.len();
    while let Some(order) = crate::metafile::first_order(&bytes[cursor..]) {
        match order[0] {
            0xd2 | 0xd3 => return Err(error),
            0x49 => {
                if order != [0x49, 0] {
                    return Err(error);
                }
                let orders = &bytes[header.len()..cursor];
                let mut calls = false;
                segment_orders_at(orders, format, retained_metafile, |_, order| {
                    calls |= matches!(order, SegmentOrder::Call(_));
                    Ok(())
                })?;
                return Ok(Some((ElementGroup {
                    kind,
                    description,
                    content: GroupContent::Imported(orders, format),
                }, cursor + order.len(), calls)));
            }
            _ => cursor += order.len(),
        }
    }
    Ok(None)
}

fn decode_segment_element(bytes: &[u8], format: CoordinateFormat, retained_metafile: bool) -> GpiResult<(Element<'_>, usize)> {
    let order = crate::metafile::first_order(bytes).ok_or(GpiError::INVALID_PARAMETER)?;
    if order[0] == 0xd2 {
        let (group, length, _) = read_group(bytes, order, format, retained_metafile)?.ok_or(GpiError::INVALID_PARAMETER)?;
        return Ok((Element::Group(group), length));
    }
    if let Some((CallOrder { id, matrix, mode }, length)) = CallOrder::read(bytes, format)? {
        return Ok((Element::Call { id, matrix, mode }, length));
    }
    let element = match order[0] {
        0x01 => Element::Comment(&order[2..]),
        0xd3 => Element::Label(u32::from_le_bytes(
            order[2..].try_into().map_err(|_| GpiError::INVALID_PARAMETER)?,
        )),
        0x49 => return Err(GpiError::INVALID_PARAMETER),
        _ => {
            if retained_metafile {
                Metafile::retained_orders(order, format, &mut |_| Ok(()))?;
            } else {
                Metafile::formatted_orders(order, format, &mut |_| Ok(()))?;
            }
            Element::RawOrder(order, format)
        }
    };
    Ok((element, order.len()))
}

fn write_element_chunk(
    bytes: &[u8], skip: &mut usize, written: &mut usize, capacity: usize,
    emit: &mut impl FnMut(usize, &[u8]),
) -> bool {
    let ignored = (*skip).min(bytes.len());
    *skip -= ignored;
    let data = &bytes[ignored..];
    let count = data.len().min(capacity - *written);
    if count != 0 {
        emit(*written, &data[..count]);
        *written += count;
    }
    *skip != 0 || *written != capacity
}

fn emit_element_bytes(
    element: Element<'_>, target: Option<CoordinateFormat>, bracket: bool,
    emit: &mut impl FnMut(&[u8]) -> bool,
) -> GpiResult<bool> {
    let mut buffer = [0; 257];
    if let Element::Group(group) = element {
        if bracket {
            let len = 6 + group.description.len();
            buffer[..2].copy_from_slice(&[0xd2, (len - 2) as u8]);
            buffer[2..6].copy_from_slice(&group.kind.to_le_bytes());
            buffer[6..len].copy_from_slice(group.description);
            if !emit(&buffer[..len]) {
                return Ok(false);
            }
        }
        let more = match group.content {
            GroupContent::Recorded(elements) => {
                for &element in elements {
                    if !emit_element_bytes(element, target, false, emit)? {
                        return Ok(false);
                    }
                }
                true
            }
            GroupContent::Imported(bytes, source) => emit_orders(bytes, source, target, emit)?,
        };
        return Ok(more && (!bracket || emit(&[0x49, 0])));
    }
    let (bytes, source) = element_bytes(element, &mut buffer)?;
    if bracket && matches!(element, Element::Call { .. }) {
        return Ok(emit(&[0xd2, 4, 7, 0, 0, 0])
            && emit_orders(bytes, source, target, emit)?
            && emit(&[0x49, 0]));
    }
    emit_orders(bytes, source, target, emit)
}

fn emit_orders(
    mut bytes: &[u8], source: CoordinateFormat, target: Option<CoordinateFormat>,
    emit: &mut impl FnMut(&[u8]) -> bool,
) -> GpiResult<bool> {
    let Some(target) = target else { return Ok(emit(bytes)); };
    while !bytes.is_empty() {
        let order = crate::metafile::first_order(bytes).ok_or(GpiError::INVALID_PARAMETER)?;
        let mut more = true;
        crate::metafile::convert_order(order, source, target, |chunk| {
            if more {
                more = emit(chunk);
            }
        })?;
        if !more {
            return Ok(false);
        }
        bytes = &bytes[order.len()..];
    }
    Ok(true)
}

fn element_bytes<'b>(
    element: Element<'b>,
    buf: &'b mut [u8; 257],
) -> GpiResult<(&'b [u8], CoordinateFormat)> {
    let bytes = match element {
        Element::Orders(e) => {
            return Ok((
                e.orders,
                if e.wide_coordinates {
                    CoordinateFormat::PcLong
                } else {
                    CoordinateFormat::PcShort
                },
            ))
        }
        Element::RawOrder(bytes, format) => return Ok((bytes, format)),
        Element::PointOrders(bytes) => bytes,
        Element::Comment(data) => crate::metafile::comment_order(data, buf)?,
        Element::Tag(tag) => {
            buf[..6].copy_from_slice(&crate::metafile::tag_order(tag));
            &buf[..6]
        }
        e @ (Element::Color(value) | Element::Background(value)) => {
            let op = if matches!(e, Element::Color(_)) { 0xa6 } else { 0xa7 };
            buf[..6].copy_from_slice(&crate::metafile::color_order(op, value)?);
            &buf[..6]
        }
        Element::PreservedColor { index, background } => {
            buf[..6].copy_from_slice(&crate::metafile::color_order(0xe6 | u8::from(background), index)?);
            &buf[..6]
        }
        Element::Mix { mode, background, preserve } => {
            let opcode = 0x0c | u8::from(background) | (u8::from(preserve) << 6);
            buf[..2].copy_from_slice(&[opcode, mode]);
            &buf[..2]
        }
        e @ (Element::LineType(value, preserve) | Element::MarkerSymbol(value, preserve) | Element::MarkerSet(value, preserve)
            | Element::CharacterMode(value, preserve) | Element::CharacterDirection(value, preserve)
            | Element::CharacterSet(value, preserve)) => {
            let opcode = match e {
                Element::LineType(..) => 0x18,
                Element::MarkerSymbol(..) => 0x29,
                Element::CharacterSet(..) => 0x38,
                Element::CharacterMode(..) => 0x39,
                Element::CharacterDirection(..) => 0x3a,
                _ => 0x3c,
            };
            buf[..2].copy_from_slice(&[opcode | (u8::from(preserve) << 6), value]);
            &buf[..2]
        }
        Element::Pattern(value, preserve) => {
            buf[..2].copy_from_slice(&[if preserve { 0x09 } else { 0x28 }, value]);
            &buf[..2]
        }
        Element::LineAttribute(attr, preserve) => {
            let len = crate::metafile::write_line_attribute(attr, preserve, CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::MarkerBox(size, preserve) => {
            let len = crate::metafile::write_marker_box(size, preserve, CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::CharacterBox(size, preserve) => {
            let len = crate::metafile::write_character_box(size, preserve, buf)?;
            &buf[..len]
        }
        Element::PatternSet(value, preserve) => {
            buf[..2].copy_from_slice(&[if preserve { 0x48 } else { 0x08 }, value]);
            &buf[..2]
        }
        Element::PatternReference(point, preserve) => {
            buf[..4].copy_from_slice(&[if preserve { 0xe0 } else { 0xa0 }, 10, 0, 0]);
            buf[4..8].copy_from_slice(&point.x.to_le_bytes());
            buf[8..12].copy_from_slice(&point.y.to_le_bytes());
            &buf[..12]
        }
        Element::Label(id) => {
            buf[..2].copy_from_slice(&[0xd3, 4]);
            buf[2..6].copy_from_slice(&id.to_le_bytes());
            &buf[..6]
        }
        Element::PointArc([through, end]) => {
            arc_order_bytes(buf, 0x86, [through.x, through.y, end.x, end.y])
        }
        Element::ArcParams(crate::arc::ArcParams { p, q, r, s }, preserve) => {
            arc_order_bytes(buf, if preserve { 0x62 } else { 0x22 }, [p, q, r, s])
        }
        Element::WorldBlt(command) => {
            let len = command.write(CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::WorldBltFromBitmap(command, bitmap) => {
            let len = command.with_bitmap_handle(bitmap.0)?.write(CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::Box { diagonal, axes, style } => {
            let command = crate::metafile::BoxOrder { start: None, diagonal, axes, style };
            let len = command.write(CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::Call { id, matrix, mode } => {
            let len = CallOrder { id, matrix, mode }.write(CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::ModelTransform { matrix, mode, preserve } => {
            let opcode = if preserve { 0x64 } else { 0x24 };
            let len = crate::metafile::write_model_transform(opcode, matrix, mode, CoordinateFormat::PcLong, buf)?;
            &buf[..len]
        }
        Element::Pop(count) => {
            let len = usize::from(count) * 2;
            let bytes = buf.get_mut(..len).filter(|bytes| !bytes.is_empty()).ok_or(GpiError::INVALID_PARAMETER)?;
            for order in bytes.chunks_exact_mut(2) {
                order.copy_from_slice(&[0x3f, 0]);
            }
            bytes
        }
        Element::FullArc(style, scale) => {
            use crate::BoxStyle;
            let start = if style == BoxStyle::Frame {
                0
            } else {
                buf[..2].copy_from_slice(&[0x68, if style == BoxStyle::Fill { 0xa0 } else { 0xe0 }]);
                2
            };
            buf[start..start + 2].copy_from_slice(&[0x87, 4]);
            buf[start + 2..start + 6].copy_from_slice(&scale.to_le_bytes());
            if start == 0 {
                &buf[..6]
            } else {
                buf[8..10].copy_from_slice(&[0x60, 0]);
                &buf[..10]
            }
        }
        e @ (Element::Move(p) | Element::PushPosition(p) | Element::Line(p) | Element::Marker(p)
        | Element::CharacterAngle(p, _) | Element::CharacterShear(p, _)) => {
            buf[..2].copy_from_slice(&[
                match e {
                    Element::Move(_) => 0x21,
                    Element::PushPosition(_) => 0x61,
                    Element::CharacterAngle(_, preserve) => 0x34 | (u8::from(preserve) << 6),
                    Element::CharacterShear(_, preserve) => 0x35 | (u8::from(preserve) << 6),
                    Element::Marker(_) => 0xc2,
                    _ => 0x81,
                },
                8,
            ]);
            buf[2..6].copy_from_slice(&p.x.to_le_bytes());
            buf[6..10].copy_from_slice(&p.y.to_le_bytes());
            &buf[..10]
        }
        _ => return Err(GpiError::UNSUPPORTED),
    };
    Ok((bytes, CoordinateFormat::PcLong))
}

fn arc_order_bytes(buf: &mut [u8; 257], opcode: u8, values: [i32; 4]) -> &[u8] {
    buf[..2].copy_from_slice(&[opcode, 16]);
    for (bytes, value) in buf[2..18].chunks_exact_mut(4).zip(values) {
        bytes.copy_from_slice(&value.to_le_bytes());
    }
    &buf[..18]
}

fn emit_elements(
    target: &mut impl SegmentTarget,
    elements: &[Element],
    matrix: MatrixLf,
) -> GpiResult<()> {
    for element in elements {
        match *element {
            Element::Comment(_) => (),
            Element::Group(group) => match group.content {
                GroupContent::Recorded(elements) => emit_elements(target, elements, matrix)?,
                GroupContent::Imported(bytes, format) => target.raw_order(bytes, format, matrix)?,
            },
            Element::Orders(e) => target.graphics_orders(e, matrix)?,
            Element::RawOrder(bytes, format) => target.raw_order(bytes, format, matrix)?,
            Element::PointOrders(bytes) => target.raw_order(bytes, CoordinateFormat::PcLong, matrix)?,
            Element::FullArc(style, scale) => target.full_arc(style, scale, matrix)?,
            Element::WorldBltFromBitmap(command, bitmap) => target.world_blt_from_bitmap(command, bitmap.0, matrix)?,
            Element::PointArc(_) | Element::ArcParams(..) | Element::Marker(_) | Element::Box { .. } | Element::WorldBlt(_)
            | Element::Background(_) | Element::PreservedColor { .. } | Element::Mix { .. } | Element::LineType(..)
            | Element::MarkerSymbol(..) | Element::MarkerSet(..) | Element::ModelTransform { .. }
            | Element::Pattern(..) | Element::PatternSet(..) | Element::PatternReference(..)
            | Element::LineAttribute(..) | Element::MarkerBox(..) | Element::CharacterBox(..)
            | Element::CharacterAngle(..) | Element::CharacterShear(..)
            | Element::CharacterMode(..) | Element::CharacterDirection(..)
            | Element::CharacterSet(..)
            | Element::PushPosition(_) | Element::Pop(_) => {
                let mut buffer = [0; 257];
                let (bytes, format) = element_bytes(*element, &mut buffer)?;
                target.raw_order(bytes, format, matrix)?;
            }
            Element::Move(p) => target.move_to(matrix.convert(p)?)?,
            Element::Line(p) => target.line_to(matrix.convert(p)?)?,
            Element::Pel(p) => target.pel(matrix.convert(p)?)?,
            Element::Color(index) => target.set_color(index)?,
            Element::Tag(tag) => target.set_tag(tag)?,
            Element::Label(label) => target.label(label)?,
            Element::Call { .. } => return Err(GpiError::UNSUPPORTED),
        }
    }
    Ok(())
}

impl crate::Gpi<'_> {
    pub fn open_segment_draw_mode(&self) -> Option<DrawMode> {
        self.open_segment_draw_mode
    }

    /// Set the OS/2 viewing matrix inherited by newly opened segments.
    pub fn set_segment_viewing_transform(&mut self, elements: &[i32], mode: MatrixMode) -> GpiResult<()> {
        if self.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        if self.open_segment_draw_mode.is_some() || mode != MatrixMode::Replace {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.state.segment_view = Some(MatrixLf::from_elements(elements)?);
        Ok(())
    }

    pub fn segment_viewing_transform(&self) -> GpiResult<MatrixLf> {
        if self.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        Ok(self.state.segment_view.unwrap_or(MatrixLf::IDENTITY))
    }

    fn with_segment_view<T>(
        &mut self,
        view: Option<MatrixLf>,
        draw: impl FnOnce(&mut Self) -> GpiResult<T>,
    ) -> GpiResult<T> {
        let Some(view) = view.filter(|&view| view != self.state.view) else {
            return draw(self);
        };
        let old_view = self.state.view;
        let old_limits = self.state.device_limits;
        self.set_viewing_transform(&view.0, MatrixMode::Replace)?;
        let result = draw(self);
        self.state.view = old_view;
        self.state.device_limits = old_limits;
        result
    }

    fn with_segment_call<T>(
        &mut self, matrix: MatrixLf, mode: MatrixMode, draw: impl FnOnce(&mut Self) -> GpiResult<T>,
    ) -> GpiResult<T> {
        let parent_model = self.state.model;
        let parent_position = self.position();
        self.state.model.update(&matrix.0, mode)?;
        self.state.position = Point::default();
        self.state.phase = 0;
        self.state.line_joint = None;
        let result = draw(self);
        self.state.model = parent_model;
        self.state.position = parent_position;
        self.state.phase = 0;
        self.state.line_joint = None;
        result
    }

    fn draw_elements_with(
        &mut self,
        elements: &[Element],
        transform: MatrixLf,
        dynamic: bool,
        called: bool,
        mut emit: impl FnMut(&mut Self, usize, &Element<'_>) -> GpiResult<()>,
    ) -> GpiResult<()> {
        let model = self.state.model;
        let previous_dynamic = self.dynamic_mix;
        self.state.model = transform.then(model)?;
        let boundary_enabled = self.boundary_enabled;
        if dynamic {
            self.boundary_enabled = false;
            self.dynamic_mix = true;
        }
        let result = self.with_attribute_frame(called, |ps| {
            elements.iter().enumerate().try_for_each(|(index, element)| {
                ps.check_drawing()?;
                emit(ps, index, element)
            })
        });
        self.boundary_enabled = boundary_enabled;
        self.state.model = model;
        self.dynamic_mix = previous_dynamic;
        result
    }

    pub fn change_segment(
        &mut self,
        segments: &mut SegmentStore<'_>,
        change: SegmentChange,
    ) -> GpiResult<()> {
        if self.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        if let SegmentChange::Open(id) | SegmentChange::Delete(id) = change {
            if !self.allows_segment_name(id as i32) {
                return Err(GpiError::INVALID_PARAMETER);
            }
        }
        let closes = match change {
            SegmentChange::Close => true,
            SegmentChange::Delete(id) => id != 0 && segments.open_segment() == Some(id),
            SegmentChange::DeleteRange(first, last) => {
                if !self.allows_segment_name_range(first as i32, last as i32) {
                    return Err(GpiError::INVALID_PARAMETER);
                }
                segments.open_segment().is_some_and(|id| id != 0 && (first..=last.max(first)).contains(&id))
            }
            _ => false,
        };
        if self.path.capturing() && (closes || matches!(change, SegmentChange::Open(_) | SegmentChange::DrawingMode(_))) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if closes {
            if !segments.has_open_segment() {
                return Err(GpiError::INVALID_HANDLE);
            }
            let previous = self.state;
            self.set_viewing_transform(&MatrixLf::IDENTITY.0, MatrixMode::Replace)?;
            if let Err(error) = segments.close() {
                self.state = previous;
                return Err(error);
            }
            self.open_segment_draw_mode = None;
        }
        match change {
            SegmentChange::Open(0) if segments.initial_segment_attr(SegmentAttr::Dynamic) => {
                Err(GpiError::INVALID_PARAMETER)
            }
            SegmentChange::Open(id) => {
                let existing = segments.lookup(id);
                let view = existing.map_or(self.state.segment_view, |slot| {
                    segments.segments[slot].as_ref().unwrap().view
                });
                let previous = self.state;
                if let Some(view) = view {
                    self.set_viewing_transform(&view.0, MatrixMode::Replace)?;
                }
                if let Err(error) = segments.open_with_format(id, self.coordinate_format()) {
                    self.state = previous;
                    return Err(error);
                }
                if existing.is_none() {
                    let slot = segments.open.unwrap();
                    segments.segments[slot].as_mut().unwrap().view = Some(self.state.view);
                }
                self.open_segment_draw_mode = Some(segments.draw_mode());
                Ok(())
            }
            SegmentChange::Close => Ok(()),
            SegmentChange::Delete(id) => segments.delete_segment(id),
            SegmentChange::DeleteRange(first, last) => segments.delete_named_segments(first, last),
            SegmentChange::DrawingMode(mode) => segments.set_draw_mode(mode),
            SegmentChange::EditMode(mode) => segments.set_edit_mode(mode),
            SegmentChange::RemoveDynamics(first, last) => segments.remove_dynamics(first, last, self),
        }
    }

    pub(crate) fn reset_segment_primitives(&mut self) {
        self.reset_paint_colors();
        self.replace_mix(crate::MixMode::Overwrite, None, false);
        self.replace_mix(crate::MixMode::Leave, None, true);
        let state = &mut self.state;
        state.tag = 0;
        state.arc = crate::arc::ArcParams::CIRCLE;
        state.line = crate::LineStyle::Solid;
        state.cosmetic_width = 1 << 16;
        state.geometric_width = 1;
        state.line_end = crate::path::LineEnd::Round;
        state.line_join = crate::path::LineJoin::Bevel;
        state.pattern = 0;
        state.pattern_set = 0;
        state.pattern_ref = Point::default();
        state.marker_symbol = 0;
        state.marker_set = 0;
        state.marker_box = self.surface.default_marker_box();
        state.char_set = 0;
        state.char_mode = crate::CM_MODE1 as u16;
        state.char_direction = crate::CHDIRN_DEFAULT as u8;
        state.char_box = None;
        state.char_angle = Point::new(1, 0);
        state.char_shear = Point::new(0, 1);
        state.position = Point::default();
        state.phase = 0;
        state.line_joint = None;
        state.model = MatrixLf::IDENTITY;
        state.clip_path = None;
    }

    pub fn tag(&self) -> i32 {
        self.state.tag
    }

    pub fn set_tag(&mut self, tag: i32) -> GpiResult<()> {
        if self.path.is_area() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.state.tag = tag;
        Ok(())
    }
}

impl SegmentTarget for crate::Gpi<'_> {
    fn begin_segment_draw(&mut self, segments: &SegmentStore<'_>) -> GpiResult<()> {
        if self.micro {
            return Err(GpiError::UNSUPPORTED);
        }
        segments.check_element_bracket()?;
        if self.path.capturing() {
            return Err(GpiError::INVALID_PARAMETER);
        }
        if self.refresh_dynamics {
            segments.remove_drawn_dynamics(None, self)?;
        }
        if self.boundary_enabled && segments.draw_mode() != DrawMode::Draw {
            self.reset_boundary_data()?;
        }
        if self.erase_before_draw {
            self.erase();
        }
        Ok(())
    }

    fn end_segment_draw(&mut self, segments: &SegmentStore<'_>) -> GpiResult<()> {
        if self.refresh_dynamics && self.display_enabled {
            segments.draw_dynamic_range(None, self)?;
        }
        Ok(())
    }

    fn interruptible_draw(
        &mut self,
        draw: impl FnOnce(&mut Self) -> GpiResult<()>,
    ) -> GpiResult<()> {
        self.with_stop_checks(draw)
    }

    fn dynamic_start(&mut self, reset_primitives: bool) -> Option<DynamicStart> {
        if reset_primitives {
            self.reset_segment_primitives();
        }
        self.display_enabled.then_some(DynamicStart {
            erase_generation: self.erase_generation,
        })
    }
    fn draw_elements(
        &mut self,
        elements: &[Element],
        transform: MatrixLf,
        dynamic: bool,
    ) -> GpiResult<()> {
        self.draw_elements_with(elements, transform, dynamic, false, |ps, _, element| {
            emit_elements(ps, core::slice::from_ref(element), MatrixLf::IDENTITY)
        })
    }

    fn draw_segment_elements(
        &mut self,
        segments: &SegmentStore<'_>,
        active: u16,
        id: u32,
        elements: &[Element],
        transform: MatrixLf,
        view: Option<MatrixLf>,
        dynamic: bool,
        force_visible: bool,
        called: bool,
        visible: bool,
    ) -> GpiResult<()> {
        let segment = segments.find(id)?;
        if segment.from_metafile {
            self.check_metafile_clip_storage(count_clip_paths(elements)?)?;
        }
        if !called && !dynamic && segment.attrs & SegmentAttr::FastChain.mask() == 0 {
            self.reset_segment_primitives();
        }
        let display = self.display_enabled;
        self.display_enabled &= visible;
        let result = self.with_segment_view(view, |ps| ps.draw_elements_with(elements, transform, dynamic, called, |ps, index, element| {
            let previous = segments.last_error.take();
            let result = element_members(element).iter().try_for_each(|member| {
                ps.check_drawing()?;
                match *member {
                    Element::Call { id, matrix, mode } => {
                        segments.play_call(id, matrix, mode, ps, active, dynamic, force_visible)
                    }
                    Element::Group(ElementGroup { content: GroupContent::Imported(bytes, format), .. }) => {
                        segments.draw_imported_group(bytes, format, ps, active, dynamic, force_visible, visible, segment.from_metafile)
                    }
                    Element::RawOrder(bytes, format) if segment.from_metafile => {
                        Metafile::retained_orders(bytes, format, &mut |order| order.draw_with_visibility(ps, visible))
                    }
                    Element::WorldBlt(command) if command.bitmap_handle() != 0 => {
                        segments.draw_bitmap_order(command, ps)
                    }
                    _ => emit_elements(ps, core::slice::from_ref(member), MatrixLf::IDENTITY),
                }
            });
            if segments.last_error.get().is_none() {
                segments.last_error.set(previous);
                if let Err(error) = result {
                    segments.remember_error(id, SegmentErrorContext::Segment, index + 1, error);
                }
            }
            result
        }));
        if !visible {
            self.display_enabled = display;
        }
        result
    }
    fn raw_order(
        &mut self,
        bytes: &[u8],
        format: CoordinateFormat,
        matrix: MatrixLf,
    ) -> GpiResult<()> {
        if matrix == MatrixLf::IDENTITY {
            return Metafile::formatted_orders(bytes, format, &mut |op| op.draw(self));
        }
        let model = self.state.model;
        self.state.model = matrix.then(model)?;
        let result = Metafile::formatted_orders(bytes, format, &mut |op| op.draw(self));
        self.state.model = model;
        result
    }

    fn full_arc(&mut self, style: crate::BoxStyle, scale: i32, matrix: MatrixLf) -> GpiResult<()> {
        let model = self.state.model;
        self.state.model = matrix.then(model)?;
        let result = crate::Gpi::full_arc(self, style, scale);
        self.state.model = model;
        result
    }

    fn world_blt_from_bitmap(
        &mut self, command: WorldBltOrder, bitmap: &Bitmap<'_>, matrix: MatrixLf,
    ) -> GpiResult<()> {
        let model = self.state.model;
        self.state.model = matrix.then(model)?;
        let result = command.draw(self, Some(bitmap));
        self.state.model = model;
        result
    }

    fn graphics_orders(
        &mut self,
        element: &GraphicsElement<'_>,
        matrix: MatrixLf,
    ) -> GpiResult<()> {
        if matrix == MatrixLf::IDENTITY {
            return Metafile::draw_element(element.orders, element.wide_coordinates, self);
        }
        let old_model = self.state.model;
        self.state.model = matrix.then(old_model)?;
        let result =
            crate::metafile::Metafile::draw_element(element.orders, element.wide_coordinates, self);
        self.state.model = old_model;
        result
    }
    fn move_to(&mut self, point: Point) -> GpiResult<()> {
        self.set_position(point)
    }
    fn line_to(&mut self, point: Point) -> GpiResult<()> {
        self.line(point)
    }
    fn pel(&mut self, point: Point) -> GpiResult<()> {
        self.set_pel_at(point)
    }
    fn set_color(&mut self, color: i32) -> GpiResult<()> {
        self.apply_color(color, false, false)
    }
    fn set_tag(&mut self, tag: i32) -> GpiResult<()> {
        crate::Gpi::set_tag(self, tag)
    }
    fn label(&mut self, _: u32) -> GpiResult<()> {
        Ok(())
    }
}
