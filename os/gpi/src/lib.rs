//! OS/2 1.1 GPI presentation-space drawing core.
//!
//! The presentation space (PS) owns the drawing state a guest application
//! changes through GPI calls: the logical colour table, the foreground and
//! background colours, the mix mode, the current position, line attributes and a bounded save/restore stack. Drawing
//! primitives rasterise into a borrowed, packed 8-bit-per-pel surface that
//! the caller owns. The core is device-neutral.
//!
//! With the identity transform world coordinates coincide with device coordinates with the origin at the bottom-left
//! corner, `x` growing right and `y` growing up. Every entry point
//! validates its input and reports [`GpiError`] instead of panicking.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpiError(pub u16);

impl GpiError {
    pub const STOP_DRAW_OCCURRED: Self = Self(12);
    pub const CAPACITY: Self = Self(10);
    pub const UNSUPPORTED: Self = Self(11);
    pub const INVALID_HANDLE: Self = Self(1);
    pub const INVALID_PARAMETER: Self = Self(2);
    pub const INVALID_COLOR: Self = Self(3);
    pub const INVALID_MIX: Self = Self(4);
    pub const INVALID_SURFACE: Self = Self(5);
    pub const STACK_OVERFLOW: Self = Self(6);
    pub const STACK_UNDERFLOW: Self = Self(7);
    pub const INVALID_LINE_STYLE: Self = Self(8);
    pub const INVALID_BOX_STYLE: Self = Self(9);
    pub const METAFILE_IN_USE: Self = Self(13);
    pub const DEVICE_ERROR: Self = Self(14);
}

pub type GpiResult<T> = Result<T, GpiError>;

pub use dcpu32_pmgre::{MixMode, Rgb};

/// A point in device coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// A rectangle in device coordinates. `right` and `top` are exclusive.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(C)]
pub struct Rect {
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
    pub top: i32,
}

impl Rect {
    pub const fn new(left: i32, bottom: i32, right: i32, top: i32) -> Self {
        Self {
            left,
            bottom,
            right,
            top,
        }
    }

    pub fn width(self) -> i32 {
        self.right.saturating_sub(self.left)
    }

    pub fn height(self) -> i32 {
        self.top.saturating_sub(self.bottom)
    }

    pub fn is_empty(self) -> bool {
        self.right <= self.left || self.top <= self.bottom
    }

    fn contains(self, point: Point) -> bool {
        point.x >= self.left && point.x < self.right && point.y >= self.bottom && point.y < self.top
    }

    fn enclosing(self, other: Self) -> Self {
        Self::new(
            self.left.min(other.left),
            self.bottom.min(other.bottom),
            self.right.max(other.right),
            self.top.max(other.top),
        )
    }

    fn intersection(self, other: Self) -> Option<Self> {
        let clipped = Self::new(
            self.left.max(other.left),
            self.bottom.max(other.bottom),
            self.right.min(other.right),
            self.top.min(other.top),
        );
        if clipped.is_empty() {
            None
        } else {
            Some(clipped)
        }
    }
}

/// Cosmetic line types in device pels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineStyle {
    /// A one-pel line.
    Solid,
    Dot,
    ShortDash,
    DashDot,
    DoubleDot,
    LongDash,
    DashDoubleDot,
    Invisible,
    Alternate,
    /// A one-pel line with the listed on/off runs, starting with `on`.
    Dashed {
        on: u8,
        off: u8,
    },
}

impl LineStyle {
    pub fn from_os2(value: i32) -> Self {
        match value {
            1 => Self::Dot,
            2 => Self::ShortDash,
            3 => Self::DashDot,
            4 => Self::DoubleDot,
            5 => Self::LongDash,
            6 => Self::DashDoubleDot,
            8 => Self::Invisible,
            9 => Self::Alternate,
            _ => Self::Solid,
        }
    }

    #[inline]
    pub const fn os2_code(self) -> Option<u16> {
        Some(match self {
            Self::Dot => 1,
            Self::ShortDash => 2,
            Self::DashDot => 3,
            Self::DoubleDot => 4,
            Self::LongDash => 5,
            Self::DashDoubleDot => 6,
            Self::Solid => 7,
            Self::Invisible => 8,
            Self::Alternate => 9,
            Self::Dashed { .. } => return None,
        })
    }

    // One period, least-significant bit first. Bitmap DCs use the OS/2 EGA profile.
    fn pattern(self, ega: bool) -> (u64, u16) {
        match (self, ega) {
            (Self::Dot, true) => (0x0f, 8),
            (Self::ShortDash, true) => (0xff, 16),
            (Self::DashDot, true) => (0x00f0_0fff, 32),
            (Self::DoubleDot, true) => (0x0000_0f0f, 32),
            (Self::LongDash, true) => (0xfff0_0fff, 32),
            (Self::DashDoubleDot, true) => (0x0f0f_0fff, 32),
            (Self::Dot, false) => (0b001, 3),
            (Self::ShortDash, false) => (0b00111, 5),
            (Self::DashDot, false) => (0b001001111, 9),
            (Self::DoubleDot, false) => (0b000101, 6),
            (Self::LongDash, false) => (0b0001111111, 10),
            (Self::DashDoubleDot, false) => (0b00101001111, 11),
            (Self::Invisible, _) => (0, 1),
            (Self::Alternate, _) => (1, 2),
            (Self::Solid, _) => (1, 1),
            (Self::Dashed { on, off }, _) => (0, u16::from(on) + u16::from(off)),
        }
    }
}

impl Default for LineStyle {
    fn default() -> Self {
        Self::Solid
    }
}

/// Fill and border selection used by [`Gpi::draw_box`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BoxStyle {
    /// Border in the foreground colour, interior untouched.
    #[default]
    Frame,
    /// Solid area fill.
    Fill,
    /// Draw both the area fill and the outline.
    FrameFill,
}

/// Bounded save/restore stack shared by every presentation space.
pub const SAVE_DEPTH: usize = 8;
pub const AM_NOPRESERVE: i32 = 0;
pub const AM_PRESERVE: i32 = 1;
const ATTRIBUTE_DEPTH: usize = 32;

/// A logical colour table entry. The colour is realised to the nearest
/// value the surface can display when it is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalColor {
    pub rgb: Rgb,
    pub nearest: Rgb,
}

mod aperture;
pub use aperture::PickData;
pub mod arc;
mod attrs;
pub use attrs::{CHDIRN_BOTTOMTOP, CHDIRN_DEFAULT, CHDIRN_LEFTRIGHT, CHDIRN_RIGHTLEFT, CHDIRN_TOPBOTTOM, CM_DEFAULT, CM_MODE1, CM_MODE2, CM_MODE3, LineAttribute};
pub mod bitmap;
mod codepage;
pub mod color;
pub mod device;
#[cfg(feature = "pm-paint")]
pub mod window_raster;
pub mod pmgre;
pub mod pointer;
mod printer;
pub use dcpu32_ne_resources::os2::Exports;

/// Bind a PMGPI point operation using the module's NE name tables.
pub fn resolve_point(
    exports: &Exports<'_>,
    name: &[u8],
) -> GpiResult<fn(&mut Gpi<'_>, Point) -> GpiResult<()>> {
    if exports.module != b"PMGPI" {
        return Err(GpiError::INVALID_HANDLE);
    }
    match exports
        .named_entry(name)
        .map_err(|_| GpiError::INVALID_PARAMETER)?
        .map(|entry| entry.ordinal)
    {
        Some(126 | 128) => Ok(|ps, p| ps.set_position(p)),
        Some(129) => Ok(|ps, p| ps.line(p)),
        Some(199) => Ok(|ps, p| ps.marker(p)),
        Some(216) => Ok(|ps, p| ps.set_pel_at(p)),
        _ => Err(GpiError::UNSUPPORTED),
    }
}
pub use pmgre::DeviceContext;
pub mod font;
#[cfg(feature = "fontations")]
pub mod opentype;
mod coverage;
pub mod logical_font;
pub mod marker;
pub mod metafile;
pub mod path;
mod pattern;
pub mod region;
pub mod segment_memory;
pub mod segments;
pub mod transform;
use region::{ClipRegion, Region};

extern crate alloc;
#[cfg(feature = "pm-paint")]
use alloc::boxed::Box;
use transform::{MatrixLf, MatrixMode};

/// Caller-owned stop condition for a presentation space controlled by another thread.
#[derive(Default)]
pub struct StopDraw(core::sync::atomic::AtomicBool);

impl StopDraw {
    pub const fn new() -> Self {
        Self(core::sync::atomic::AtomicBool::new(false))
    }

    pub fn set_stop_draw(&self, stop: bool) {
        self.0.store(stop, core::sync::atomic::Ordering::Relaxed);
    }

    pub fn query_stop_draw(&self) -> bool {
        self.0.load(core::sync::atomic::Ordering::Relaxed)
    }
}

pub const DCTL_ERASE: i32 = 1;
pub const DCTL_BOUNDARY: i32 = 3;
const EMPTY_BOUNDARY: Rect = Rect::new(i32::MAX, i32::MAX, i32::MIN, i32::MIN);

fn point_bounds(points: &[Point]) -> Rect {
    points.iter().fold(EMPTY_BOUNDARY, |bounds, p| {
        bounds.enclosing(Rect::new(p.x, p.y, p.x, p.y))
    })
}
pub const DCTL_DISPLAY: i32 = 2;
pub const DCTL_DYNAMIC: i32 = 4;
pub const DCTL_CORRELATE: i32 = 5;

enum SurfaceKind {
    Indexed,
    Memory,
    Metafile,
    QueuedMetafile,
    Hercules,
}

pub struct Gpi<'a> {
    system_colors: [u32; color::SYSTEM_COLORS.len()],
    boundary_enabled: bool,
    boundary: Rect,
    erase_before_draw: bool,
    erase_generation: u64,
    refresh_dynamics: bool,
    display_enabled: bool,
    correlate_enabled: bool,
    page_size: Point,
    page_units: u32,
    coordinate_format: metafile::CoordinateFormat,
    micro: bool,
    compatible_segments: bool,
    open_segment_draw_mode: Option<segments::DrawMode>,
    associated: bool,
    native_hdc: usize,
    request_active: bool,
    default_viewport: Rect,
    surface: DeviceContext<'a>,
    picking: Option<bool>,
    direct_pick: Option<aperture::DirectPick>,
    pick_tags: [i32; aperture::DIRECT_PICK_CAPACITY],
    pick_count: usize,
    segment_picks: Option<aperture::SegmentPicks>,
    region_device: Option<core::num::NonZeroU32>,
    #[cfg(feature = "pm-paint")]
    paint_damage_clip: Option<Box<Region>>,
    initial_code_page: u16,
    local_stop: StopDraw,
    shared_stop: Option<&'a StopDraw>,
    interruptible: bool,
    dynamic_mix: bool,
    fonts: logical_font::FontCatalog<'a>,
    set_ids: [Option<logical_font::SetBinding<'a>>; 254],
    path: path::Path,
    path_generation: u32,
    metafile_clip_storage: Option<&'a mut [path::ClipPath<'a>]>,
    state: SavedState<'a>,
    attr_stack: [SavedAttribute; ATTRIBUTE_DEPTH],
    attr_depth: usize,
    attr_base: usize,
    saves: [Option<SavedState<'a>>; SAVE_DEPTH],
    saved_path_generations: [u32; SAVE_DEPTH],
    depth: usize,
}

/// An active PMGPI request. Dropping it releases the presentation space.
pub struct GpiRequest<'call, 'storage> {
    ps: &'call mut Gpi<'storage>,
}

impl<'storage> GpiRequest<'_, 'storage> {
    pub fn presentation(&mut self) -> &mut Gpi<'storage> {
        self.ps
    }
}

impl Drop for GpiRequest<'_, '_> {
    fn drop(&mut self) {
        self.ps.request_active = false;
    }
}

impl<'storage> Gpi<'storage> {
    pub fn start_request(
        &mut self, segments: &segments::SegmentStore<'_>, mask: u32,
    ) -> GpiResult<GpiRequest<'_, 'storage>> {
        use segments::{DrawMode, SegmentAttr};

        if self.request_active {
            return Err(GpiError(0x20dd));
        }
        let open = segments.open_segment();
        let element = segments.has_open_element();
        let mode = segments.draw_mode();
        let visible = open.is_some_and(|id| segments.segment_attr(id, SegmentAttr::Visible) == Ok(true));
        let draws = open.is_none() || visible && mode.draws();
        let retains = open.is_some() && (!visible || mode.retains());
        // The last failed check in the OS/2 dispatcher supplies the error.
        let checks = [
            (0x0200, draws && retains, 0x20cf),
            (0x4000, !retains, 0x207c),
            (0x10000, mode == DrawMode::Retain, 0x20cf),
            (0x20000, mode == DrawMode::Draw, 0x20cb),
            (0x2000, draws, 0x207c),
            (0x0020, open.is_none(), 0x207d),
            (0x0040, open.is_some(), 0x20d0),
            (0x40000, open.is_some(), 0x20c7),
            (0x0080, !element, 0x2079),
            (0x0100, element, 0x2079),
        ];
        if let Some((_, _, error)) = checks.into_iter().rev()
            .find(|&(flag, allowed, _)| mask & flag != 0 && !allowed)
        {
            return Err(GpiError(error));
        }
        self.request_active = true;
        Ok(GpiRequest { ps: self })
    }
}

#[derive(Clone, Copy)]
enum SavedAttribute {
    Model(MatrixLf),
    Position(Point),
    Color { index: i32, character: Option<i32>, background: bool, validate_index: bool },
    Mix { mode: MixMode, character: Option<MixMode>, background: bool },
    LineStyle(LineStyle),
    CosmeticWidth(i32),
    GeometricWidth(i32),
    LineEnd(path::LineEnd),
    LineJoin(path::LineJoin),
    MarkerSymbol(u8),
    MarkerSet(u8),
    MarkerBox(Point),
    CharacterBox(Option<Point>),
    CharacterAngle(Point),
    CharacterShear(Point),
    CharacterMode(u16),
    CharacterDirection(u8),
    CharacterSet(u8),
    CharacterColor(Option<i32>, bool),
    CharacterMix(Option<MixMode>, bool),
    Pattern(u8),
    PatternSet(u8),
    PatternReference(Point),
    ArcParams(arc::ArcParams),
}

#[derive(Clone, Copy)]
struct SavedState<'a> {
    aperture: Rect,
    tag: i32,
    char_set: u8,
    char_mode: u16,
    char_direction: u8,
    char_angle: Point,
    char_box: Option<Point>,
    char_shear: Point,
    char_paint: attrs::CharPaint,
    marker_set: u8,
    pattern_set: u8,
    pattern: u8,
    pattern_ref: Point,
    back_mix: MixMode,
    marker_symbol: u8,
    marker_box: (i32, i32),
    code_page: u16,
    palette: [LogicalColor; 256],
    color_format: color::ColorFormat,
    realizable: bool,
    loaded_colors: [u32; 8],
    foreground: i32,
    background: i32,
    mix: MixMode,
    position: Point,
    line: LineStyle,
    cosmetic_width: i32,
    geometric_width: i32,
    line_end: path::LineEnd,
    line_join: path::LineJoin,
    phase: u32, // Cosmetic line phase in 1/256-pel units.
    line_joint: Option<Point>,
    arc: arc::ArcParams,
    clip: Rect,
    clip_default: bool,
    field: Rect,
    device_field: Rect,
    field_default: bool,
    limits: Option<Rect>,
    device_limits: Option<[Point; 4]>,
    region: Option<ClipRegion<'a>>,
    clip_path: Option<&'a path::ClipPath<'a>>,
    model: MatrixLf,
    attr_mode: i32,
    view: MatrixLf,
    segment_view: Option<MatrixLf>,
    default_view: MatrixLf,
    viewport: Rect,
}

impl SavedState<'_> {
    fn initial(page: u16, palette: [LogicalColor; 256], clip: Rect, marker_box: (i32, i32)) -> Self {
        SavedState {
            aperture: aperture::INITIAL,
            tag: 0,
            char_set: 0,
            char_mode: CM_MODE1 as u16,
            char_direction: CHDIRN_DEFAULT as u8,
            char_angle: Point::new(1, 0),
            char_box: None,
            char_shear: Point::new(0, 1),
            char_paint: attrs::CharPaint::default(),
            marker_set: 0,
            pattern_set: 0,
            pattern: 0,
            pattern_ref: Point::default(),
            back_mix: MixMode::Leave,
            marker_symbol: 0,
            marker_box,
            code_page: page,
            palette,
            color_format: color::ColorFormat::Default,
            realizable: false,
            loaded_colors: color::DEFAULT_LOADED,
            foreground: -3,
            background: -3,
            mix: MixMode::Overwrite,
            position: Point::default(),
            line: LineStyle::Solid,
            cosmetic_width: 1 << 16,
            geometric_width: 1,
            line_end: path::LineEnd::Round,
            line_join: path::LineJoin::Bevel,
            phase: 0,
            line_joint: None,
            arc: arc::ArcParams::CIRCLE,
            clip,
            clip_default: true,
            field: clip,
            device_field: clip,
            field_default: true,
            limits: None,
            device_limits: None,
            region: None,
            clip_path: None,
            model: MatrixLf::IDENTITY,
            attr_mode: AM_NOPRESERVE,
            view: MatrixLf::IDENTITY,
            segment_view: None,
            default_view: MatrixLf::IDENTITY,
            viewport: clip,
        }
    }
}

impl<'a> Gpi<'a> {
    pub fn set_draw_control(
        &mut self,
        segments: &segments::SegmentStore<'_>,
        control: i32,
        value: i32,
    ) -> GpiResult<()> {
        if let Some(mask) = self.prepare_draw_control(segments, control, value)? {
            pmgre::gre_entry5_draw_control(self, mask, mask * value as u32, 0, pmgre::SET_DRAW_CONTROL)?;
        }
        Ok(())
    }

    /// Apply a local draw control or return the mask to pass to GREENTRY5.
    #[inline]
    pub fn prepare_draw_control(
        &mut self,
        segments: &segments::SegmentStore<'_>,
        control: i32,
        value: i32,
    ) -> GpiResult<Option<u32>> {
        if segments.has_open_segment() || self.path.capturing() || !(0..=1).contains(&value) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.validate_draw_control(control)?;
        if control == DCTL_ERASE {
            self.erase_before_draw = value != 0;
            return Ok(None);
        }
        if control == DCTL_DYNAMIC {
            self.refresh_dynamics = value != 0;
            return Ok(None);
        }
        Self::draw_control_mask(control).map(Some)
    }

    pub fn erase_before_draw(&self) -> bool {
        self.erase_before_draw
    }

    pub fn refresh_dynamics(&self) -> bool {
        self.refresh_dynamics
    }

    pub fn query_draw_control(&mut self, control: i32) -> GpiResult<i32> {
        self.validate_draw_control(control)?;
        if control == DCTL_ERASE {
            return Ok(i32::from(self.erase_before_draw()));
        }
        if control == DCTL_DYNAMIC {
            return Ok(i32::from(self.refresh_dynamics()));
        }
        let mask = Self::draw_control_mask(control)? as i32;
        Ok(i32::from(pmgre::gre_entry3(self, 0, pmgre::QUERY_DRAW_CONTROL)? & mask != 0))
    }

    #[inline(always)]
    pub fn validate_draw_control(&self, control: i32) -> GpiResult<()> {
        if self.is_micro() && matches!(control, DCTL_ERASE | DCTL_DYNAMIC) {
            return Err(GpiError::UNSUPPORTED);
        }
        Ok(())
    }

    fn draw_control_mask(control: i32) -> GpiResult<u32> {
        match control {
            DCTL_DISPLAY => Ok(1),
            DCTL_BOUNDARY => Ok(2),
            DCTL_CORRELATE => Ok(4),
            _ => Err(GpiError::UNSUPPORTED),
        }
    }

    /// Execute a direct graphics operation and return GPI_OK or GPI_HITS.
    /// Retained segment playback calls the underlying primitives directly.
    pub fn draw_status(&mut self, draw: impl FnOnce(&mut Self) -> GpiResult<()>) -> GpiResult<i32> {
        self.draw_status_with_picks(true, draw)
    }

    pub(crate) fn draw_window<T>(&mut self, draw: impl FnOnce(&mut Self) -> GpiResult<T>) -> GpiResult<T> {
        #[cfg(feature = "pm-paint")]
        if let Some(window) = self.surface.window.clone() {
            window.begin()?;
            let result = draw(self);
            let finished = window.end();
            return result.and_then(|value| finished.map(|()| value));
        }
        draw(self)
    }

    fn draw_status_with_picks(
        &mut self, collect_tags: bool, draw: impl FnOnce(&mut Self) -> GpiResult<()>,
    ) -> GpiResult<i32> {
        self.draw_window(|ps| ps.draw_status_inner(collect_tags, draw))
    }

    fn draw_status_inner(
        &mut self, collect_tags: bool, draw: impl FnOnce(&mut Self) -> GpiResult<()>,
    ) -> GpiResult<i32> {
        if !self.correlate_enabled || self.picking.is_some() || self.direct_pick.is_some() {
            return draw(self).map(|()| 1);
        }
        self.direct_pick = Some(aperture::DirectPick {
            aperture: self.device_aperture()?, collect_tags, hit: false, overflow: false,
        });
        let result = draw(self);
        let pick = self.direct_pick.take();
        result?;
        if pick.as_ref().is_some_and(|pick| pick.overflow) {
            return Err(GpiError::CAPACITY);
        }
        Ok(1 + i32::from(pick.is_some_and(|pick| pick.hit)))
    }

    pub fn reset_boundary_data(&mut self) -> GpiResult<()> {
        pmgre::gre_entry4_reset_bounds(self, 1, 0, pmgre::RESET_BOUNDS)
    }

    pub fn query_boundary_data(&self) -> GpiResult<Rect> {
        pmgre::gre_entry5_query_bounds(self, 0, 0, pmgre::QUERY_BOUNDS)
    }

    pub fn take_user_bounds(&mut self) -> Rect {
        core::mem::replace(&mut self.surface.user_bounds, EMPTY_BOUNDARY)
    }

    fn measure_boundaries(&self) -> bool {
        self.picking.is_none() && (self.boundary_enabled || self.surface.user_bounds_enabled)
    }

    fn include_user_device_bounds(&mut self, rect: Rect) -> GpiResult<()> {
        if self.surface.user_bounds_enabled && rect.left <= rect.right && rect.bottom <= rect.top {
            let screen = self.surface.screen_rect(rect)?;
            self.surface.user_bounds = self.surface.user_bounds.enclosing(screen);
        }
        Ok(())
    }

    fn include_user_model_bounds(&mut self, rect: Rect) -> GpiResult<()> {
        use transform::Space;
        if self.surface.user_bounds_enabled && rect.left <= rect.right && rect.bottom <= rect.top {
            let mut corners = [
                Point::new(rect.left, rect.bottom), Point::new(rect.left, rect.top),
                Point::new(rect.right, rect.bottom), Point::new(rect.right, rect.top),
            ];
            self.convert(Space::Model, Space::Device, &mut corners)?;
            self.include_user_device_bounds(point_bounds(&corners))?;
        }
        Ok(())
    }

    fn include_model_bounds(&mut self, rect: Rect) -> GpiResult<()> {
        self.include_user_model_bounds(rect)?;
        if self.boundary_enabled {
            self.boundary = self.boundary.enclosing(rect);
        }
        Ok(())
    }

    fn include_world_points(&mut self, points: &[Point]) -> GpiResult<()> {
        if self.measure_boundaries() {
            self.include_model_bounds(self.world_bounds(points)?)?;
        }
        Ok(())
    }

    fn world_bounds(&self, points: &[Point]) -> GpiResult<Rect> {
        let mut bounds = EMPTY_BOUNDARY;
        for &point in points {
            let p = self.state.model.convert(point)?;
            bounds = bounds.enclosing(Rect::new(p.x, p.y, p.x, p.y));
        }
        Ok(bounds)
    }

    pub fn with_stop_draw(mut self, control: &'a StopDraw) -> Self {
        self.shared_stop = Some(control);
        self
    }

    pub fn stop_draw_control(&self) -> &StopDraw {
        self.shared_stop.unwrap_or(&self.local_stop)
    }

    pub fn set_stop_draw(&self, stop: bool) {
        self.stop_draw_control().set_stop_draw(stop);
    }

    pub fn query_stop_draw(&self) -> bool {
        self.stop_draw_control().query_stop_draw()
    }

    fn check_drawing(&self) -> GpiResult<()> {
        if self.interruptible && self.query_stop_draw() {
            Err(GpiError::STOP_DRAW_OCCURRED)
        } else {
            Ok(())
        }
    }

    fn with_stop_checks<T>(&mut self, draw: impl FnOnce(&mut Self) -> GpiResult<T>) -> GpiResult<T> {
        let previous = self.interruptible;
        self.interruptible = true;
        let result = self
            .check_drawing()
            .and_then(|()| draw(self))
            .and_then(|value| self.check_drawing().map(|()| value));
        self.interruptible = previous;
        result
    }

    /// Create a presentation space over a packed 8-bit surface.
    ///
    /// `colors` is the device palette. Pel values index this slice, so the
    /// slice must be non-empty and have at most 256 entries. A zero-sized
    /// surface is valid and accepts every drawing call as a no-op.
    pub fn new(
        pixels: &'a mut [u8],
        width: u32,
        height: u32,
        colors: &'a [Rgb],
    ) -> GpiResult<Self> {
        Self::new_with_code_page(pixels, width, height, colors, 850)
    }

    /// Bind a software-indexed device with caller-owned physical palette registers.
    pub fn new_with_programmable_palette(
        pixels: &'a mut [u8], width: u32, height: u32,
        defaults: &'a [Rgb], registers: &'a mut [Rgb],
    ) -> GpiResult<Self> {
        if registers.len() != defaults.len() {
            return Err(GpiError::INVALID_SURFACE);
        }
        let mut ps = Self::new(pixels, width, height, defaults)?;
        registers.copy_from_slice(defaults);
        ps.surface.programmable = Some(registers);
        Ok(ps)
    }

    /// Initialize graphics text with the caller's process code page.
    pub fn new_with_code_page(
        pixels: &'a mut [u8],
        width: u32,
        height: u32,
        colors: &'a [Rgb],
        page: u16,
    ) -> GpiResult<Self> {
        Self::new_surface(pixels, width, height, colors, page, SurfaceKind::Indexed)
    }

    fn new_surface(
        pixels: &'a mut [u8],
        width: u32,
        height: u32,
        colors: &'a [Rgb],
        page: u16,
        kind: SurfaceKind,
    ) -> GpiResult<Self> {
        if !codepage::supported(page) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        Ok(Self::from_surface(DeviceContext::new_surface(pixels, width, height, colors, kind)?, page))
    }

    #[inline(always)]
    fn from_surface(surface: DeviceContext<'a>, page: u16) -> Self {
        let extent = surface.device_extent();
        let palette = surface.default_logical_palette();
        let clip = surface.default_clip();
        let marker_box = surface.default_marker_box();
        Self {
            system_colors: color::SYSTEM_COLORS,
            page_size: extent,
            page_units: device::PU_PELS,
            coordinate_format: metafile::CoordinateFormat::PcLong,
            micro: false,
            compatible_segments: false,
            open_segment_draw_mode: None,
            associated: true,
            native_hdc: 0,
            request_active: false,
            default_viewport: clip,
            surface,
            picking: None,
            direct_pick: None,
            pick_tags: [0; aperture::DIRECT_PICK_CAPACITY],
            pick_count: 0,
            segment_picks: None,
            region_device: None,
            #[cfg(feature = "pm-paint")]
            paint_damage_clip: None,
            initial_code_page: page,
            local_stop: StopDraw::new(),
            shared_stop: None,
            interruptible: false,
            dynamic_mix: false,
            boundary_enabled: false,
            boundary: EMPTY_BOUNDARY,
            erase_before_draw: false,
            erase_generation: 0,
            refresh_dynamics: false,
            display_enabled: true,
            correlate_enabled: false,
            fonts: logical_font::FontCatalog::default(),
            set_ids: [const { None }; 254],
            path: path::Path::new(),
            path_generation: 0,
            metafile_clip_storage: None,
            state: SavedState::initial(page, palette, clip, marker_box),
            attr_stack: [SavedAttribute::Model(MatrixLf::IDENTITY); ATTRIBUTE_DEPTH],
            attr_depth: 0,
            attr_base: 0,
            saves: [None; SAVE_DEPTH],
            saved_path_generations: [0; SAVE_DEPTH],
            depth: 0,
        }
    }

    pub fn width(&self) -> i32 {
        self.surface.raster_extent().x
    }

    pub fn height(&self) -> i32 {
        self.surface.raster_extent().y
    }

    /// Borrowed surface pel values in row-major order. Shared printer pages
    /// have no borrowed byte view.
    pub fn pixels(&self) -> &[u8] {
        let count = self.surface.width as usize * self.surface.height as usize;
        self.surface.pixels.get(..count).unwrap_or(&[])
    }

    pub fn device_palette(&self) -> &[Rgb] {
        self.surface.palette()
    }

    // ----- colour table -------------------------------------------------

    pub fn logical_color(&self, index: u8) -> LogicalColor {
        self.state.palette[index as usize]
    }

    /// Set a logical colour table entry. The nearest device colour is
    /// recomputed from the device palette.
    pub fn set_logical_color(&mut self, index: u8, rgb: Rgb) -> GpiResult<()> {
        let nearest = self.surface.nearest(rgb);
        self.state.palette[index as usize] = LogicalColor { rgb, nearest };
        self.state.loaded_colors[usize::from(index) / 32] |= 1 << (index % 32);
        if self.state.color_format == color::ColorFormat::Default {
            self.state.color_format = color::ColorFormat::Indexed;
        }
        Ok(())
    }

    /// Select LCOLF_RGB or the indexed logical colour table.
    pub fn set_rgb_mode(&mut self, direct: bool) {
        self.state.realizable = false;
        self.state.color_format = if direct {
            color::ColorFormat::Rgb
        } else {
            color::ColorFormat::Indexed
        };
        self.reset_paint_colors();
    }

    fn reset_paint_colors(&mut self) {
        self.state.foreground = -3;
        self.state.background = -3;
        self.state.char_paint.foreground = None;
        self.state.char_paint.background = None;
    }

    pub fn set_system_colors(&mut self, colors: [u32; color::SYSTEM_COLORS.len()]) {
        self.system_colors = colors;
    }

    fn resolve(&self, value: i32) -> GpiResult<Rgb> {
        match value {
            -5 | -1 => Ok(self.surface.nearest(Rgb::BLACK)),
            -4 | -2 => Ok(self.surface.nearest(Rgb::WHITE)),
            -3 if self.surface.printer.is_some() || self.surface.queued_metafile => Ok(self.surface.nearest(Rgb::BLACK)),
            -3 => Ok(self.state.palette[7].nearest),
            -26..=-10 => Ok(self.surface.nearest(Rgb::from_u32(self.system_colors[(-10 - value) as usize]))),
            0..=0xffffff if self.state.color_format == color::ColorFormat::Rgb => {
                Ok(self.surface.nearest(Rgb::from_u32(value as u32)))
            }
            0..=255 => Ok(self.state.palette[value as usize].nearest),
            _ => Err(GpiError::INVALID_COLOR),
        }
    }

    fn paint_colors(&self) -> GpiResult<(Rgb, Rgb)> {
        Ok((self.resolve(self.foreground())?, self.resolve_background(self.background())?))
    }

    fn resolve_background(&self, index: i32) -> GpiResult<Rgb> {
        self.resolve(if index == -3 { 0 } else { index })
    }

    pub fn foreground(&self) -> i32 {
        self.state.foreground
    }

    pub fn background(&self) -> i32 {
        self.state.background
    }

    pub fn set_foreground(&mut self, index: i32) -> GpiResult<()> {
        self.apply_color(index, false, self.attr_mode() == AM_PRESERVE)
    }

    pub fn set_background(&mut self, index: i32) -> GpiResult<()> {
        self.apply_color(index, true, self.attr_mode() == AM_PRESERVE)
    }

    fn apply_color(&mut self, index: i32, background: bool, preserve: bool) -> GpiResult<()> {
        if !(-26..=0x00ff_ffff).contains(&index) {
            return Err(GpiError::INVALID_COLOR);
        }
        self.store_color(index, background, preserve)
    }

    fn store_color(&mut self, index: i32, background: bool, preserve: bool) -> GpiResult<()> {
        if preserve && self.attr_depth >= self.attr_stack.len() {
            return Err(GpiError::STACK_OVERFLOW);
        }
        if let Some(recorder) = self.record_graphics()? {
            recorder.color(index, background, preserve)?;
        }
        if preserve {
            let (index, character) = if background {
                (self.state.background, self.state.char_paint.background)
            } else {
                (self.state.foreground, self.state.char_paint.foreground)
            };
            let validate_index = self.resolve(index).is_ok();
            self.push_attribute(SavedAttribute::Color { index, character, background, validate_index })?;
        }
        self.replace_color(index, None, background);
        Ok(())
    }

    fn replace_color(&mut self, index: i32, character: Option<i32>, background: bool) {
        if background {
            self.state.background = index;
            self.state.char_paint.background = character;
        } else {
            self.state.foreground = index;
            self.state.char_paint.foreground = character;
        }
    }

    pub fn mix(&self) -> MixMode {
        if self.dynamic_mix { MixMode::Xor } else { self.state.mix }
    }

    pub fn set_mix(&mut self, mix: MixMode) -> GpiResult<()> {
        self.apply_mix(mix, false, self.attr_mode() == AM_PRESERVE)
    }

    fn apply_mix(&mut self, mode: MixMode, background: bool, preserve: bool) -> GpiResult<()> {
        if preserve && self.attr_depth >= self.attr_stack.len() {
            return Err(GpiError::STACK_OVERFLOW);
        }
        let recorded = if !self.dynamic_mix { mode } else if background { MixMode::Leave } else { MixMode::Xor };
        if let Some(recorder) = self.record_graphics()? {
            recorder.mix(recorded, background, preserve)?;
        }
        if preserve {
            let (mode, character) = if background {
                (self.state.back_mix, self.state.char_paint.back_mix)
            } else {
                (self.state.mix, self.state.char_paint.mix)
            };
            self.push_attribute(SavedAttribute::Mix { mode, character, background })?;
        }
        if !self.dynamic_mix {
            self.replace_mix(mode, None, background);
        }
        Ok(())
    }

    fn replace_mix(&mut self, mode: MixMode, character: Option<MixMode>, background: bool) {
        if background {
            self.state.back_mix = mode;
            self.state.char_paint.back_mix = character;
        } else {
            self.state.mix = mode;
            self.state.char_paint.mix = character;
        }
    }

    /// Set the mix mode by its GPI ordinal.
    #[inline]
    pub fn set_mix_index(&mut self, index: u16) -> GpiResult<()> {
        self.apply_mix_index(index, false, self.attr_mode() == AM_PRESERVE)
    }

    fn apply_mix_index(&mut self, index: u16, background: bool, preserve: bool) -> GpiResult<()> {
        let mode = if background {
            Self::back_mix_mode(index)
        } else {
            MixMode::from_index(index).ok_or(GpiError::INVALID_MIX)?
        };
        self.apply_mix(mode, background, preserve)
    }

    // ----- position and pels --------------------------------------------

    pub fn position(&self) -> Point {
        self.state.position
    }

    #[inline]
    pub fn set_position(&mut self, point: Point) -> GpiResult<()> {
        if !self.path.capturing() || self.path.capturing_path() {
            if let Some(recorder) = self.record_graphics()? {
                recorder.move_to(point)?;
            }
        }
        self.replace_position(point);
        Ok(())
    }

    pub fn set_current_position(&mut self, point: Point) -> GpiResult<()> {
        if self.attr_mode() == AM_PRESERVE {
            return self.push_position(point);
        }
        self.set_position(point)
    }

    fn push_position(&mut self, point: Point) -> GpiResult<()> {
        if self.attr_depth >= self.attr_stack.len() {
            return Err(GpiError::STACK_OVERFLOW);
        }
        if !self.path.capturing() || self.path.capturing_path() {
            if let Some(recorder) = self.record_graphics()? {
                recorder.push_position(point)?;
            }
        }
        self.push_attribute(SavedAttribute::Position(self.position()))?;
        self.replace_position(point);
        Ok(())
    }

    #[inline]
    fn replace_position(&mut self, point: Point) {
        if self.path.capturing() {
            self.path.move_to();
        }
        self.state.phase = 0;
        self.state.line_joint = None;
        self.state.position = point;
    }

    pub fn pel_at(&self, point: Point) -> GpiResult<Rgb> {
        self.surface.refresh_window()?;
        let point = self.to_device(point)?;
        if !self.device_visible(point) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let index = self
            .surface
            .index(point)
            .ok_or(GpiError::INVALID_PARAMETER)?;
        self.surface.read_color(index)
    }

    /// GpiSetPel uses the current line colour and mix.
    pub fn set_pel_at(&mut self, point: Point) -> GpiResult<()> {
        pmgre::gre_entry4(self, point, 0, pmgre::SET_PEL).map(|_| ())
    }

    // ----- line and box attributes --------------------------------------

    /// Store the requested 16.16 multiplier. Hercules renders one device pel.
    /// Returns true for the OS/2 warning when the request exceeds normal width.
    pub fn set_line_width(&mut self, width: i32) -> GpiResult<bool> {
        self.set_line_attribute(LineAttribute::CosmeticWidth(width))?;
        Ok(width > 1 << 16)
    }

    pub fn line_width(&self) -> i32 {
        self.state.cosmetic_width
    }

    pub fn line_style(&self) -> LineStyle {
        self.state.line
    }

    pub fn set_line_style(&mut self, style: LineStyle) -> GpiResult<()> {
        self.apply_line_style(style, self.attr_mode() == AM_PRESERVE)
    }

    fn apply_line_style(&mut self, style: LineStyle, preserve: bool) -> GpiResult<()> {
        if let LineStyle::Dashed { on, off } = style {
            if on == 0 || off == 0 {
                return Err(GpiError::INVALID_LINE_STYLE);
            }
        }
        if preserve && self.attr_depth >= self.attr_stack.len() {
            return Err(GpiError::STACK_OVERFLOW);
        }
        if let Some(recorder) = self.record_graphics()? {
            recorder.line_type(style.os2_code().ok_or(GpiError::UNSUPPORTED)? as u8, preserve)?;
        }
        if preserve {
            self.push_attribute(SavedAttribute::LineStyle(self.state.line))?;
        }
        self.state.line = style;
        self.state.phase = 0;
        Ok(())
    }

    // ----- clipping -----------------------------------------------------

    #[inline]
    pub fn graphics_field(&self) -> Rect {
        self.state.field
    }

    pub fn set_graphics_field(&mut self, field: Rect) -> GpiResult<()> {
        let projected = self.project_graphics_field(field)?;
        if let Some(recorder) = self.record_graphics()? {
            recorder.set_graphics_field(field)?;
        }
        self.state.device_field = projected;
        self.state.field = field;
        self.state.field_default = false;
        Ok(())
    }

    fn project_graphics_field(&self, field: Rect) -> GpiResult<Rect> {
        if field.left > field.right || field.bottom > field.top {
            return Err(GpiError::INVALID_PARAMETER);
        }
        use transform::Space;
        let lo = self.convert_point(
            Space::Page,
            Space::Device,
            Point::new(field.left, field.bottom),
        )?;
        let hi = self.convert_point(
            Space::Page,
            Space::Device,
            Point::new(field.right, field.top),
        )?;
        Ok(Rect::new(lo.x, lo.y, hi.x, hi.y))
    }

    fn drawable_bounds(&self) -> Rect {
        self.active_device_clip()
            .intersection(self.active_device_field())
            .and_then(|r| r.intersection(self.surface.raster_bounds()))
            .unwrap_or_default()
    }

    pub fn clip(&self) -> Rect {
        let clip = self.active_device_clip();
        #[cfg(feature = "pm-paint")]
        if self.surface.window.is_some() {
            return clip.intersection(self.surface.raster_bounds()).unwrap_or_default();
        }
        clip
    }

    fn active_device_clip(&self) -> Rect {
        if self.state.clip_default { self.surface.virtual_rect(self.state.clip) } else { self.state.clip }
    }

    fn active_device_field(&self) -> Rect {
        if self.state.field_default { self.surface.virtual_rect(self.state.device_field) } else { self.state.device_field }
    }

    /// Restrict drawing to `rect`, intersected with the current clip and the
    /// surface. An empty result disables drawing until a wider clip is set.
    pub fn set_clip(&mut self, rect: Rect) -> GpiResult<()> {
        self.surface.refresh_window()?;
        let surface = self.surface.attribute_clip_extent();
        let bounded = rect
            .intersection(surface)
            .and_then(|rect| rect.intersection(self.active_device_clip()))
            .unwrap_or(Rect::default());
        self.state.clip = bounded;
        self.state.clip_default = false;
        Ok(())
    }

    /// Replace the clip with a rectangle bounded by the surface.
    pub fn reset_clip(&mut self, rect: Rect) -> GpiResult<()> {
        self.surface.refresh_window()?;
        let surface = self.surface.attribute_clip_extent();
        self.state.clip = rect.intersection(surface).unwrap_or(Rect::default());
        self.state.clip_default = false;
        Ok(())
    }

    // ----- save and restore ---------------------------------------------

    pub fn save_depth(&self) -> usize {
        self.depth
    }

    /// Push the drawing state. The save stack holds [`SAVE_DEPTH`] states.
    pub fn save(&mut self) -> GpiResult<i32> {
        if self.depth == SAVE_DEPTH {
            return Err(GpiError::STACK_OVERFLOW);
        }
        self.saved_path_generations[self.depth] =
            if self.path.capturing() { self.path_generation } else { 0 };
        self.saves[self.depth] = Some(self.state);
        self.depth += 1;
        Ok(self.depth as i32)
    }

    pub fn restore(&mut self, id: i32) -> GpiResult<()> {
        let slot = if id > 0 {
            i64::from(id) - 1
        } else {
            self.depth as i64 + i64::from(id)
        };
        if slot < 0 || slot >= self.depth as i64 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let slot = slot as usize;
        if self.path.capturing() && self.saved_path_generations[slot] != self.path_generation {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.state = self.saves[slot].take().unwrap();
        self.depth = slot;
        if self.surface.programmable.is_some() {
            self.refresh_color_matches();
        }
        Ok(())
    }

    pub fn set_clip_region(&mut self, region: Option<&'a Region>) -> Option<&'a Region> {
        let previous = self.clip_region();
        self.state.region = region.map(ClipRegion::Borrowed);
        previous
    }

    pub fn clip_region(&self) -> Option<&'a Region> {
        match self.state.region {
            Some(ClipRegion::Borrowed(region)) => Some(region),
            _ => None,
        }
    }

    /// Constrain a window paint throughout the call, including after a saved state is restored.
    #[cfg(feature = "pm-paint")]
    pub fn set_paint_damage_clip(&mut self, region: Option<Box<Region>>) {
        self.paint_damage_clip = region;
    }

    pub fn paint_damage_clip(&self) -> Option<&Region> {
        #[cfg(feature = "pm-paint")]
        return self.paint_damage_clip.as_deref();
        #[cfg(not(feature = "pm-paint"))]
        None
    }

    fn device_visible(&self, point: Point) -> bool {
        self.surface.raster_bounds().contains(point)
            && self.surface.window_contains(point)
            && self.active_device_field().contains(point)
            && self.active_device_clip().contains(point)
            && self.paint_damage_clip().is_none_or(|region| region.contains(point))
            && ClipRegion::with_region(self.state.region, |region| region.is_none_or(|r| r.contains(point)))
            && self.inside_clip_shapes(point)
    }

    fn inside_clip_shapes(&self, p: Point) -> bool {
        self.state.clip_path.is_none_or(|path| path.contains(p))
            && self.state.device_limits.is_none_or(|corners| {
                let [a, b, c, d] = corners;
                let side = |a: Point, b: Point, p: Point| {
                    let diff = |a: i32, b: i32| i128::from(a) - i128::from(b);
                    diff(b.x, a.x) * diff(p.y, a.y) - diff(b.y, a.y) * diff(p.x, a.x)
                };
                let orientation = side(a, b, d).signum();
                orientation != 0
                    && orientation * side(a, b, p) >= 0
                    && orientation * side(b, c, p) > 0
                    && orientation * side(c, d, p) > 0
                    && orientation * side(d, a, p) >= 0
            })
    }

    #[inline]
    pub fn viewing_limits(&self) -> Option<Rect> {
        self.state.limits
    }
    pub fn set_viewing_limits(&mut self, limits: Option<Rect>) -> GpiResult<()> {
        let projected = if let Some(r) = limits {
            if r.left > r.right || r.bottom > r.top {
                return Err(GpiError::INVALID_PARAMETER);
            }
            let mut corners = [
                Point::new(r.left, r.bottom),
                Point::new(r.right, r.bottom),
                Point::new(r.right, r.top),
                Point::new(r.left, r.top),
            ];
            self.convert(
                transform::Space::Model,
                transform::Space::Device,
                &mut corners,
            )?;
            Some(corners)
        } else {
            None
        };
        self.state.limits = limits;
        self.state.device_limits = projected;
        Ok(())
    }

    fn change_view(
        &mut self,
        change: impl FnOnce(&mut SavedState<'a>) -> GpiResult<()>,
    ) -> GpiResult<()> {
        let old = self.state;
        let result = change(&mut self.state)
            .and_then(|_| self.project_graphics_field(self.state.field))
            .map(|field| self.state.device_field = field)
            .and_then(|_| self.set_viewing_limits(self.state.limits));
        if result.is_err() {
            self.state = old;
        }
        result
    }

    pub fn set_model_transform(&mut self, elements: &[i32], mode: MatrixMode) -> GpiResult<()> {
        self.apply_model_transform(elements, mode, self.attr_mode() == AM_PRESERVE)
    }

    pub(crate) fn apply_model_transform(
        &mut self, elements: &[i32], mode: MatrixMode, preserve: bool,
    ) -> GpiResult<()> {
        let mut matrix = self.state.model;
        matrix.update(elements, mode)?;
        if preserve {
            self.push_attribute(SavedAttribute::Model(self.state.model))?;
        }
        self.state.model = matrix;
        self.state.phase = 0;
        Ok(())
    }

    #[inline]
    pub fn set_attr_mode(&mut self, mode: i32) -> GpiResult<()> {
        if !matches!(mode, AM_NOPRESERVE | AM_PRESERVE) {
            return Err(GpiError::INVALID_PARAMETER);
        }
        self.state.attr_mode = mode;
        Ok(())
    }

    #[inline]
    pub fn attr_mode(&self) -> i32 {
        self.state.attr_mode
    }

    pub fn pop_attributes(&mut self, count: usize) -> GpiResult<()> {
        if count == 0 || count > self.attr_depth - self.attr_base {
            return Err(GpiError::INVALID_PARAMETER);
        }
        let depth = self.attr_depth - count;
        let attributes = &self.attr_stack[depth..self.attr_depth];
        for attr in attributes {
            if let SavedAttribute::Color { index, character, validate_index, .. } = *attr {
                if validate_index {
                    self.resolve(index)?;
                }
                if let Some(index) = character {
                    self.resolve(index)?;
                }
            }
            if let SavedAttribute::CharacterColor(Some(index), _) = *attr {
                self.resolve(index)?;
            }
        }
        let restores_position = attributes.iter().any(|attr| matches!(attr, SavedAttribute::Position(_)));
        if let Some(recorder) = self.record_graphics()? {
            recorder.pop_attributes(count, restores_position)?;
        }
        self.restore_attributes(depth);
        Ok(())
    }

    fn push_attribute(&mut self, attribute: SavedAttribute) -> GpiResult<()> {
        let slot = self.attr_stack.get_mut(self.attr_depth).ok_or(GpiError::STACK_OVERFLOW)?;
        *slot = attribute;
        self.attr_depth += 1;
        Ok(())
    }

    fn restore_attributes(&mut self, depth: usize) {
        while self.attr_depth > depth {
            self.attr_depth -= 1;
            match self.attr_stack[self.attr_depth] {
                SavedAttribute::Model(matrix) => {
                    self.state.model = matrix;
                    self.state.phase = 0;
                }
                SavedAttribute::Position(point) => self.replace_position(point),
                SavedAttribute::Color { index, character, background, .. } => self.replace_color(index, character, background),
                SavedAttribute::Mix { mode, character, background } => self.replace_mix(mode, character, background),
                SavedAttribute::LineStyle(style) => {
                    self.state.line = style;
                    self.state.phase = 0;
                }
                SavedAttribute::CosmeticWidth(width) => self.state.cosmetic_width = width,
                SavedAttribute::GeometricWidth(width) => self.state.geometric_width = width,
                SavedAttribute::LineEnd(end) => self.state.line_end = end,
                SavedAttribute::LineJoin(join) => self.state.line_join = join,
                SavedAttribute::MarkerSymbol(symbol) => self.state.marker_symbol = symbol,
                SavedAttribute::MarkerSet(set) => self.state.marker_set = set,
                SavedAttribute::MarkerBox(size) => self.state.marker_box = (size.x, size.y),
                SavedAttribute::CharacterBox(size) => self.state.char_box = size,
                SavedAttribute::CharacterAngle(angle) => self.state.char_angle = angle,
                SavedAttribute::CharacterShear(shear) => self.state.char_shear = shear,
                SavedAttribute::CharacterMode(mode) => self.state.char_mode = mode,
                SavedAttribute::CharacterDirection(direction) => self.state.char_direction = direction,
                SavedAttribute::CharacterColor(index, background) => {
                    self.replace_character_color(index, background);
                }
                SavedAttribute::CharacterMix(mode, background) => {
                    self.replace_character_mix(mode, background);
                }
                SavedAttribute::CharacterSet(id) => self.state.char_set = id,
                SavedAttribute::Pattern(symbol) => self.state.pattern = symbol,
                SavedAttribute::PatternSet(set) => self.state.pattern_set = set,
                SavedAttribute::PatternReference(point) => self.state.pattern_ref = point,
                SavedAttribute::ArcParams(params) => self.state.arc = params,
            }
        }
    }

    fn with_attribute_frame<T>(&mut self, restore: bool, draw: impl FnOnce(&mut Self) -> GpiResult<T>) -> GpiResult<T> {
        let base = self.attr_base;
        let start = self.attr_depth;
        self.attr_base = start;
        let result = draw(self);
        if restore {
            self.restore_attributes(start);
        } else {
            self.attr_depth = start;
        }
        self.attr_base = base;
        result
    }

    pub fn set_viewing_transform(&mut self, elements: &[i32], mode: MatrixMode) -> GpiResult<()> {
        self.change_view(|s| s.view.update(elements, mode))
    }

    pub fn model_transform(&self) -> MatrixLf {
        self.state.model
    }
    #[inline]
    pub fn viewing_transform(&self) -> MatrixLf {
        self.state.view
    }

    pub fn to_device(&self, point: Point) -> GpiResult<Point> {
        self.convert_point(transform::Space::World, transform::Space::Device, point)
    }

    pub fn point_visible(&self, point: Point) -> GpiResult<bool> {
        self.surface.refresh_window()?;
        Ok(self.device_visible(self.to_device(point)?))
    }

    pub fn erase(&mut self) {
        #[cfg(feature = "pm-paint")]
        if self.surface.window.is_some() {
            let _ = self.draw_window(|ps| {
                ps.erase_generation = ps.erase_generation.wrapping_add(1);
                let background = if ps.state.color_format == color::ColorFormat::Rgb {
                    Rgb::BLACK
                } else {
                    ps.state.palette[0].nearest
                };
                ps.clear_device_rect(&mut coverage::Coverage::new(), ps.drawable_bounds(), ps.surface.pel_for(background));
                Ok(())
            });
            return;
        }
        // Even a clipped erase invalidates the remembered XOR image.
        self.erase_generation = self.erase_generation.wrapping_add(1);
        let bounds = self.drawable_bounds();
        let background = if self.state.color_format == color::ColorFormat::Rgb {
            Rgb::BLACK
        } else {
            self.state.palette[0].nearest
        };
        let pel = self.surface.pel_for(background);
        let mut coverage = coverage::Coverage::new();
        let mut fill = |rect: Rect| {
            let Some(rect) = bounds.intersection(rect) else { return };
            coverage.visit_device_rectangle(rect, |covered| {
                for y in covered.bottom..covered.top {
                    let row = (self.surface.height - 1 - y) as usize * self.surface.width as usize;
                    let range = row + covered.left as usize..row + covered.right as usize;
                    if self.surface.selected_bitmap.is_some() || self.surface.printer.is_some() {
                        for index in range {
                            self.surface.store_pel(index, pel);
                        }
                    } else {
                        self.surface.pixels[range].fill(pel);
                    }
                }
            });
        };
        let mut fill_in_update_region = |rect: Rect| {
            #[cfg(feature = "pm-paint")]
            let damage = self.paint_damage_clip.as_deref();
            #[cfg(not(feature = "pm-paint"))]
            let damage: Option<&Region> = None;
            if let Some(region) = damage {
                for part in region.rectangles() {
                    if let Some(overlap) = rect.intersection(part) { fill(overlap); }
                }
            } else {
                fill(rect);
            }
        };
        ClipRegion::with_region(self.state.region, |region| {
            if let Some(region) = region {
                region.rectangles().for_each(fill_in_update_region);
            } else {
                fill_in_update_region(bounds);
            }
        });
    }

    fn clear_device_rect(&mut self, coverage: &mut coverage::Coverage, rect: Rect, background: u8) {
        if !self.display_enabled || self.picking.is_some() {
            return;
        }
        let Some(bounds) = rect.intersection(self.drawable_bounds()) else {
            return;
        };
        coverage.visit_device_rectangle(bounds, |covered| {
            for y in covered.bottom..covered.top {
                for x in covered.left..covered.right {
                    let p = Point::new(x, y);
                    if self.device_visible(p) {
                        if let Some(index) = self.surface.index(p) {
                            self.surface.store_pel(index, background);
                        }
                    }
                }
            }
        });
    }

    // ----- primitives ---------------------------------------------------

    /// Draw from the current position. Clip on the major axis before walking
    /// the line, retaining both the Bresenham phase and the dash phase.
    pub fn line(&mut self, end: Point) -> GpiResult<()> {
        self.draw_window(|ps| ps.trace_line(&mut None, end, true, true))
    }

    fn line_with_endpoint(&mut self, end: Point, include_end: bool) -> GpiResult<()> {
        self.trace_line(&mut None, end, include_end, false)
    }

    fn trace_line(
        &mut self, coverage: &mut Option<coverage::Coverage>, end: Point, include_end: bool, joins_line_orders: bool,
    ) -> GpiResult<()> {
        if !self.path.capturing() {
            let start = self.state.position;
            if let Some(recorder) = self.record_graphics()? {
                recorder.line_from(start, end)?;
                self.state.position = end;
                return Ok(());
            }
        }
        let start = self.to_device(self.state.position)?;
        let device_end = self.to_device(end)?;
        if self.path.capturing() {
            if self.path.capturing_path() {
                self.path.check_line()?;
                let origin = self.state.position;
                if let Some(recorder) = self.record_graphics()? {
                    recorder.line_from(origin, end)?;
                }
            }
            self.capture_line(start, device_end, end)?;
        } else {
            self.include_world_points(&[self.position(), end])?;
            let skip_start = joins_line_orders && self.state.line_joint == Some(start);
            self.raster_line(coverage, start, device_end, skip_start, include_end)?;
            self.state.line_joint =
                (joins_line_orders && self.display_enabled && self.picking.is_none()).then_some(device_end);
        }
        self.state.position = end;
        Ok(())
    }

    fn device_line(&mut self, coverage: &mut Option<coverage::Coverage>, start: Point, end: Point) -> GpiResult<()> {
        self.raster_line(coverage, start, end, false, false)
    }

    fn raster_line(
        &mut self, coverage: &mut Option<coverage::Coverage>, start: Point, end: Point, skip_start: bool, include_end: bool,
    ) -> GpiResult<()> {
        let (ink, _) = self.paint_colors()?;
        let dx = i64::from(end.x) - i64::from(start.x);
        let dy = i64::from(end.y) - i64::from(start.y);
        let horizontal = dx.abs() >= dy.abs();
        let bounds = self.drawable_bounds();
        let (origin, major, minor, low, high) = if horizontal {
            (start.x, dx, dy, bounds.left, bounds.right)
        } else {
            (start.y, dy, dx, bounds.bottom, bounds.top)
        };
        let major_len = major.unsigned_abs();
        let (first, past) = if major >= 0 {
            (
                i64::from(low) - i64::from(origin),
                i64::from(high) - i64::from(origin),
            )
        } else {
            (
                i64::from(origin) - i64::from(high) + 1,
                i64::from(origin) - i64::from(low) + 1,
            )
        };
        let style = self.state.line;
        let ega = self.surface.selected_bitmap.is_some();
        let (mask, period) = style.pattern(ega);
        const PHASE_UNIT: u64 = 256;
        const EGA_VERTICAL_STEP: u64 = 340;
        let weighted = ega && style.os2_code().is_some_and(|code| (1..=6).contains(&code));
        let (major_weight, minor_weight) = match (weighted, horizontal) {
            (true, true) => (PHASE_UNIT, EGA_VERTICAL_STEP),
            (true, false) => (EGA_VERTICAL_STEP, PHASE_UNIT),
            (false, _) => (PHASE_UNIT, 0),
        };
        let modulus = u64::from(period) * PHASE_UNIT;
        let phase = u64::from(self.state.phase);
        let minor_len = minor.unsigned_abs();
        self.state.phase = ((phase + major_len * major_weight + minor_len * minor_weight) % modulus) as u32;
        if style == LineStyle::Invisible || bounds.is_empty() || self.mix() == MixMode::Leave
            || (!self.display_enabled && self.picking.is_none() && self.direct_pick.is_none())
        {
            return Ok(());
        }
        let length = major_len + u64::from(include_end);
        let divisor = major_len.max(1);
        // The EGA driver takes the lower device coordinate at the midpoint.
        let bias = major_len.saturating_sub(u64::from(ega && minor >= 0)) / 2;
        let first = first.max(i64::from(skip_start)) as u64;
        let end = (past.max(0) as u64).min(length);
        if first >= end { return Ok(()); }
        let across_at = |step: u64| (step * minor_len + bias) / divisor;
        let point_at = |step: u64| {
            let along = step as i64 * major.signum();
            let across = across_at(step) as i64 * minor.signum();
            let (x, y) = if horizontal {
                (along, across)
            } else {
                (across, along)
            };
            Point::new(
                (i64::from(start.x) + x) as i32,
                (i64::from(start.y) + y) as i32,
            )
        };
        let is_ink = |step: u64| {
            let minor_phase = if minor_weight == 0 { 0 } else { across_at(step) * minor_weight };
            let index = ((phase + step * major_weight + minor_phase) % modulus) / PHASE_UNIT;
            match style {
                LineStyle::Dashed { on, .. } => index < u64::from(on),
                _ => mask & (1 << index) != 0,
            }
        };
        let coverage = coverage.get_or_insert_with(coverage::Coverage::new);
        const STRIP_WIDTH: usize = 4096;
        for origin in (first..end).step_by(STRIP_WIDTH) {
            let width = (end - origin).min(STRIP_WIDTH as u64) as u16;
            let scanline = if style == LineStyle::Solid {
                coverage.solid_scanline(width)
            } else {
                let mut path = vello_cpu::kurbo::BezPath::new();
                let mut start = None;
                for offset in 0..=width {
                    if offset < width && is_ink(origin + u64::from(offset)) {
                        start.get_or_insert(offset);
                    } else if let Some(left) = start.take() {
                        let left = f64::from(left);
                        let right = f64::from(offset);
                        path.move_to((left, 0.0));
                        path.line_to((right, 0.0));
                        path.line_to((right, 1.0));
                        path.line_to((left, 1.0));
                        path.close_path();
                    }
                }
                if path.elements().is_empty() { continue; }
                coverage.render(&path, [0, 0], [width, 1], vello_cpu::peniko::Fill::NonZero).data()
            };
            // The one-pel stroke's coverage is sampled along the major axis.
            // Device coordinates follow the exact integer staircase, including EGA ties.
            for (offset, pixel) in scanline.iter().enumerate() {
                if pixel.a != 0 {
                    self.plot(point_at(origin + offset as u64), ink);
                }
            }
        }
        Ok(())
    }

    pub fn poly_line(&mut self, ends: &[Point]) -> GpiResult<()> {
        let mut coverage = None;
        for &end in ends {
            self.draw_window(|ps| ps.trace_line(&mut coverage, end, true, true))?;
        }
        Ok(())
    }

    /// Each triple supplies the two control points and endpoint of a cubic.
    pub fn poly_spline(&mut self, controls: &[Point]) -> GpiResult<()> {
        if controls.is_empty() || controls.len() % 3 != 0 {
            return Err(GpiError::INVALID_PARAMETER);
        }
        for curve in controls.chunks_exact(3) {
            let curve: &[Point; 3] = curve.try_into().map_err(|_| GpiError::INVALID_PARAMETER)?;
            let origin = self.position();
            if !self.path.capturing() {
                if let Some(recorder) = self.record_graphics()? {
                    recorder.spline_from(origin, curve)?;
                    self.state.position = curve[2];
                    continue;
                }
            }
            let [a, b, c, d] = [
                self.to_device(origin)?,
                self.to_device(curve[0])?,
                self.to_device(curve[1])?,
                self.to_device(curve[2])?,
            ];
            let curvature = |a: i32, b: i32, c: i32| {
                (i64::from(a) - 2 * i64::from(b) + i64::from(c)).unsigned_abs()
            };
            let bound = curvature(a.x, b.x, c.x)
                .max(curvature(b.x, c.x, d.x))
                .max(curvature(a.y, b.y, c.y))
                .max(curvature(b.y, c.y, d.y));
            // Linear interpolation error is at most max|B''|/(8*n*n)
            // per axis. Power-of-two subdivision permits fixed-point shifts.
            let mut shift = 0;
            while 1u64 << (2 * shift) < 2 * bound {
                shift += 1;
            }
            if shift > 10 {
                return Err(GpiError::CAPACITY);
            }
            let recording_path = self.path.capturing_path() && self.surface.metafile_recorder().is_some();
            let cursor = self.path.cursor();
            let result = (|| {
                let measures_path = self.path.capturing();
                let geometry = if measures_path || self.measure_boundaries() {
                    let [a, b, c, d] = [origin, curve[0], curve[1], curve[2]]
                        .map(|p| self.state.model.convert(p));
                    let points = [a?, b?, c?, d?];
                    Some((arc::cubic_model_bounds(points), points))
                } else {
                    None
                };
                let mut coverage = None;
                let n = 1i64 << shift;
                let mut previous = a;
                for step in 1..=n as i32 {
                    let t = i64::from(step);
                    let u = n - t;
                    let axis = |a: i32, b: i32, c: i32, d: i32| {
                        let sum = u * u * u * i64::from(a)
                            + 3 * u * u * t * i64::from(b)
                            + 3 * u * t * t * i64::from(c)
                            + t * t * t * i64::from(d);
                        ((sum + (n * n * n / 2)) >> (3 * shift)) as i32
                    };
                    let point = Point::new(axis(a.x, b.x, c.x, d.x), axis(a.y, b.y, c.y, d.y));
                    if previous != point {
                        if self.path.capturing() {
                            self.path.line(origin, previous, point)?;
                        } else {
                            self.device_line(&mut coverage, previous, point)?;
                        }
                    }
                    previous = point;
                }
                if recording_path {
                    if let Some(recorder) = self.record_graphics()? {
                        recorder.spline_from(origin, curve)?;
                    }
                }
                if let Some((bounds, points)) = geometry {
                    if measures_path {
                        self.path.include_model_geometry(bounds, &points);
                    } else {
                        self.include_model_bounds(bounds)?;
                    }
                }
                Ok(())
            })();
            if result.is_err() && self.path.capturing() {
                self.path.restore_cursor(cursor);
            }
            result?;
            self.state.position = curve[2];
        }
        Ok(())
    }

    /// GpiBox with square corners and the default solid area pattern.
    /// Both corners belong to the outline. The current position is preserved.
    pub fn draw_box(&mut self, opposite: Point, style: BoxStyle) -> GpiResult<()> {
        let p = self.state.position;
        let corners = [
            p,
            Point::new(opposite.x, p.y),
            opposite,
            Point::new(p.x, opposite.y),
        ];
        self.draw_box_outline(corners, style)
    }

    /// Axis lengths are full diameters in world coordinates.
    pub fn rounded_box(&mut self, opposite: Point, axes: Point, style: BoxStyle) -> GpiResult<()> {
        validate_box_axes(axes)?;
        let first = self.position();
        if axes.x == 0 || axes.y == 0 || first.x == opposite.x || first.y == opposite.y {
            return self.draw_box(opposite, style);
        }
        self.draw_box_outline(arc::rounded_box_outline(first, opposite, axes), style)
    }

    fn draw_box_outline<const N: usize>(&mut self, world: [Point; N], style: BoxStyle) -> GpiResult<()> {
        self.draw_window(|ps| ps.draw_box_outline_inner(world, style))
    }

    fn draw_box_outline_inner<const N: usize>(&mut self, world: [Point; N], style: BoxStyle) -> GpiResult<()> {
        let mut corners = world;
        for p in &mut corners {
            *p = self.to_device(*p)?;
        }
        if self.path.capturing() {
            let mut used = 1;
            for i in 1..N {
                if corners[i] != corners[used - 1] {
                    corners[used] = corners[i];
                    used += 1;
                }
            }
            let mut model = world;
            for p in &mut model {
                *p = self.state.model.convert(*p)?;
            }
            return self.capture_box(&corners[..used], &model, style);
        }
        self.include_world_points(&world)?;
        if style != BoxStyle::Frame {
            self.paint_device_polygon(&corners, dcpu32_gdi::FillMode::Alternate)?;
        }
        if style != BoxStyle::Fill {
            let mut coverage = None;
            for i in 0..N {
                self.device_line(&mut coverage, corners[i], corners[(i + 1) % N])?;
            }
        }
        Ok(())
    }

    fn plot(&mut self, point: Point, color: Rgb) {
        self.plot_mix(point, color, self.mix());
    }

    fn plot_mix(&mut self, point: Point, color: Rgb, mix: MixMode) {
        if mix == MixMode::Leave || !self.device_visible(point) {
            return;
        }
        if let Some(hit) = &mut self.picking {
            *hit = true;
        } else {
            self.note_pick(point);
            if self.display_enabled {
                self.surface.mix_pel(point, color, mix);
            }
        }
    }

    fn note_pick(&mut self, point: Point) {
        if self.direct_pick.as_ref().is_some_and(|pick| pick.aperture.contains(point)) {
            self.record_pick();
        }
    }

    fn record_pick(&mut self) {
        let Some(pick) = self.direct_pick.as_mut() else {
            return;
        };
        pick.hit = true;
        if !pick.collect_tags {
            return;
        }
        if self.segment_picks.is_some() {
            self.segment_picks = None;
            self.pick_count = 0;
        }
        let tag = self.state.tag;
        if self.pick_tags[..self.pick_count].last() == Some(&tag) {
            return;
        }
        if let Some(slot) = self.pick_tags.get_mut(self.pick_count) {
            *slot = tag;
            self.pick_count += 1;
        } else {
            pick.overflow = true;
        }
    }
}

fn validate_box_axes(axes: Point) -> GpiResult<()> {
    if axes.x != 0 && axes.y != 0 && (axes.x < 0 || axes.y < 0) {
        return Err(GpiError::INVALID_PARAMETER);
    }
    Ok(())
}

impl<'a> DeviceContext<'a> {
    fn new_surface(
        pixels: &'a mut [u8], width: u32, height: u32, colors: &'a [Rgb], kind: SurfaceKind,
    ) -> GpiResult<Self> {
        let extent = Point::new(
            i32::try_from(width).map_err(|_| GpiError::INVALID_SURFACE)?,
            i32::try_from(height).map_err(|_| GpiError::INVALID_SURFACE)?,
        );
        Self::validate_surface(extent, pixels.len(), colors)?;
        Ok(Self::from_valid_surface(pixels, extent, colors, kind))
    }

    fn validate_surface(extent: Point, length: usize, colors: &[Rgb]) -> GpiResult<()> {
        if colors.is_empty() || colors.len() > 256 || extent.x < 0 || extent.y < 0 {
            return Err(GpiError::INVALID_SURFACE);
        }
        let count = (extent.x as usize).checked_mul(extent.y as usize).ok_or(GpiError::INVALID_SURFACE)?;
        if length < count {
            return Err(GpiError::INVALID_SURFACE);
        }
        Ok(())
    }

    fn from_valid_surface(pixels: &'a mut [u8], extent: Point, colors: &'a [Rgb], kind: SurfaceKind) -> Self {
        let memory_extent = matches!(kind, SurfaceKind::Memory | SurfaceKind::Metafile | SurfaceKind::QueuedMetafile)
            .then_some(extent);
        let (width, height) = if memory_extent.is_some() { (0, 0) } else { (extent.x, extent.y) };
        Self {
            memory_extent,
            selected_bitmap: None,
            #[cfg(feature = "pm-paint")]
            window: None,
            metafile_device: matches!(kind, SurfaceKind::Metafile | SurfaceKind::QueuedMetafile),
            queued_metafile: matches!(kind, SurfaceKind::QueuedMetafile),
            recorder: None,
            hercules_display: matches!(kind, SurfaceKind::Hercules),
            dc_origin: Point::default(),
            user_bounds_enabled: false,
            user_bounds: EMPTY_BOUNDARY,
            pixels,
            printer: None,
            width,
            height,
            colors,
            programmable: None,
            realized: false,
        }
    }

    fn default_logical_palette(&self) -> [LogicalColor; 256] {
        let black = LogicalColor {
            rgb: Rgb::BLACK,
            nearest: self.nearest(Rgb::BLACK),
        };
        let mut palette = [black; 256];
        for (i, &value) in color::STANDARD.iter().enumerate() {
            let rgb = Rgb::from_u32(value);
            palette[i] = LogicalColor {
                rgb,
                nearest: self.nearest(rgb),
            };
        }
        if self.printer.is_some() || self.queued_metafile {
            palette[0] = LogicalColor { rgb: Rgb::WHITE, nearest: Rgb::WHITE };
        }
        palette
    }
}
