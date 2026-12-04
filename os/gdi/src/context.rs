use crate::environment::EnvironmentStore;
use crate::font::catalog::{FontCatalog, Realization};
use crate::font::StockFont;
use crate::metafile::{
    Command as MetafileCommand, RecordedBrush, RegionData, RegionRecord,
    Store as MetafileStore,
};
use crate::objects::{BitmapInfo, BrushStyle, LogBrush, LogPen, PenStyle};
use crate::surface::{DrawPixels, Planar, RasterColors, ReadPixels};
use crate::text::{FontObject, Justification};
use crate::{
    mul_div, ColorRef, CombineMode, DeviceMetrics, Error, MapMode, Mapping, Point, Rect,
    Region, RegionKind, Rop2,
};

#[path = "visible.rs"]
mod visible;
use visible::{OwnedVisibility, SavedVisibility};

#[path = "dc.rs"]
pub(crate) mod dc;
use dc::{CoordinateSpace, LockedObjects, Translation};

#[path = "device.rs"]
pub(crate) mod device;
use device::{ContextOutput, DeviceProfile};

#[path = "escape.rs"]
pub(crate) mod escape;
use escape::AbortProcedure;

#[path = "lifecycle.rs"]
pub(crate) mod lifecycle;

#[path = "object_lifecycle.rs"]
mod object_lifecycle;

const MAX_CONTEXTS: usize = 8;
const MAX_BITMAPS: usize = 16;
pub(crate) const MAX_OBJECTS: usize = 16;
const MAX_SAVED: usize = 16;
const STOCK_FONT_BASE: u32 = 0xffff_fff0;

macro_rules! handle {
    ($name:ident) => {
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub struct $name(u32);

        impl $name {
            pub const fn raw(self) -> u32 {
                self.0
            }
        }
    };
}

handle!(DcHandle);
handle!(BitmapHandle);
handle!(PenHandle);
handle!(BrushHandle);
handle!(RegionHandle);
handle!(FontHandle);

impl BitmapHandle {
    pub const STOCK_MONOCHROME: Self = Self(STOCK_FONT_BASE + 6);

    pub(crate) const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }
}

impl PenHandle {
    pub const BLACK: Self = Self(1);
    pub const WHITE: Self = Self(2);
    pub const NULL: Self = Self(3);
    const OEM_SPARE_NULL: Self = Self(STOCK_FONT_BASE + 5);
}

impl BrushHandle {
    pub const WHITE: Self = Self(4);
    pub const LIGHT_GRAY: Self = Self(5);
    pub const GRAY: Self = Self(6);
    pub const DARK_GRAY: Self = Self(7);
    pub const BLACK: Self = Self(8);
    pub const NULL: Self = Self(9);
}

impl FontHandle {
    pub const OEM_FIXED: Self = Self::from_stock(StockFont::OemFixed);
    pub const ANSI_FIXED: Self = Self::from_stock(StockFont::AnsiFixed);
    pub const ANSI_VARIABLE: Self = Self::from_stock(StockFont::AnsiVariable);
    pub const SYSTEM: Self = Self::from_stock(StockFont::System);
    pub const DEVICE_DEFAULT: Self = Self::from_stock(StockFont::DeviceDefault);

    pub const fn from_stock_index(index: u32) -> Option<Self> {
        match StockFont::from_index(index) {
            Some(stock) => Some(Self::from_stock(stock)),
            None => None,
        }
    }

    pub(crate) const fn from_stock(stock: StockFont) -> Self {
        Self(STOCK_FONT_BASE + stock.offset() as u32)
    }

    pub(crate) const fn stock(self) -> Option<StockFont> {
        if self.0 < STOCK_FONT_BASE {
            None
        } else {
            StockFont::from_index(self.0 - STOCK_FONT_BASE + StockFont::OemFixed as u32)
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Object {
    Bitmap(BitmapHandle),
    Pen(PenHandle),
    Brush(BrushHandle),
    Region(RegionHandle),
    Font(FontHandle),
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BackgroundMode {
    Transparent = 1,
    Opaque = 2,
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FillMode {
    Alternate = 1,
    Winding = 2,
}

impl FillMode {
    pub(crate) const fn from_code(code: u32) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::Alternate),
            2 => Ok(Self::Winding),
            _ => Err(Error::InvalidParameter),
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelAbs {
    Absolute = 1,
    Relative = 2,
}

/// How a device context combines source pixels when it contracts a bitmap.
#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StretchBltMode {
    BlackOnWhite = 1,
    WhiteOnBlack = 2,
    ColorOnColor = 3,
}

impl RelAbs {
    pub(crate) const fn from_code(code: u32) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::Absolute),
            2 => Ok(Self::Relative),
            _ => Err(Error::InvalidParameter),
        }
    }

    pub(crate) fn resolve(self, current: Point, value: Point) -> Result<Point, Error> {
        match self {
            Self::Absolute => Ok(value),
            Self::Relative => current.offset(value),
        }
    }
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Hatch {
    Horizontal = 0,
    Vertical = 1,
    ForwardDiagonal = 2,
    BackwardDiagonal = 3,
    Cross = 4,
    DiagonalCross = 5,
}

// CDMAGDA.DRV segment 1:197b. Zero bits mark the hatch.
pub(crate) const CDMAGDA_HATCH_ROWS: [[u8; 8]; 6] = [
    [0xff, 0xff, 0xff, 0xff, 0x00, 0xff, 0xff, 0xff],
    [0xf7; 8],
    [0x7f, 0xbf, 0xdf, 0xef, 0xf7, 0xfb, 0xfd, 0xfe],
    [0xfe, 0xfd, 0xfb, 0xf7, 0xef, 0xdf, 0xbf, 0x7f],
    [0xf7, 0xf7, 0xf7, 0xf7, 0x00, 0xf7, 0xf7, 0xf7],
    [0x7e, 0xbd, 0xdb, 0xe7, 0xe7, 0xdb, 0xbd, 0x7e],
];

#[derive(Clone, Copy)]
pub(crate) enum Brush {
    Null,
    Solid(ColorRef),
    Hatched {
        hatch: Hatch,
        color: ColorRef,
        alignment: [Option<Point>; 3],
    },
    Pattern {
        pixels: [u32; 64],
        monochrome: bool,
        alignment: [Option<Point>; 3],
    },
}

impl Brush {
    pub(crate) const UNREALIZED: [Option<Point>; 3] = [None; 3];

    fn alignment_index(&self, hercules: bool, background: ColorRef) -> usize {
        if !hercules {
            0
        } else if matches!(self, Self::Hatched { .. })
            && DeviceProfile::Hercules.nearest_color(background) == ColorRef::WHITE
        {
            2
        } else {
            1
        }
    }

    pub(crate) fn pixel(&self, point: Point, state: &State) -> Option<ColorRef> {
        match self {
            Self::Null => None,
            Self::Solid(color) => Some(*color),
            Self::Hatched {
                hatch,
                color,
                alignment,
            } => {
                let index = self.alignment_index(state.hercules_brush, state.background);
                let origin = alignment[index].unwrap_or(state.brush_origin);
                let x = point.x.wrapping_sub(origin.x);
                let y = point.y.wrapping_sub(origin.y);
                let marked = if state.hercules_brush {
                    CDMAGDA_HATCH_ROWS[*hatch as usize][(y & 7) as usize] & (0x80 >> (x & 7))
                        == 0
                } else {
                    match hatch {
                        Hatch::Horizontal => y & 7 == 0,
                        Hatch::Vertical => x & 7 == 0,
                        Hatch::ForwardDiagonal => x.wrapping_add(y) & 7 == 0,
                        Hatch::BackwardDiagonal => x.wrapping_sub(y) & 7 == 0,
                        Hatch::Cross => x & 7 == 0 || y & 7 == 0,
                        Hatch::DiagonalCross => {
                            x.wrapping_add(y) & 7 == 0 || x.wrapping_sub(y) & 7 == 0
                        }
                    }
                };
                if marked {
                    Some(*color)
                } else if state.background_mode == BackgroundMode::Opaque {
                    Some(state.background)
                } else {
                    None
                }
            }
            Self::Pattern {
                pixels,
                monochrome,
                alignment,
            } => {
                let origin =
                    alignment[usize::from(state.hercules_brush)].unwrap_or(state.brush_origin);
                let x = (point.x.wrapping_sub(origin.x) & 7) as usize;
                let y = (point.y.wrapping_sub(origin.y) & 7) as usize;
                let color = ColorRef::from_raw(pixels[y * 8 + x]);
                if *monochrome {
                    Some(if crate::objects::monochrome_pixel(color.raw()) {
                        state.background
                    } else {
                        state.text
                    })
                } else if state.raster_colors == RasterColors::Monochrome
                    && color != ColorRef::WHITE
                {
                    Some(ColorRef::BLACK)
                } else {
                    Some(color)
                }
            }
        }
    }

    pub(crate) fn alignment(&mut self) -> Option<&mut [Option<Point>; 3]> {
        match self {
            Self::Hatched { alignment, .. } | Self::Pattern { alignment, .. } => {
                Some(alignment)
            }
            Self::Null | Self::Solid(_) => None,
        }
    }
}

struct BrushObject {
    paint: Brush,
    logical: LogBrush,
}

#[derive(Clone, Copy)]
pub(crate) struct State {
    pub(crate) bitmap: Option<BitmapHandle>,
    pub(crate) pen: PenHandle,
    pub(crate) brush: BrushHandle,
    pub(crate) mapping: Mapping,
    map_mode: MapMode,
    pub(crate) position: Point,
    pub(crate) rel_abs: RelAbs,
    pub(crate) clip: Option<Region>,
    pub(crate) rop2: Rop2,
    pub(crate) stretch_blt_mode: StretchBltMode,
    pub(crate) background_mode: BackgroundMode,
    pub(crate) fill_mode: FillMode,
    pub(crate) background: ColorRef,
    pub(crate) text: ColorRef,
    pub(crate) font: Option<FontHandle>,
    pub(crate) font_selection: Option<Realization>,
    pub(crate) character_extra: i32,
    pub(crate) justification: Justification,
    pub(crate) brush_origin: Point,
    pub(crate) raster_colors: RasterColors,
    pub(crate) hercules_brush: bool,
    abort_procedure: Option<AbortProcedure>,
}

impl State {
    pub(crate) const DEFAULT: Self = Self {
        bitmap: None,
        pen: PenHandle::BLACK,
        brush: BrushHandle::WHITE,
        mapping: Mapping::TEXT,
        map_mode: MapMode::Text,
        position: Point::new(0, 0),
        rel_abs: RelAbs::Absolute,
        clip: None,
        rop2: Rop2::COPY_PEN,
        stretch_blt_mode: StretchBltMode::BlackOnWhite,
        background_mode: BackgroundMode::Opaque,
        fill_mode: FillMode::Alternate,
        background: ColorRef::WHITE,
        text: ColorRef::BLACK,
        font: None,
        font_selection: None,
        character_extra: 0,
        justification: Justification::NONE,
        brush_origin: Point::new(0, 0),
        raster_colors: RasterColors::Rgb,
        hercules_brush: false,
        abort_procedure: None,
    };

    pub(crate) fn visible(&self, point: Point) -> bool {
        self.clip.as_ref().is_none_or(|clip| clip.contains(point))
    }

    pub(crate) fn render_color(&self, color: ColorRef) -> ColorRef {
        self.raster_colors.nearest_color(color)
    }

    pub(crate) fn mix_color(&self, color: ColorRef, destination: u32) -> u32 {
        self.rop2
            .apply(
                self.render_color(color),
                self.render_color(ColorRef::from_raw(destination)),
            )
            .raw()
    }

    fn uses(self, object: Object) -> bool {
        match object {
            Object::Bitmap(bitmap) => self.bitmap == Some(bitmap),
            Object::Pen(pen) => self.pen == pen,
            Object::Brush(brush) => self.brush == brush,
            Object::Font(font) => self.font == Some(font),
            // SelectClipRgn copies the region into the DC.
            Object::Region(_) => false,
        }
    }
}

struct Entry<T> {
    id: u32,
    value: T,
}

struct Context {
    state: State,
    metrics: Option<DeviceMetrics>,
    profile: DeviceProfile,
    output: ContextOutput,
    default_pixel: u32,
    save_level: i32,
    device_origin: Point,
    visible: OwnedVisibility,
    visible_level: u32,
    lock_depth: u32,
    locked: Option<LockedObjects>,
    suspended: bool,
}

impl Context {
    fn brush_draw_origin(&self) -> Point {
        let origin = self.state.brush_origin;
        if self.profile == DeviceProfile::Hercules {
            // CDMAGDA rotates the pattern around the absolute brush origin.
            origin
        } else {
            Point::new(
                origin.x.wrapping_add(self.device_origin.x),
                origin.y.wrapping_add(self.device_origin.y),
            )
        }
    }
}

struct SavedState {
    dc: DcHandle,
    level: i32,
    state: State,
}

struct Bitmap<'a> {
    size: Size,
    info: BitmapInfo,
    storage: BitmapStorage<'a>,
    discardable: bool,
}

pub(crate) enum BitmapStorage<'a> {
    Pixels(&'a mut [u32]),
    Packed(&'a mut [u8]),
    Discarded,
}

impl BitmapStorage<'_> {
    fn pixels(&self) -> Result<&[u32], Error> {
        match self {
            Self::Pixels(pixels) => Ok(pixels),
            Self::Packed(_) => Err(Error::InvalidParameter),
            Self::Discarded => Err(Error::InvalidHandle),
        }
    }

    fn pixels_mut(&mut self) -> Result<&mut [u32], Error> {
        match self {
            Self::Pixels(pixels) => Ok(pixels),
            Self::Packed(_) => Err(Error::InvalidParameter),
            Self::Discarded => Err(Error::InvalidHandle),
        }
    }
}

impl Bitmap<'_> {
    fn read_pixels(&self) -> Result<ReadPixels<'_>, Error> {
        match &self.storage {
            BitmapStorage::Pixels(pixels) => Ok(ReadPixels::Colors(pixels)),
            BitmapStorage::Packed(bytes) => {
                let layout = Planar::from_info(self.info).ok_or(Error::InvalidParameter)?;
                (self.info.width as usize)
                    .checked_mul(self.info.height as usize)
                    .ok_or(Error::Overflow)?;
                Ok(ReadPixels::Planes(layout, bytes))
            }
            BitmapStorage::Discarded => Err(Error::InvalidHandle),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    Bitmap(usize),
    DefaultPixel(usize),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Size {
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl Size {
    const ONE: Self = Self {
        width: 1,
        height: 1,
    };

    pub(crate) fn bounds(self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }
    pub(crate) fn index(self, p: Point) -> Option<usize> {
        self.bounds().contains(p).then(|| self.unchecked_index(p))
    }
    pub(crate) fn unchecked_index(self, p: Point) -> usize {
        p.y as usize * self.width as usize + p.x as usize
    }
    fn pixel_count(self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Independent handle namespace, drawing state and saved-state stack for one process.
///
/// Clients supply bitmap storage. The service has fixed, bounded object tables and
/// never retains caller pointers outside this Rust lifetime.
pub struct Gdi<'a> {
    next_handle: u32,
    contexts: [Option<Entry<Context>>; MAX_CONTEXTS],
    cached_views: [Option<(DcHandle, DcHandle)>; MAX_CONTEXTS],
    saved: [Option<SavedState>; MAX_SAVED],
    saved_visible: [Option<SavedVisibility>; MAX_SAVED],
    bitmaps: [Option<Entry<Bitmap<'a>>>; MAX_BITMAPS],
    mono_workspace: Option<&'a mut [u8]>,
    pub(crate) snapshot_workspace: Option<&'a mut [u32]>,
    pub(crate) stock_bitmap_bits: [u8; 2],
    brushes: [Option<Entry<BrushObject>>; MAX_OBJECTS],
    pens: [Option<Entry<LogPen>>; MAX_OBJECTS],
    regions: [Option<Entry<Region>>; MAX_OBJECTS],
    fonts: [Option<Entry<FontObject<'a>>>; MAX_OBJECTS],
    pub(crate) font_catalog: FontCatalog<'a>,
    pub(crate) environments: EnvironmentStore<'a>,
    pub(crate) metafiles: MetafileStore<'a>,
}

impl<'a> Gdi<'a> {
    pub const fn new() -> Self {
        Self {
            next_handle: 10,
            cached_views: [None; MAX_CONTEXTS],
            contexts: [const { None }; MAX_CONTEXTS],
            saved: [const { None }; MAX_SAVED],
            saved_visible: [const { None }; MAX_SAVED],
            bitmaps: [const { None }; MAX_BITMAPS],
            mono_workspace: None,
            snapshot_workspace: None,
            stock_bitmap_bits: [0; 2],
            brushes: [const { None }; MAX_OBJECTS],
            pens: [const { None }; MAX_OBJECTS],
            regions: [const { None }; MAX_OBJECTS],
            fonts: [const { None }; MAX_OBJECTS],
            font_catalog: FontCatalog::new(),
            environments: EnvironmentStore::new(),
            metafiles: MetafileStore::new(),
        }
    }

    /// Install or take back the caller-owned buffer for temporary monochrome drawing.
    pub fn replace_mono_workspace(
        &mut self,
        workspace: Option<&'a mut [u8]>,
    ) -> Option<&'a mut [u8]> {
        core::mem::replace(&mut self.mono_workspace, workspace)
    }

    /// Install or take back the caller-owned pixel buffer for surface snapshots.
    pub fn replace_snapshot_workspace(
        &mut self,
        workspace: Option<&'a mut [u32]>,
    ) -> Option<&'a mut [u32]> {
        core::mem::replace(&mut self.snapshot_workspace, workspace)
    }

    pub fn selected_font_handle(&self, dc: DcHandle) -> Result<Option<FontHandle>, Error> {
        Ok(self.state(dc)?.font)
    }

    pub fn create_bitmap(
        &mut self,
        width: u32,
        height: u32,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        self.add_bitmap(BitmapInfo::new(width, height, 32)?, storage)
    }

    /// Register a temporary monochrome bitmap, retaining the workspace on allocation failure.
    /// Reclaim it via `delete_packed_bitmap` after deselecting the bitmap.
    pub fn create_scratch_mono_bitmap(
        &mut self,
        width: u32,
        height: u32,
        scratch: &mut Option<&'a mut [u8]>,
    ) -> Result<BitmapHandle, Error> {
        if width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(Error::InvalidParameter);
        }
        let info = BitmapInfo::new(width, height, 1)?;
        let length = info.packed_len()?;
        if scratch.as_ref().is_none_or(|bytes| bytes.len() < length) {
            return Err(Error::ScratchTooSmall);
        }
        if self.next_handle >= STOCK_FONT_BASE || self.bitmaps.iter().all(Option::is_some) {
            return Err(Error::Capacity);
        }
        self.create_packed_bitmap_indirect(info, scratch.take().unwrap())
    }

    pub(crate) fn add_bitmap(
        &mut self,
        info: BitmapInfo,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        self.insert_bitmap(info, BitmapStorage::Pixels(storage), false)
    }

    pub(crate) fn insert_bitmap(
        &mut self,
        info: BitmapInfo,
        storage: BitmapStorage<'a>,
        discardable: bool,
    ) -> Result<BitmapHandle, Error> {
        let size = Size {
            width: i32::try_from(info.width).map_err(|_| Error::InvalidParameter)?,
            height: i32::try_from(info.height).map_err(|_| Error::InvalidParameter)?,
        };
        let (available, required) = match &storage {
            BitmapStorage::Pixels(pixels) => (
                pixels.len(),
                (info.width as usize)
                    .checked_mul(info.height as usize)
                    .ok_or(Error::Overflow)?,
            ),
            BitmapStorage::Packed(bytes) => (bytes.len(), info.packed_len()?),
            BitmapStorage::Discarded => return Err(Error::InvalidParameter),
        };
        if required == 0 || available < required {
            return Err(Error::InvalidParameter);
        }
        insert(
            &mut self.next_handle,
            &mut self.bitmaps,
            Bitmap {
                size,
                info,
                storage,
                discardable,
            },
        )
        .map(BitmapHandle)
    }

    pub fn create_compatible_bitmap(
        &mut self,
        dc: DcHandle,
        width: u32,
        height: u32,
        storage: &'a mut [u32],
    ) -> Result<BitmapHandle, Error> {
        self.compatible_bitmap(dc, width, height, false, storage)
    }

    pub fn bitmap_pixels(&self, bitmap: BitmapHandle) -> Result<&[u32], Error> {
        let bitmap = get(&self.bitmaps, bitmap.0)?;
        let storage = bitmap.storage.pixels()?;
        Ok(&storage[..bitmap.size.pixel_count()])
    }

    pub(crate) fn bitmap_pixels_mut(
        &mut self,
        bitmap: BitmapHandle,
    ) -> Result<&mut [u32], Error> {
        let bitmap = get_mut(&mut self.bitmaps, bitmap.0)?;
        let storage = bitmap.storage.pixels_mut()?;
        Ok(&mut storage[..bitmap.size.pixel_count()])
    }

    pub(crate) fn bitmap_info(&self, bitmap: BitmapHandle) -> Result<BitmapInfo, Error> {
        if bitmap == BitmapHandle::STOCK_MONOCHROME {
            return Ok(BitmapInfo::STOCK_MONOCHROME);
        }
        let bitmap = get(&self.bitmaps, bitmap.0)?;
        if matches!(bitmap.storage, BitmapStorage::Discarded) {
            return Err(Error::InvalidHandle);
        }
        Ok(bitmap.info)
    }

    pub fn bitmap_raster(&self, bitmap: BitmapHandle) -> Result<crate::RasterView<'_>, Error> {
        let bitmap = get(&self.bitmaps, bitmap.0)?;
        Ok(crate::RasterView::new(
            bitmap.info.width,
            bitmap.info.height,
            bitmap.read_pixels()?,
        ))
    }

    pub(crate) fn bitmap_storage(
        &self,
        bitmap: BitmapHandle,
    ) -> Result<&BitmapStorage<'a>, Error> {
        Ok(&get(&self.bitmaps, bitmap.0)?.storage)
    }

    pub(crate) fn bitmap_storage_mut(
        &mut self,
        bitmap: BitmapHandle,
    ) -> Result<&mut BitmapStorage<'a>, Error> {
        Ok(&mut get_mut(&mut self.bitmaps, bitmap.0)?.storage)
    }

    pub fn bitmap_dimensions(&self, bitmap: BitmapHandle) -> Result<(u32, u32), Error> {
        if bitmap == BitmapHandle::STOCK_MONOCHROME {
            return Ok((1, 1));
        }
        let info = get(&self.bitmaps, bitmap.0)?.info;
        Ok((info.width, info.height))
    }

    /// Validate that a live bitmap can leave this arena after a successful transfer.
    pub fn bitmap_for_transfer(&self, bitmap: BitmapHandle) -> Result<BitmapInfo, Error> {
        if bitmap == BitmapHandle::STOCK_MONOCHROME {
            return Err(Error::InvalidHandle);
        }
        self.ensure_unused(Object::Bitmap(bitmap))?;
        self.bitmap_info(bitmap)
    }

    pub fn set_bitmap_pixels(
        &mut self,
        bitmap: BitmapHandle,
        colors: &[u32],
    ) -> Result<(), Error> {
        let info = self.bitmap_info(bitmap)?;
        let profile = if self.contexts.iter().flatten().any(|context| {
            context.value.profile == DeviceProfile::Hercules
                && context.value.state.bitmap == Some(bitmap)
        }) {
            RasterColors::Monochrome
        } else {
            info.raster_colors()
        };
        let pixels = self.bitmap_pixels_mut(bitmap)?;
        if colors.len() != pixels.len() {
            return Err(Error::InvalidParameter);
        }
        for (destination, source) in pixels.iter_mut().zip(colors) {
            let color = ColorRef::from_raw(*source);
            *destination = profile.nearest_color(color).raw();
        }
        Ok(())
    }

    /// Delete an unselected bitmap and return its complete storage to its owner.
    /// The returned slice is empty if the owner already reclaimed its pixels.
    pub fn delete_bitmap(&mut self, bitmap: BitmapHandle) -> Result<&'a mut [u32], Error> {
        if matches!(self.bitmap_storage(bitmap)?, BitmapStorage::Packed(_)) {
            return Err(Error::InvalidParameter);
        }
        match self.take_bitmap(bitmap)? {
            BitmapStorage::Pixels(pixels) => Ok(pixels),
            BitmapStorage::Discarded => Ok(&mut []),
            BitmapStorage::Packed(_) => unreachable!(),
        }
    }

    /// Delete a packed bitmap and return its complete buffer to the caller.
    pub fn delete_packed_bitmap(
        &mut self,
        bitmap: BitmapHandle,
    ) -> Result<&'a mut [u8], Error> {
        if !matches!(self.bitmap_storage(bitmap)?, BitmapStorage::Packed(_)) {
            return Err(Error::InvalidParameter);
        }
        let BitmapStorage::Packed(bytes) = self.take_bitmap(bitmap)? else {
            unreachable!();
        };
        Ok(bytes)
    }

    fn take_bitmap(&mut self, bitmap: BitmapHandle) -> Result<BitmapStorage<'a>, Error> {
        self.ensure_unused(Object::Bitmap(bitmap))?;
        let index = find(&self.bitmaps, bitmap.0)?;
        Ok(self.bitmaps[index].take().unwrap().value.storage)
    }

    pub fn create_pen(&mut self, color: ColorRef) -> Result<PenHandle, Error> {
        self.create_styled_pen(PenStyle::Solid, 0, color)
    }

    /// Create a logical pen using the style, horizontal width and color tuple.
    pub fn create_styled_pen(
        &mut self,
        style: PenStyle,
        width: i32,
        color: ColorRef,
    ) -> Result<PenHandle, Error> {
        self.create_pen_indirect(LogPen {
            style,
            width: Point::new(width, 0),
            color,
        })
    }

    pub(crate) fn add_pen(&mut self, logical: LogPen) -> Result<PenHandle, Error> {
        insert(&mut self.next_handle, &mut self.pens, logical).map(PenHandle)
    }

    pub fn create_solid_brush(&mut self, color: ColorRef) -> Result<BrushHandle, Error> {
        self.create_brush_indirect(LogBrush::solid(color))
    }

    pub fn create_hatch_brush(
        &mut self,
        hatch: Hatch,
        color: ColorRef,
    ) -> Result<BrushHandle, Error> {
        self.create_brush_indirect(LogBrush::hatched(hatch, color))
    }

    pub fn create_pattern_brush(
        &mut self,
        bitmap: BitmapHandle,
    ) -> Result<BrushHandle, Error> {
        self.create_brush_indirect(LogBrush::pattern(bitmap))
    }

    pub(crate) fn realize_pattern(&self, bitmap: BitmapHandle) -> Result<Brush, Error> {
        let info = self.bitmap_info(bitmap)?;
        if info.width < 8 || info.height < 8 {
            return Err(Error::InvalidParameter);
        }
        let mut pattern = [0; 64];
        let pixels = get(&self.bitmaps, bitmap.0)?.read_pixels()?;
        for (i, cell) in pattern.iter_mut().enumerate() {
            *cell = pixels.read(i / 8 * info.width as usize + i % 8);
        }
        Ok(Brush::Pattern {
            pixels: pattern,
            monochrome: info.raster_colors() == RasterColors::Monochrome,
            alignment: Brush::UNREALIZED,
        })
    }

    pub(crate) fn add_brush(
        &mut self,
        logical: LogBrush,
        paint: Brush,
    ) -> Result<BrushHandle, Error> {
        insert(
            &mut self.next_handle,
            &mut self.brushes,
            BrushObject { logical, paint },
        )
        .map(BrushHandle)
    }

    /// Translate a Win16 stock index to its native typed object handle.
    pub const fn get_stock_object(&self, index: u32) -> Option<Object> {
        Some(match index {
            0 => Object::Brush(BrushHandle::WHITE),
            1 => Object::Brush(BrushHandle::LIGHT_GRAY),
            2 => Object::Brush(BrushHandle::GRAY),
            3 => Object::Brush(BrushHandle::DARK_GRAY),
            4 => Object::Brush(BrushHandle::BLACK),
            5 => Object::Brush(BrushHandle::NULL),
            6 => Object::Pen(PenHandle::WHITE),
            7 => Object::Pen(PenHandle::BLACK),
            8 => Object::Pen(PenHandle::NULL),
            // OEM initializes the unnamed slot with a second null pen.
            9 => Object::Pen(PenHandle::OEM_SPARE_NULL),
            index => match FontHandle::from_stock_index(index) {
                Some(font) => Object::Font(font),
                None => return None,
            },
        })
    }

    pub fn delete_object(&mut self, object: Object) -> Result<(), Error> {
        let stock = match object {
            Object::Pen(pen) => matches!(
                pen,
                PenHandle::WHITE
                    | PenHandle::BLACK
                    | PenHandle::NULL
                    | PenHandle::OEM_SPARE_NULL
            ),
            Object::Brush(brush) => Self::stock_brush(brush).is_some(),
            Object::Font(font) => font.stock().is_some(),
            Object::Bitmap(bitmap) => bitmap == BitmapHandle::STOCK_MONOCHROME,
            Object::Region(_) => false,
        };
        if stock {
            return Ok(());
        }
        self.ensure_unused(object)?;
        match object {
            Object::Bitmap(bitmap) => {
                self.take_bitmap(bitmap)?;
            }
            Object::Pen(pen) => {
                let index = find(&self.pens, pen.0)?;
                self.pens[index] = None;
            }
            Object::Brush(brush) => {
                let index = find(&self.brushes, brush.0)?;
                self.brushes[index] = None;
            }
            Object::Region(region) => {
                let index = find(&self.regions, region.0)?;
                self.regions[index] = None;
            }
            Object::Font(font) => {
                let index = find(&self.fonts, font.0)?;
                if let FontObject::Logical { pins, .. } =
                    self.fonts[index].take().unwrap().value
                {
                    self.font_catalog.release(pins);
                }
            }
        }
        Ok(())
    }

    #[inline(never)]
    pub fn create_compatible_dc(&mut self) -> Result<DcHandle, Error> {
        self.new_context(
            None,
            DeviceProfile::MemoryRgb,
            ContextOutput::Memory { default_bits: 32 },
            None,
        )
    }

    pub fn create_compatible_dc_with_metrics(
        &mut self,
        metrics: DeviceMetrics,
    ) -> Result<DcHandle, Error> {
        self.new_context(
            Some(metrics),
            DeviceProfile::MemoryRgb,
            ContextOutput::Memory { default_bits: 32 },
            None,
        )
    }

    fn new_context(
        &mut self,
        metrics: Option<DeviceMetrics>,
        profile: DeviceProfile,
        output: ContextOutput,
        bitmap: Option<BitmapHandle>,
    ) -> Result<DcHandle, Error> {
        self.allocate_context(metrics, profile, output, bitmap, None)
    }

    fn allocate_context(
        &mut self,
        metrics: Option<DeviceMetrics>,
        profile: DeviceProfile,
        output: ContextOutput,
        bitmap: Option<BitmapHandle>,
        reused: Option<DcHandle>,
    ) -> Result<DcHandle, Error> {
        if reused.is_none() {
            self.check_context_capacity()?;
        }
        let dc = reused.unwrap_or(DcHandle(self.next_handle));
        let visible_handle = RegionHandle(dc.0 + 1);
        let bounds = default_visible_bounds(&self.bitmaps, output, bitmap)?;
        let mut state = State::DEFAULT;
        state.bitmap = bitmap;
        let context = Context {
            state,
            metrics,
            profile,
            output,
            default_pixel: 0,
            save_level: 0,
            device_origin: Point::default(),
            visible: OwnedVisibility::new(visible_handle, bounds),
            visible_level: 0,
            lock_depth: 0,
            locked: None,
            suspended: false,
        };
        let vacant = self.contexts.iter_mut().find(|slot| slot.is_none()).ok_or(Error::Capacity)?;
        *vacant = Some(Entry { id: dc.0, value: context });
        if reused.is_none() {
            self.next_handle += 2;
        }
        Ok(dc)
    }

    fn check_context_capacity(&self) -> Result<(), Error> {
        if self.next_handle >= STOCK_FONT_BASE - 1 || self.contexts.iter().all(Option::is_some)
        {
            return Err(Error::Capacity);
        }
        Ok(())
    }

    pub fn delete_dc(&mut self, dc: DcHandle) -> Result<(), Error> {
        let index = self.context_index(dc)?;
        self.metafiles.reject_recording(dc)?;
        if self.contexts[index].as_ref().unwrap().value.lock_depth != 0
            || self
                .contexts
                .iter()
                .flatten()
                .any(|entry| entry.value.output == ContextOutput::DisplayView(dc))
        {
            return Err(Error::InUse);
        }
        self.contexts[index] = None;
        for cached in &mut self.cached_views {
            if cached.is_some_and(|(display, _)| display == dc) {
                *cached = None;
            }
        }
        self.discard_saved(dc, i32::MIN);
        self.discard_visible(dc);
        Ok(())
    }

    /// Save a copy of the drawing state. Pixel storage itself is never saved.
    pub fn save_dc(&mut self, dc: DcHandle) -> Result<i32, Error> {
        let index = self.context_index(dc)?;
        let free = self
            .saved
            .iter_mut()
            .find(|slot| slot.is_none())
            .ok_or(Error::Capacity)?;
        let context = &mut self.contexts[index].as_mut().unwrap().value;
        let level = context.save_level + 1;
        self.metafiles.record(dc, MetafileCommand::SaveDc)?;
        *free = Some(SavedState {
            dc,
            level,
            state: context.state,
        });
        context.save_level = level;
        Ok(level)
    }

    /// Positive levels are absolute, negative levels are relative, and zero unwinds all saves.
    pub fn restore_dc(&mut self, dc: DcHandle, index: i32) -> Result<(), Error> {
        let dc_index = self.context_index(dc)?;
        let context = &mut self.contexts[dc_index].as_mut().unwrap().value;
        let level = if index == 0 {
            if context.save_level == 0 {
                return Ok(());
            }
            1
        } else if index < 0 {
            context.save_level + index + 1
        } else {
            index
        };
        let saved = self
            .saved
            .iter()
            .flatten()
            .find(|item| item.dc == dc && item.level == level)
            .ok_or(Error::InvalidParameter)?;
        let bounds =
            default_visible_bounds(&self.bitmaps, context.output, saved.state.bitmap)?;
        let relative = level - context.save_level - 1;
        self.metafiles
            .record(dc, MetafileCommand::RestoreDc(relative))?;
        context.state = saved.state;
        context.visible.refresh_default(bounds);
        context.save_level = level - 1;
        self.discard_saved(dc, level);
        Ok(())
    }

    fn discard_saved(&mut self, dc: DcHandle, from: i32) {
        for slot in &mut self.saved {
            if slot
                .as_ref()
                .is_some_and(|item| item.dc == dc && item.level >= from)
            {
                *slot = None;
            }
        }
    }

    pub fn select_object(
        &mut self,
        dc: DcHandle,
        object: Object,
    ) -> Result<Option<Object>, Error> {
        Ok(match object {
            Object::Bitmap(bitmap) => Some(Object::Bitmap(
                self.select_bitmap(dc, bitmap)?
                    .unwrap_or(BitmapHandle::STOCK_MONOCHROME),
            )),
            Object::Pen(pen) => Some(Object::Pen(self.select_pen(dc, pen)?)),
            Object::Brush(brush) => Some(Object::Brush(self.select_brush(dc, brush)?)),
            Object::Font(font) => self.select_font(dc, font)?.map(Object::Font),
            // Region selection reports a class rather than a previous handle.
            Object::Region(_) => return Err(Error::InvalidParameter),
        })
    }

    pub fn select_bitmap(
        &mut self,
        dc: DcHandle,
        bitmap: BitmapHandle,
    ) -> Result<Option<BitmapHandle>, Error> {
        self.select_bitmap_or_default(
            dc,
            (bitmap != BitmapHandle::STOCK_MONOCHROME).then_some(bitmap),
        )
    }

    pub fn select_default_bitmap(
        &mut self,
        dc: DcHandle,
    ) -> Result<Option<BitmapHandle>, Error> {
        self.select_bitmap_or_default(dc, None)
    }

    fn select_bitmap_or_default(
        &mut self,
        dc: DcHandle,
        bitmap: Option<BitmapHandle>,
    ) -> Result<Option<BitmapHandle>, Error> {
        let context = get(&self.contexts, dc.0)?;
        if !matches!(context.output, ContextOutput::Memory { .. }) {
            return Err(Error::InvalidParameter);
        }
        if let Some(bitmap) = bitmap {
            self.check_bitmap_use(bitmap, Some(dc), context.profile)?;
        }
        self.metafiles.reject_recording(dc)?;
        let bounds = default_visible_bounds(&self.bitmaps, context.output, bitmap)?;
        let context = get_mut(&mut self.contexts, dc.0)?;
        context.visible.refresh_default(bounds);
        Ok(core::mem::replace(&mut context.state.bitmap, bitmap))
    }

    fn check_bitmap_use(
        &self,
        bitmap: BitmapHandle,
        except: Option<DcHandle>,
        profile: DeviceProfile,
    ) -> Result<(), Error> {
        let object = get(&self.bitmaps, bitmap.0)?;
        object.read_pixels()?;
        if profile == DeviceProfile::Hercules && object.info.planes != 1 {
            return Err(Error::InvalidParameter);
        }
        if self.contexts.iter().flatten().any(|ctx| {
            Some(DcHandle(ctx.id)) != except
                && (ctx.value.state.bitmap == Some(bitmap)
                    || ctx
                        .value
                        .locked
                        .is_some_and(|locked| locked.bitmap == Some(bitmap)))
        }) || self
            .saved
            .iter()
            .flatten()
            .any(|slot| Some(slot.dc) != except && slot.state.bitmap == Some(bitmap))
        {
            Err(Error::InUse)
        } else {
            Ok(())
        }
    }

    pub fn select_pen(&mut self, dc: DcHandle, pen: PenHandle) -> Result<PenHandle, Error> {
        let definition = self.log_pen(pen)?;
        self.metafiles
            .record(dc, MetafileCommand::SelectPen(pen.raw(), definition))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.pen,
            pen,
        ))
    }

    pub fn select_brush(
        &mut self,
        dc: DcHandle,
        brush: BrushHandle,
    ) -> Result<BrushHandle, Error> {
        let context = get(&self.contexts, dc.0)?;
        if self.metafiles.is_recording(dc) {
            let definition = self.log_brush(brush)?;
            let paint = self.brush(brush)?;
            let command = RecordedBrush::snapshot(brush, definition, &paint).selection();
            self.metafiles.record(dc, command)?;
            return Ok(core::mem::replace(
                &mut self.state_mut_for_metafile(dc)?.brush,
                brush,
            ));
        }
        self.realize_brush(dc, brush, context.state.background)?;
        Ok(core::mem::replace(&mut self.state_mut(dc)?.brush, brush))
    }

    pub(crate) fn realize_brush(
        &mut self,
        dc: DcHandle,
        brush: BrushHandle,
        background: ColorRef,
    ) -> Result<(), Error> {
        if Self::stock_brush(brush).is_some() {
            return Ok(());
        }
        let context = get(&self.contexts, dc.0)?;
        let hercules = context.profile == DeviceProfile::Hercules;
        let origin = context.brush_draw_origin();
        let paint = &mut get_mut(&mut self.brushes, brush.0)?.paint;
        let index = paint.alignment_index(hercules, background);
        if let Some(alignment) = paint.alignment() {
            alignment[index].get_or_insert(origin);
        }
        Ok(())
    }

    pub fn select_font(
        &mut self,
        dc: DcHandle,
        font: FontHandle,
    ) -> Result<Option<FontHandle>, Error> {
        let state = self.state(dc)?;
        let previous = state.font.or_else(|| {
            self.font_catalog
                .has_system_font()
                .then_some(FontHandle::SYSTEM)
        });
        if self.metafiles.is_recording(dc) {
            let command = if let Some(stock) = font.stock() {
                MetafileCommand::SelectStockFont(Some(stock))
            } else {
                let request = self.log_font(font)?;
                request.validate()?;
                MetafileCommand::SelectFont(font.raw(), request)
            };
            self.metafiles.record(dc, command)?;
            self.state_mut_for_metafile(dc)?.font = Some(font);
            return Ok(previous);
        }
        let device = self.device_metrics(dc)?;
        let selection = if let Some(stock) = font.stock() {
            Some(
                self.font_catalog
                    .select_stock(stock, state.mapping, device)?,
            )
        } else {
            let index = find(&self.fonts, font.0)?;
            match self.fonts[index].as_ref().unwrap().value {
                FontObject::Physical(_) => None,
                FontObject::Logical { request, pins } => {
                    let chosen =
                        self.font_catalog
                            .choose(&request, pins, state.mapping, device)?;
                    let bit = chosen.face.resource_bit();
                    if pins & bit == 0 {
                        self.font_catalog.pin(chosen.face);
                        self.fonts[index].as_mut().unwrap().value = FontObject::Logical {
                            request,
                            pins: pins | bit,
                        };
                    }
                    Some(chosen)
                }
            }
        };
        let state = self.state_mut(dc)?;
        state.font_selection = selection;
        state.font = Some(font);
        Ok(previous)
    }

    pub fn select_default_font(&mut self, dc: DcHandle) -> Result<Option<FontHandle>, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SelectStockFont(None))?;
        let state = self.state_mut_for_metafile(dc)?;
        state.font_selection = None;
        Ok(state.font.take())
    }

    pub(crate) fn font(&self, font: FontHandle) -> Result<FontObject<'a>, Error> {
        Ok(*get(&self.fonts, font.0)?)
    }

    pub(crate) fn add_font(&mut self, font: FontObject<'a>) -> Result<FontHandle, Error> {
        insert(&mut self.next_handle, &mut self.fonts, font).map(FontHandle)
    }

    pub fn create_rect_rgn(&mut self, rect: Rect) -> Result<RegionHandle, Error> {
        self.add_region(Region::rectangle(rect.normalized()))
    }

    pub(crate) fn add_region(&mut self, region: Region) -> Result<RegionHandle, Error> {
        insert(&mut self.next_handle, &mut self.regions, region).map(RegionHandle)
    }

    pub fn region(&self, region: RegionHandle) -> Result<&Region, Error> {
        get(&self.regions, region.0).or_else(|_| self.owned_visibility(region))
    }

    pub fn combine_rgn(
        &mut self,
        output: RegionHandle,
        left: RegionHandle,
        right: RegionHandle,
        mode: CombineMode,
    ) -> Result<RegionKind, Error> {
        // Copy uses only the first source.
        let left = self.region(left)?;
        let result = if mode == CombineMode::Copy {
            *left
        } else {
            left.combine(self.region(right)?, mode)?
        };
        self.replace_region(output, result)?;
        Ok(result.kind())
    }

    pub fn offset_rgn(
        &mut self,
        region: RegionHandle,
        delta: Point,
    ) -> Result<RegionKind, Error> {
        let result = self.region(region)?.offset(delta)?;
        self.replace_region(region, result)?;
        Ok(result.kind())
    }

    pub fn select_clip_rgn(
        &mut self,
        dc: DcHandle,
        region: Option<RegionHandle>,
    ) -> Result<RegionKind, Error> {
        let clip = region
            .map(|region| self.region(region).copied())
            .transpose()?;
        let record = RegionRecord::SelectClip(
            clip.as_ref()
                .map(|region| RegionData::Rectangles(region.rectangles())),
        );
        if self.metafiles.record(dc, MetafileCommand::Region(record))? {
            return Ok(RegionKind::Empty);
        }
        self.set_clip_region(dc, clip.as_ref())
    }

    pub(crate) fn set_clip_region(
        &mut self,
        dc: DcHandle,
        clip: Option<&Region>,
    ) -> Result<RegionKind, Error> {
        let context = get(&self.contexts, dc.0)?;
        let visible =
            self.clip_with(dc, clip, context.visible.clip(), context.device_origin)?;
        self.state_mut(dc)?.clip = clip.copied();
        Ok(visible.kind())
    }

    pub fn exclude_clip_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
    ) -> Result<RegionKind, Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::ExcludeClipRect(rect))?
        {
            return Ok(RegionKind::Empty);
        }
        self.change_clip_rect(dc, rect, CombineMode::Diff)
    }

    pub fn intersect_clip_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
    ) -> Result<RegionKind, Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::IntersectClipRect(rect))?
        {
            return Ok(RegionKind::Empty);
        }
        self.change_clip_rect(dc, rect, CombineMode::And)
    }

    fn change_clip_rect(
        &mut self,
        dc: DcHandle,
        rect: Rect,
        mode: CombineMode,
    ) -> Result<RegionKind, Error> {
        let context = get(&self.contexts, dc.0)?;
        let origin = context.device_origin;
        let operand = if rect.is_empty() {
            Region::EMPTY
        } else {
            Region::rectangle(context.state.mapping.map_rect(rect)?.normalized())
        };
        let result = match (context.state.clip.as_ref(), mode) {
            (Some(clip), _) => clip.combine(&operand, mode)?,
            (None, CombineMode::And) => operand,
            (None, _) => {
                let bounds = self.surface_bounds(dc)?;
                let relative = Region::rectangle(Rect::new(
                    bounds.left.saturating_sub(origin.x),
                    bounds.top.saturating_sub(origin.y),
                    bounds.right.saturating_sub(origin.x),
                    bounds.bottom.saturating_sub(origin.y),
                ));
                relative.combine(&operand, mode)?
            }
        };
        let kind = self
            .clip_with(dc, Some(&result), context.visible.clip(), origin)?
            .kind();
        self.state_mut(dc)?.clip = Some(result);
        Ok(kind)
    }

    pub fn offset_clip_rgn(
        &mut self,
        dc: DcHandle,
        delta: Point,
    ) -> Result<RegionKind, Error> {
        if self
            .metafiles
            .record(dc, MetafileCommand::OffsetClipRegion(delta))?
        {
            return Ok(RegionKind::Empty);
        }
        let context = get(&self.contexts, dc.0)?;
        let offset = context.state.mapping.map_delta(delta)?;
        let Some(clip) = &context.state.clip else {
            return Ok(self.effective_region(dc, context)?.kind());
        };
        let moved = clip.offset(offset)?;
        let visible = self.clip_with(
            dc,
            Some(&moved),
            context.visible.clip(),
            context.device_origin,
        )?;
        self.state_mut(dc)?.clip = Some(moved);
        Ok(visible.kind())
    }

    pub fn clip_box(&self, dc: DcHandle) -> Result<(RegionKind, Rect), Error> {
        let (clip, mapping) = self.clipped_region(dc)?;
        let kind = clip.kind();
        let rect = if kind == RegionKind::Empty {
            Rect::default()
        } else {
            mapping.unmap_rect(clip.bounds())?
        };
        Ok((kind, rect))
    }

    pub fn point_visible(&self, dc: DcHandle, point: Point) -> Result<bool, Error> {
        let (region, mapping) = self.clipped_region(dc)?;
        Ok(region.contains(mapping.logical_to_device(point)?))
    }

    pub fn rect_visible(&self, dc: DcHandle, rect: Rect) -> Result<bool, Error> {
        let (region, mapping) = self.clipped_region(dc)?;
        Ok(!rect.is_empty() && region.intersects(mapping.map_rect(rect)?.normalized()))
    }

    fn clipped_region(&self, dc: DcHandle) -> Result<(Region, Mapping), Error> {
        let context = get(&self.contexts, dc.0)?;
        let region = self.effective_region(dc, context)?;
        Ok((
            region,
            context
                .state
                .mapping
                .with_device_origin(context.device_origin),
        ))
    }

    pub fn mapping(&self, dc: DcHandle) -> Result<Mapping, Error> {
        Ok(self.state(dc)?.mapping)
    }

    /// Installs a native custom mapping. Passing `Mapping::TEXT` selects MM_TEXT.
    pub fn set_mapping(&mut self, dc: DcHandle, mapping: Mapping) -> Result<Mapping, Error> {
        let state = self.state_mut(dc)?;
        state.map_mode = if mapping == Mapping::TEXT {
            MapMode::Text
        } else {
            MapMode::Anisotropic
        };
        Ok(core::mem::replace(&mut state.mapping, mapping))
    }

    pub fn device_metrics(&self, dc: DcHandle) -> Result<Option<DeviceMetrics>, Error> {
        Ok(get(&self.contexts, dc.0)?.metrics)
    }

    pub fn map_mode(&self, dc: DcHandle) -> Result<MapMode, Error> {
        Ok(self.state(dc)?.map_mode)
    }

    pub fn set_map_mode(&mut self, dc: DcHandle, mode: MapMode) -> Result<MapMode, Error> {
        let context = get_mut(&mut self.contexts, dc.0)?;
        let state = &mut context.state;
        let mut metrics = context.metrics;
        if metrics.is_none()
            && self.metafiles.is_recording(dc)
            && !matches!(
                mode,
                MapMode::Text | MapMode::Isotropic | MapMode::Anisotropic
            )
        {
            // A metric mode is evaluated again against the playback device.
            // Use one pixel per millimeter for queries made while recording.
            metrics = Some(DeviceMetrics::new(Point::new(1, 1), Point::new(1, 1))?);
        }
        let mapping = state.mapping.with_mode(mode, metrics)?;
        self.metafiles
            .record(dc, MetafileCommand::SetMapMode(mode))?;
        state.mapping = mapping;
        Ok(core::mem::replace(&mut state.map_mode, mode))
    }

    pub fn window_origin(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.mapping(dc)?.window_origin())
    }
    pub fn viewport_origin(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.mapping(dc)?.viewport_origin())
    }
    pub fn window_extent(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.mapping(dc)?.window_extent())
    }
    pub fn viewport_extent(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.mapping(dc)?.viewport_extent())
    }

    pub fn set_window_origin(&mut self, dc: DcHandle, origin: Point) -> Result<Point, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetWindowOrigin(origin))?;
        let mapping = &mut self.state_mut_for_metafile(dc)?.mapping;
        let old = mapping.window_origin();
        *mapping = mapping.with_window_origin(origin);
        Ok(old)
    }

    pub fn offset_window_origin(
        &mut self,
        dc: DcHandle,
        delta: Point,
    ) -> Result<Point, Error> {
        self.offset_org(dc, CoordinateSpace::Window, delta)
    }

    pub fn set_viewport_origin(
        &mut self,
        dc: DcHandle,
        origin: Point,
    ) -> Result<Point, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetViewportOrigin(origin))?;
        let mapping = &mut self.state_mut_for_metafile(dc)?.mapping;
        let old = mapping.viewport_origin();
        *mapping = mapping.with_viewport_origin(origin);
        Ok(old)
    }

    pub fn offset_viewport_origin(
        &mut self,
        dc: DcHandle,
        delta: Point,
    ) -> Result<Point, Error> {
        self.offset_org(dc, CoordinateSpace::Viewport, delta)
    }

    pub fn set_window_extent(&mut self, dc: DcHandle, extent: Point) -> Result<Point, Error> {
        self.set_win_view_ext(dc, CoordinateSpace::Window, extent)
    }

    pub fn set_viewport_extent(
        &mut self,
        dc: DcHandle,
        extent: Point,
    ) -> Result<Point, Error> {
        self.set_win_view_ext(dc, CoordinateSpace::Viewport, extent)
    }

    pub fn scale_window_extent(
        &mut self,
        dc: DcHandle,
        numerator: Point,
        denominator: Point,
    ) -> Result<Point, Error> {
        self.scale_ext(dc, CoordinateSpace::Window, numerator, denominator)
    }

    pub fn scale_viewport_extent(
        &mut self,
        dc: DcHandle,
        numerator: Point,
        denominator: Point,
    ) -> Result<Point, Error> {
        self.scale_ext(dc, CoordinateSpace::Viewport, numerator, denominator)
    }

    pub fn lp_to_dp(&self, dc: DcHandle, points: &mut [Point]) -> Result<(), Error> {
        self.dp_xlate(dc, Translation::LogicalToDevice, points)
    }

    pub fn dp_to_lp(&self, dc: DcHandle, points: &mut [Point]) -> Result<(), Error> {
        self.dp_xlate(dc, Translation::DeviceToLogical, points)
    }

    pub fn rel_abs(&self, dc: DcHandle) -> Result<RelAbs, Error> {
        Ok(self.state(dc)?.rel_abs)
    }
    pub fn set_rel_abs(&mut self, dc: DcHandle, mode: RelAbs) -> Result<RelAbs, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetRelAbs(mode))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.rel_abs,
            mode,
        ))
    }

    pub fn current_position(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.state(dc)?.position)
    }
    pub fn move_to(&mut self, dc: DcHandle, point: Point) -> Result<Point, Error> {
        self.metafiles.record(dc, MetafileCommand::MoveTo(point))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.position,
            point,
        ))
    }

    pub fn rop2(&self, dc: DcHandle) -> Result<Rop2, Error> {
        Ok(self.state(dc)?.rop2)
    }
    pub fn set_rop2(&mut self, dc: DcHandle, rop2: Rop2) -> Result<Rop2, Error> {
        self.metafiles.record(dc, MetafileCommand::SetRop2(rop2))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.rop2,
            rop2,
        ))
    }

    pub fn stretch_blt_mode(&self, dc: DcHandle) -> Result<StretchBltMode, Error> {
        Ok(self.state(dc)?.stretch_blt_mode)
    }
    pub fn set_stretch_blt_mode(
        &mut self,
        dc: DcHandle,
        mode: StretchBltMode,
    ) -> Result<StretchBltMode, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetStretchBltMode(mode))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.stretch_blt_mode,
            mode,
        ))
    }

    pub fn background_mode(&self, dc: DcHandle) -> Result<BackgroundMode, Error> {
        Ok(self.state(dc)?.background_mode)
    }
    pub fn set_background_mode(
        &mut self,
        dc: DcHandle,
        mode: BackgroundMode,
    ) -> Result<BackgroundMode, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetBkMode(mode))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.background_mode,
            mode,
        ))
    }
    pub fn poly_fill_mode(&self, dc: DcHandle) -> Result<FillMode, Error> {
        Ok(self.state(dc)?.fill_mode)
    }
    pub fn set_poly_fill_mode(
        &mut self,
        dc: DcHandle,
        mode: FillMode,
    ) -> Result<FillMode, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetPolyFillMode(mode))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.fill_mode,
            mode,
        ))
    }
    pub fn background_color(&self, dc: DcHandle) -> Result<ColorRef, Error> {
        Ok(self.state(dc)?.background)
    }
    pub fn set_background_color(
        &mut self,
        dc: DcHandle,
        color: ColorRef,
    ) -> Result<ColorRef, Error> {
        let recorded = self
            .metafiles
            .record(dc, MetafileCommand::SetBkColor(color))?;
        let context = get(&self.contexts, dc.0)?;
        if !recorded
            && context.profile == DeviceProfile::Hercules
            && context.profile.nearest_color(context.state.background)
                != context.profile.nearest_color(color)
        {
            self.realize_brush(dc, context.state.brush, color)?;
        }
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.background,
            color,
        ))
    }
    pub fn text_color(&self, dc: DcHandle) -> Result<ColorRef, Error> {
        Ok(self.state(dc)?.text)
    }
    pub fn set_text_color(
        &mut self,
        dc: DcHandle,
        color: ColorRef,
    ) -> Result<ColorRef, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetTextColor(color))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.text,
            color,
        ))
    }
    pub fn brush_origin(&self, dc: DcHandle) -> Result<Point, Error> {
        Ok(self.state(dc)?.brush_origin)
    }
    pub fn set_brush_origin(&mut self, dc: DcHandle, origin: Point) -> Result<Point, Error> {
        self.metafiles
            .record(dc, MetafileCommand::SetBrushOrigin(origin))?;
        Ok(core::mem::replace(
            &mut self.state_mut_for_metafile(dc)?.brush_origin,
            origin,
        ))
    }

    pub(crate) fn pen(&self, pen: PenHandle) -> Result<Option<ColorRef>, Error> {
        let pen = self.log_pen(pen)?;
        Ok((pen.style != PenStyle::Null).then_some(pen.color))
    }

    pub(crate) fn log_pen(&self, pen: PenHandle) -> Result<LogPen, Error> {
        Ok(match pen {
            PenHandle::NULL | PenHandle::OEM_SPARE_NULL => LogPen {
                style: PenStyle::Null,
                ..LogPen::solid(ColorRef::WHITE)
            },
            PenHandle::BLACK => LogPen::solid(ColorRef::BLACK),
            PenHandle::WHITE => LogPen::solid(ColorRef::WHITE),
            _ => *get(&self.pens, pen.0)?,
        })
    }

    pub(crate) fn brush(&self, brush: BrushHandle) -> Result<Brush, Error> {
        match Self::stock_brush(brush) {
            Some(stock) => Ok(stock),
            None => Ok(get(&self.brushes, brush.0)?.paint),
        }
    }

    pub(crate) fn log_brush(&self, brush: BrushHandle) -> Result<LogBrush, Error> {
        Ok(match Self::stock_brush(brush) {
            Some(Brush::Solid(color)) => LogBrush::solid(color),
            Some(Brush::Null) => LogBrush {
                style: BrushStyle::Hollow,
                color: ColorRef::BLACK,
                hatch: 0,
            },
            Some(_) => unreachable!(),
            None => get(&self.brushes, brush.0)?.logical,
        })
    }

    fn stock_brush(brush: BrushHandle) -> Option<Brush> {
        Some(match brush {
            BrushHandle::NULL => Brush::Null,
            BrushHandle::WHITE => Brush::Solid(ColorRef::WHITE),
            BrushHandle::LIGHT_GRAY => Brush::Solid(ColorRef::rgb(192, 192, 192)),
            BrushHandle::GRAY => Brush::Solid(ColorRef::rgb(128, 128, 128)),
            BrushHandle::DARK_GRAY => Brush::Solid(ColorRef::rgb(64, 64, 64)),
            BrushHandle::BLACK => Brush::Solid(ColorRef::BLACK),
            _ => return None,
        })
    }

    pub(crate) fn state(&self, dc: DcHandle) -> Result<State, Error> {
        Ok(get(&self.contexts, dc.0)?.state)
    }
    pub(crate) fn state_mut(&mut self, dc: DcHandle) -> Result<&mut State, Error> {
        self.metafiles.reject_recording(dc)?;
        self.state_mut_for_metafile(dc)
    }
    pub(crate) fn state_mut_for_metafile(
        &mut self,
        dc: DcHandle,
    ) -> Result<&mut State, Error> {
        Ok(&mut get_mut(&mut self.contexts, dc.0)?.state)
    }
    fn context_index(&self, dc: DcHandle) -> Result<usize, Error> {
        find(&self.contexts, dc.0)
    }

    /// Resolve a DC handle received through an application message.
    pub fn dc_from_raw(&self, raw: u32) -> Result<DcHandle, Error> {
        let dc = DcHandle(raw);
        self.context_index(dc)?;
        Ok(dc)
    }

    /// Resolve a brush handle returned through an application message.
    pub fn brush_from_raw(&self, raw: u32) -> Result<BrushHandle, Error> {
        let brush = BrushHandle(raw);
        self.log_brush(brush)?;
        Ok(brush)
    }

    pub(crate) fn target(&self, dc: DcHandle) -> Result<Target, Error> {
        let index = self.context_index(dc)?;
        self.metafiles.reject_recording(dc)?;
        let context = &self.contexts[index].as_ref().unwrap().value;
        self.check_drawable(context)?;
        context
            .state
            .bitmap
            .map_or(Ok(Target::DefaultPixel(index)), |bitmap| {
                find(&self.bitmaps, bitmap.0).map(Target::Bitmap)
            })
    }

    fn check_drawable(&self, context: &Context) -> Result<(), Error> {
        let owner = match context.output {
            ContextOutput::Information => return Err(Error::InvalidParameter),
            ContextOutput::DisplayView(display) => get(&self.contexts, display.0)?,
            _ => context,
        };
        if owner.suspended {
            return Err(Error::InvalidParameter);
        }
        Ok(())
    }

    pub(crate) fn size(&self, target: Target) -> Size {
        match target {
            Target::Bitmap(index) => self.bitmaps[index].as_ref().unwrap().value.size,
            Target::DefaultPixel(_) => Size::ONE,
        }
    }

    pub(crate) fn pixels(&self, target: Target) -> ReadPixels<'_> {
        target_pixels(&self.bitmaps, &self.contexts, target)
    }

    pub(crate) fn pixels_for_recording(
        &mut self,
        target: Target,
    ) -> (&mut MetafileStore<'a>, ReadPixels<'_>) {
        (
            &mut self.metafiles,
            target_pixels(&self.bitmaps, &self.contexts, target),
        )
    }

    pub(crate) fn pixels_mut(&mut self, target: Target) -> DrawPixels<'_> {
        target_pixels_mut(&mut self.bitmaps, &mut self.contexts, target)
    }

    pub(crate) fn pixels_for_text(
        &mut self,
        target: Target,
    ) -> (&FontCatalog<'a>, DrawPixels<'_>) {
        (
            &self.font_catalog,
            target_pixels_mut(&mut self.bitmaps, &mut self.contexts, target),
        )
    }

    fn ensure_unused(&self, object: Object) -> Result<(), Error> {
        if matches!(object, Object::Region(region) if self.owned_visibility(region).is_ok())
            || self.contexts.iter().flatten().any(|ctx| {
                ctx.value.state.uses(object)
                    || ctx.value.locked.is_some_and(|locked| locked.uses(object))
            })
            || self
                .saved
                .iter()
                .flatten()
                .any(|slot| slot.state.uses(object))
        {
            Err(Error::InUse)
        } else {
            Ok(())
        }
    }
}

fn target_pixels_mut<'s>(
    bitmaps: &'s mut [Option<Entry<Bitmap<'_>>>],
    contexts: &'s mut [Option<Entry<Context>>],
    target: Target,
) -> DrawPixels<'s> {
    match target {
        Target::Bitmap(index) => {
            let bitmap = &mut bitmaps[index].as_mut().unwrap().value;
            match &mut bitmap.storage {
                BitmapStorage::Pixels(pixels) => DrawPixels::Colors(pixels),
                BitmapStorage::Packed(bytes) => {
                    DrawPixels::Planes(Planar::from_info(bitmap.info).unwrap(), bytes)
                }
                BitmapStorage::Discarded => unreachable!(),
            }
        }
        Target::DefaultPixel(index) => DrawPixels::Colors(core::slice::from_mut(
            &mut contexts[index].as_mut().unwrap().value.default_pixel,
        )),
    }
}

fn target_pixels<'s>(
    bitmaps: &'s [Option<Entry<Bitmap<'_>>>],
    contexts: &'s [Option<Entry<Context>>],
    target: Target,
) -> ReadPixels<'s> {
    match target {
        Target::Bitmap(index) => bitmaps[index]
            .as_ref()
            .unwrap()
            .value
            .read_pixels()
            .unwrap(),
        Target::DefaultPixel(index) => ReadPixels::Colors(core::slice::from_ref(
            &contexts[index].as_ref().unwrap().value.default_pixel,
        )),
    }
}

fn default_visible_bounds(
    bitmaps: &[Option<Entry<Bitmap<'_>>>],
    output: ContextOutput,
    bitmap: Option<BitmapHandle>,
) -> Result<Rect, Error> {
    if output == ContextOutput::Information {
        return Ok(Rect::new(0, 0, 0, 0));
    }
    let size = match bitmap {
        Some(bitmap) => get(bitmaps, bitmap.0)?.size,
        None => Size::ONE,
    };
    Ok(size.bounds())
}

impl Default for Gdi<'_> {
    fn default() -> Self {
        Self::new()
    }
}

fn insert<T>(next: &mut u32, slots: &mut [Option<Entry<T>>], value: T) -> Result<u32, Error> {
    let vacant = slots
        .iter_mut()
        .find(|slot| slot.is_none())
        .ok_or(Error::Capacity)?;
    let id = next_object_id(next)?;
    *vacant = Some(Entry { id, value });
    Ok(id)
}

fn next_object_id(next: &mut u32) -> Result<u32, Error> {
    let id = *next;
    if id >= STOCK_FONT_BASE {
        return Err(Error::Capacity);
    }
    *next = id + 1;
    Ok(id)
}

fn find<T>(slots: &[Option<Entry<T>>], id: u32) -> Result<usize, Error> {
    slots
        .iter()
        .position(|slot| slot.as_ref().is_some_and(|entry| entry.id == id))
        .ok_or(Error::InvalidHandle)
}

fn get<T>(slots: &[Option<Entry<T>>], id: u32) -> Result<&T, Error> {
    Ok(&slots[find(slots, id)?].as_ref().unwrap().value)
}

fn get_mut<T>(slots: &mut [Option<Entry<T>>], id: u32) -> Result<&mut T, Error> {
    let index = find(slots, id)?;
    Ok(&mut slots[index].as_mut().unwrap().value)
}

fn scale_extent(old: Point, numerator: Point, denominator: Point) -> Result<Point, Error> {
    Ok(Point::new(
        mul_div(old.x, numerator.x, denominator.x)?,
        mul_div(old.y, numerator.y, denominator.y)?,
    ))
}

fn convert_points(
    points: &mut [Point],
    convert: impl Fn(Point) -> Result<Point, Error>,
) -> Result<(), Error> {
    for &point in points.iter() {
        convert(point)?;
    }
    for point in points {
        *point = convert(*point)?;
    }
    Ok(())
}
