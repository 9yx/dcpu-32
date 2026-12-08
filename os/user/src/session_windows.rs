use core::{cmp::Ordering, num::NonZeroU32};
use dcpu32_gdi::{CombineMode, Rect as RasterRect, Region};
#[cfg(target_arch = "dcpu32")]
use crate::allocator::Buffer as DamageBuffer;
#[cfg(not(target_arch = "dcpu32"))]
extern crate alloc;
#[cfg(not(target_arch = "dcpu32"))]
use alloc::vec::Vec as DamageBuffer;

pub(crate) mod atoms;
#[cfg(feature = "graphics")]
pub(crate) mod cursor;
#[cfg(feature = "graphics")]
pub(crate) mod scroll;
pub(crate) mod settings {
    use crate::ninep::pm_queue::SV_INSERTMODE;

    const SPEAKER_PIT_HZ: u32 = 1_193_182;

    pub use dcpu32_gpi::color::SYSTEM_COLORS;
    pub const SYSTEM_COLOR_COUNT: usize = SYSTEM_COLORS.len();
    pub const SYSTEM_COLOR_BYTES: usize = SYSTEM_COLOR_COUNT * 4;
    const COLOR_MASK: u32 = (1 << SYSTEM_COLOR_COUNT) - 1;

    pub(crate) struct SystemColors([u32; SYSTEM_COLOR_COUNT]);
    pub struct SystemColorChange {
        mask: u32,
        colors: [u32; SYSTEM_COLOR_COUNT],
    }

    fn color_slot(index: i32) -> Option<usize> {
        (-26..=-10).contains(&index).then(|| (-10 - index) as usize)
    }

    impl SystemColorChange {
        /// Normalize the two PM table formats while retaining the last update to a repeated index.
        pub fn parse(options: u32, format: u32, first: i32, table: &[i32]) -> Option<Self> {
            // PMWIN 4.99 accepts these options without resetting unlisted colors.
            if options & !0xf != 0 { return None; }
            let mut change = Self { mask: 0, colors: SYSTEM_COLORS };
            match format {
                1 => {
                    let (pairs, remainder) = table.as_chunks::<2>();
                    if !remainder.is_empty() { return None; }
                    for &[index, color] in pairs { change.insert(index, color)?; }
                }
                2 => {
                    for (offset, &color) in table.iter().enumerate() {
                        let index = first.checked_add(i32::try_from(offset).ok()?)?;
                        change.insert(index, color)?;
                    }
                }
                _ => return None,
            }
            Some(change)
        }

        fn insert(&mut self, index: i32, rgb: i32) -> Option<()> {
            let slot = color_slot(index)?;
            self.colors[slot] = rgb as u32 & 0x00ff_ffff;
            self.mask |= 1 << slot;
            Some(())
        }

        pub fn write(self, records: &mut [u8; SYSTEM_COLOR_BYTES + 4]) {
            records[..4].copy_from_slice(&self.mask.to_le_bytes());
            for (field, color) in records[4..].as_chunks_mut::<4>().0.iter_mut().zip(self.colors) {
                *field = color.to_le_bytes();
            }
        }

        fn read(record: &[u8; SYSTEM_COLOR_BYTES + 4]) -> Option<Self> {
            let (mask, fields) = record.as_chunks::<4>().0.split_first()?;
            let mask = u32::from_le_bytes(*mask);
            if mask & !COLOR_MASK != 0 { return None; }
            let colors = core::array::from_fn(|i| u32::from_le_bytes(fields[i]));
            colors.iter().all(|&rgb| rgb <= 0x00ff_ffff).then_some(Self { mask, colors })
        }
    }

    impl SystemColors {
        pub(crate) const fn new() -> Self { Self(SYSTEM_COLORS) }

        pub(crate) fn snapshot(&self) -> [u32; SYSTEM_COLOR_COUNT] { self.0 }

        pub(crate) fn query(&self, index: i32) -> i32 {
            match index {
                -26..=-10 => self.0[(-10 - index) as usize] as i32,
                -5 | -1 => 0,
                -4 | -2 | 0 => 0xffffff,
                1..=15 => dcpu32_gpi::color::standard_rgb(index as usize).unwrap_or_default() as i32,
                _ => -1,
            }
        }

        pub(crate) fn update(&mut self, record: &[u8; SYSTEM_COLOR_BYTES + 4]) -> bool {
            let Some(change) = SystemColorChange::read(record) else { return false; };
            for (index, color) in self.0.iter_mut().enumerate() {
                if change.mask & (1 << index) != 0 { *color = change.colors[index]; }
            }
            true
        }
    }


    pub(crate) struct SystemValues {
        values: [i32; 14],
        insert_mode: bool,
    }

    impl SystemValues {
        pub(crate) const fn new() -> Self {
            Self {
                values: [8, 4, 4, 4, 1, 200, 50, 0, 880, 1760, 440, 50, 100, 100],
                insert_mode: true,
            }
        }

        fn slot(index: i16) -> Option<usize> {
            match index {
                2..=6 => Some(index as usize - 2),
                10..=18 => Some(index as usize - 5),
                _ => None,
            }
        }

        pub(crate) fn set(&mut self, index: i16, value: i32) -> bool {
            if index == SV_INSERTMODE {
                self.insert_mode = value != 0;
                return true;
            }
            let Some(slot) = Self::slot(index) else { return false; };
            self.values[slot] = value;
            true
        }

        pub(crate) fn query(&self, index: i16) -> i32 {
            if let Some(slot) = Self::slot(index) { return self.values[slot]; }
            match index {
                SV_INSERTMODE => i32::from(self.insert_mode),
                22 => 17,
                23 => 15,
                24 => 16,
                25 => 20,
                26 | 27 | 50 => 1,
                28 | 29 => 5,
                30 | 34 => 15,
                31 => 18,
                32 => 20,
                33 => 50,
                35 => 14,
                38..=41 => 32,
                49 => 8,
                _ => 0,
            }
        }

        pub(crate) fn alarm(&self, style: u16) -> Option<u32> {
            if style > 2 || self.query(6) == 0 { return None; }
            let frequency = self.query(13 + style as i16);
            let duration = self.query(16 + style as i16);
            if !(37..=0x7fff).contains(&frequency) || !(1..=0xffff).contains(&duration) { return None; }
            Some((duration as u32) << 16 | SPEAKER_PIT_HZ / frequency as u32)
        }
    }
}


use crate::message_atoms::same_name;
use crate::session_messages::SessionMessage;
use crate::session_calls::{
    USER_CLIENT_BOUNDS_RECORD_BYTES, USER_DESTROY_ORPHANED_CHILD, USER_PARENT_CLIENT_CHANGED, USER_RECOVER_DIALOG_OWNER,
    USER_POPUP_OWNER_OPENED, USER_POPUP_OWNER_CLOSED,
};
use crate::{EAGAIN, EBUSY, EINVAL, ENOENT, ENOSPC, EOVERFLOW, EPERM, SharedRam};

pub const USER_SESSION_WINDOW_LIMIT: usize = 128;
pub(crate) const PM_CLASS_BYTES: usize = 256;
pub(crate) const HWND_THREADCAPTURE: u32 = 5;

#[derive(Clone, Copy, Default)]
pub enum PmFramePlacement {
    #[default]
    Unchanged,
    Maximize([i16; 4]),
    Minimize([i16; 4]),
    Restore,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PmResizeCopy {
    pub source: [i32; 2],
    pub target: [i32; 2],
    pub size: [i32; 2],
}

#[derive(Clone, Copy)]
pub(crate) enum PmPlacementAccess {
    Queue,
    Owned,
    Process(u32),
    Siblings { parent: u32 },
}

#[derive(Clone, Copy, Default)]
pub(crate) struct PmPlacement {
    pub window: u32,
    pub bounds: [i32; 4],
    pub visible: bool,
    pub redraw: bool,
    pub behind: u32,
    pub frame: PmFramePlacement,
    pub copy: Option<PmResizeCopy>,
}

pub(crate) const MAX_WINDOWS: usize = USER_SESSION_WINDOW_LIMIT;
const PERSISTENT_WINDOW_DCS: usize = MAX_WINDOWS + 2;
pub(crate) const PM_WINDOW_DC_SLOTS: usize = PERSISTENT_WINDOW_DCS + MAX_WINDOWS;
pub const USER_WINDOW_CLASS_BYTES: usize = 32;
pub const USER_CLASS_RECORD_BYTES: usize = USER_WINDOW_CLASS_BYTES + 1;
pub const USER_CLASS_SNAPSHOT_CLEAR: u8 = 0;
pub const USER_CLASS_SNAPSHOT_LIMIT: usize = 16;
pub const USER_PROPERTY_ATOM_UPDATE: u8 = 0;
pub const USER_PROPERTY_ATOM_PROCESS_LIMIT: usize = 32;
const PROPERTY_ATOM_SLOTS: usize = 256;
const PM_ENUMERATIONS: usize = 16;

struct PropertyAtom {
    process: u32,
    window: u32,
    len: u8,
    name: [u8; u8::MAX as usize],
}

impl PropertyAtom {
    fn name(&self) -> &[u8] {
        &self.name[..usize::from(self.len)]
    }
}

pub const USER_WINDOW_CAPTION_BYTES: usize = 96;

#[derive(Clone, Copy)]
struct DialogRecovery {
    caller: Option<u32>,
    pending_reply: Option<u32>,
    focus: u32,
    active: bool,
}

#[derive(Clone, Copy)]
struct Window {
    id: u32,
    process: u32,
    pm: Option<PmWindow>,
    registration: Option<NonZeroU32>,
    top_level: Option<TopLevelOrder>,
    structural_parent: Option<(u32, u32)>,
    popup_owner: Option<(u32, u32)>,
    popup_owner_visibility: Option<bool>,
    sibling_order: u32,
    parent_lost: bool,
    client_bounds: Option<[i32; 4]>,
    parent_client_changed: bool,
    names: Option<WindowNames>,
    pointer_bounds: Option<[i32; 4]>,
    child_pointer_bounds: Option<[i32; 4]>,
    modal_predecessor: Option<SystemModal>,
    dialog_recovery: Option<DialogRecovery>,
}

#[derive(Clone, Copy)]
struct PmWindow {
    queue: u32,
    parent: u32,
    owner: u32,
    child_id: u16,
    style: u32,
    hit_test: bool,
    bounds: [i32; 4],
    visible: bool,
    positioned: bool,
    iconified: bool,
    paint_generation: u64,
    destroy_registrations: u16,
}

// PM rectangles are stored in client coordinates, with the smaller y first.
pub(crate) enum PmDamage {
    Empty,
    Rectangle([i32; 4]),
    Region(DamageBuffer<[i32; 4]>),
}

impl PmDamage {
    pub(crate) fn rectangles(&self) -> &[[i32; 4]] {
        match self {
            Self::Empty => &[],
            Self::Rectangle(rect) => core::slice::from_ref(rect),
            Self::Region(rects) => rects,
        }
    }

    fn bounds(&self) -> Option<[i32; 4]> {
        self.rectangles().iter().copied().reduce(pm_union)
    }

    fn add(&mut self, rect: [i32; 4]) -> Result<(), u32> {
        if matches!(self, Self::Empty) {
            *self = Self::Rectangle(rect);
            return Ok(());
        }
        if self.rectangles().iter().any(|&old| pm_clip(rect, old) == Some(rect)) { return Ok(()); }
        self.combine(rect, CombineMode::Or)
    }

    fn subtract(&mut self, rect: [i32; 4]) -> Result<(), u32> {
        if !self.rectangles().iter().any(|&old| pm_clip(rect, old).is_some()) { return Ok(()); }
        self.combine(rect, CombineMode::Diff)
    }

    #[inline(never)]
    fn combine(&mut self, [l, b, r, t]: [i32; 4], mode: CombineMode) -> Result<(), u32> {
        let current = Region::from_disjoint_rects(self.rectangles().iter()
            .map(|&[l, b, r, t]| RasterRect::new(l, b, r, t))).map_err(|_| EINVAL)?;
        let next = current.combine(&Region::rectangle(RasterRect::new(l, b, r, t)), mode)
            .map_err(|_| ENOSPC)?;
        *self = Self::from_rectangles(next.rectangles().iter()
            .map(|rect| [rect.left, rect.top, rect.right, rect.bottom]))?;
        Ok(())
    }

    #[inline(never)]
    fn after_validation(&self, cuts: &Region, [dx, dy]: [i64; 2]) -> Result<Option<Self>, u32> {
        let translated = cuts.rectangles().iter().filter_map(|rect| {
            let shift = |value: i32, delta: i64| {
                (i64::from(value) + delta).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
            };
            let rect = RasterRect::new(shift(rect.left, dx), shift(rect.top, dy),
                                       shift(rect.right, dx), shift(rect.bottom, dy));
            (!rect.is_empty()).then_some(rect)
        });
        let cuts = Region::from_disjoint_rects(translated).map_err(|_| EINVAL)?;
        let current = Region::from_disjoint_rects(self.rectangles().iter()
            .map(|&[l, b, r, t]| RasterRect::new(l, b, r, t))).map_err(|_| EINVAL)?;
        if !current.rectangles().iter().any(|&rect| cuts.intersects(rect)) {
            return Ok(None);
        }
        let next = current.combine(&cuts, CombineMode::Diff).map_err(|_| ENOSPC)?;
        Self::from_rectangles(next.rectangles().iter().map(|rect| [rect.left, rect.top, rect.right, rect.bottom]))
            .map(Some)
    }

    #[inline(never)]
    fn after_invalidation(&self, added: &Region, current: &mut Region) -> Result<Self, u32> {
        if self.rectangles().is_empty() {
            return Self::from_rectangles(added.rectangles().iter().map(|rect| [rect.left, rect.top, rect.right, rect.bottom]));
        }
        current.load_disjoint_rects(self.rectangles().iter().map(|&[l, b, r, t]| RasterRect::new(l, b, r, t)))
            .map_err(|_| EINVAL)?;
        let next = current.combine(added, CombineMode::Or).map_err(|_| ENOSPC)?;
        Self::from_rectangles(next.rectangles().iter().map(|rect| [rect.left, rect.top, rect.right, rect.bottom]))
    }

    pub(crate) fn from_rectangles(mut rects: impl ExactSizeIterator<Item = [i32; 4]>) -> Result<Self, u32> {
        let count = rects.len();
        Ok(match count {
            0 => Self::Empty,
            1 => Self::Rectangle(rects.next().unwrap()),
            _ => {
                let mut storage = DamageBuffer::new();
                #[cfg(not(target_arch = "dcpu32"))]
                storage.try_reserve_exact(count).map_err(|_| crate::ENOMEM)?;
                for rect in rects {
                    #[cfg(target_arch = "dcpu32")]
                    storage.extend(&[rect])?;
                    #[cfg(not(target_arch = "dcpu32"))]
                    storage.push(rect);
                }
                Self::Region(storage)
            }
        })
    }

    fn clip(&mut self, bounds: [i32; 4]) {
        match self {
            Self::Empty => {}
            Self::Rectangle(rect) => {
                *self = pm_clip(*rect, bounds).map_or(Self::Empty, Self::Rectangle);
            }
            Self::Region(rects) => {
                let mut len = 0;
                for index in 0..rects.len() {
                    if let Some(rect) = pm_clip(rects[index], bounds) {
                        rects[len] = rect;
                        len += 1;
                    }
                }
                rects.truncate(len);
                match &**rects {
                    [] => *self = Self::Empty,
                    [rect] => *self = Self::Rectangle(*rect),
                    _ => {}
                }
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct PmWindowSpec<'a> {
    pub(crate) parent: u32,
    pub(crate) owner: u32,
    pub(crate) child_id: u16,
    pub(crate) style: u32,
    pub(crate) class: &'a [u8],
    pub(crate) data: Option<SharedRam>,
}

struct PmWindowData(SharedRam);

impl Drop for PmWindowData {
    fn drop(&mut self) {
        let _ = self.0.release();
    }
}

struct PmEnumeration {
    handle: u32,
    process: u32,
    windows: [u32; MAX_WINDOWS],
    next: usize,
}

#[derive(Clone, Copy)]
struct PmFocusChange {
    process: u32,
    queue: u32,
    target: u32,
    flags: u16,
    committed: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct PmWindowDcLease {
    id: NonZeroU32,
    pub process: u32,
    window: u32,
    pub clip_flags: Option<u32>,
}

#[derive(Clone, Copy)]
pub(crate) struct PmWindowDcGeometry {
    pub size: [i32; 2],
    pub origin: [i32; 2],
    pub parent_clip: bool,
}

#[derive(Clone, Copy)]
struct PmUpdateLock {
    process: u32,
    queue: u32,
    window: u32,
    screen: [i32; 2],
}

#[derive(Clone, Copy)]
struct PmWindowLock {
    hwnd: u32,
    process: u32,
    count: u16,
}

pub(crate) struct PmSurfacePlacement {
    pub depth: usize,
    pub top_left: [i64; 2],
    pub clip: [i64; 4],
}

pub(crate) const PM_HWND: u32 = 1 << 31;
const PM_VISIBLE: u32 = 1 << 31;
const PM_DISABLED: u32 = 1 << 30;
const PM_CLIP_CHILDREN: u32 = 1 << 29;
const PM_CLIP_SIBLINGS: u32 = 1 << 28;
const PM_PARENT_CLIP: u32 = 1 << 27;
const PM_SYNC_PAINT: u32 = 1 << 25;
const PM_MINIMIZED: u32 = 1 << 24;
const PM_MAXIMIZED: u32 = 1 << 23;
const RESTORE_POSITION: i16 = 12;
const RESTORE_SIZE: i16 = 16;
const MINIMIZED_POSITION: i16 = 20;

fn pm_clip(rect: [i32; 4], clip: [i32; 4]) -> Option<[i32; 4]> {
    let bounds = [rect[0].max(clip[0]), rect[1].max(clip[1]), rect[2].min(clip[2]), rect[3].min(clip[3])];
    (bounds[0] < bounds[2] && bounds[1] < bounds[3]).then_some(bounds)
}

fn pm_union(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

/// The bounding rectangle of the part of `area` outside `covered`.
fn pm_uncovered(area: [i32; 4], covered: Option<[i32; 4]>) -> Option<[i32; 4]> {
    let Some([l, b, r, t]) = covered.and_then(|covered| pm_clip(area, covered)) else {
        return Some(area);
    };
    let [left, bottom, right, top] = area;
    [[left, bottom, l, top], [r, bottom, right, top], [l, bottom, r, b], [l, t, r, top]]
        .into_iter().filter(|rect| rect[0] < rect[2] && rect[1] < rect[3]).reduce(pm_union)
}

impl Window {
    fn pm_z_order(&self) -> (u32, core::cmp::Reverse<u32>) {
        (self.sibling_order, core::cmp::Reverse(self.id))
    }

    fn is_published(&self) -> bool {
        self.registration.is_some()
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WindowLabels<'a> {
    pub(crate) class: &'a [u8],
    pub(crate) caption: &'a [u8],
    pub(crate) raw_caption: &'a [u8],
    pub(crate) custom_text: bool,
}

#[derive(Clone, Copy)]
struct WindowNames {
    class: [u8; USER_WINDOW_CLASS_BYTES + 1],
    caption: [u8; USER_WINDOW_CAPTION_BYTES + 1],
    raw_caption: [u8; USER_WINDOW_CAPTION_BYTES],
    caption_len: u8,
    custom_text: bool,
}

impl WindowNames {
    fn from_labels(labels: WindowLabels<'_>) -> Self {
        let mut names = Self {
            class: [0; USER_WINDOW_CLASS_BYTES + 1],
            caption: [0; USER_WINDOW_CAPTION_BYTES + 1],
            raw_caption: [0; USER_WINDOW_CAPTION_BYTES],
            caption_len: labels.raw_caption.len() as u8,
            custom_text: labels.custom_text,
        };
        names.class[..labels.class.len()].copy_from_slice(labels.class);
        names.caption[..labels.caption.len()].copy_from_slice(labels.caption);
        names.raw_caption[..labels.raw_caption.len()].copy_from_slice(labels.raw_caption);
        names
    }

    fn matches(&self, class: Option<&[u8]>, caption: Option<&[u8]>) -> bool {
        let matches = |field: &[u8], key: &[u8]| {
            field.strip_prefix(key).is_some_and(|rest| rest.first() == Some(&0))
        };
        class.is_none_or(|key| matches(&self.class, key))
            && caption.is_none_or(|key| !self.custom_text && matches(&self.caption, key))
    }
}

pub(crate) struct WindowCandidate<'a> {
    pub(crate) process: u32,
    pub(crate) caption: Option<&'a [u8]>,
}

pub(crate) struct TopLevelUpdate<'a> {
    pub(crate) tile_origin: Option<[i32; 2]>,
    pub(crate) id: u32,
    pub(crate) group: u32,
    pub(crate) raise: bool,
    pub(crate) labels: Option<WindowLabels<'a>>,
    pub(crate) pointer_bounds: Option<[i32; 4]>,
}

#[derive(Clone, Copy)]
pub(crate) struct TopLevelOrder {
    tile_origin: Option<[i32; 2]>,
    pub(crate) group: u32,
    pub(crate) rank: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SystemModal {
    Win32(u32, u32),
    Pm(u32, u32),
}

impl SystemModal {
    fn identity(self) -> (u32, u32) {
        match self {
            Self::Win32(process, window) | Self::Pm(process, window) => (process, window),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Capture {
    Win32(u32, u32),
    Pm { process: u32, queue: u32, window: u32 },
}

impl Capture {
    fn process(self) -> u32 {
        match self {
            Self::Win32(process, _) | Self::Pm { process, .. } => process,
        }
    }
}

pub(crate) struct SessionWindows {
    windows: [Option<Window>; MAX_WINDOWS],
    pm_data: [Option<PmWindowData>; MAX_WINDOWS],
    pm_window_dcs: [Option<PmWindowDcLease>; PM_WINDOW_DC_SLOTS],
    next_pm_window_dc: NonZeroU32,
    pm_damage: [PmDamage; MAX_WINDOWS],
    pm_desktop_damage: PmDamage,
    pm_classes: [[u8; PM_CLASS_BYTES]; MAX_WINDOWS],
    pm_root_enabled: [bool; 2],
    pm_root_visible: [bool; 2],
    pm_update_lock: Option<PmUpdateLock>,
    pm_visibility_lock: Option<(u32, u32, NonZeroU32)>,
    pm_focus: u32,
    pm_active: u32,
    pm_paint_generation: u64,
    pm_focus_change: Option<PmFocusChange>,
    pm_locks: [Option<PmWindowLock>; MAX_WINDOWS],
    pm_enumerations: [Option<PmEnumeration>; PM_ENUMERATIONS],
    next_pm_enumeration: u32,
    stack: [Option<usize>; MAX_WINDOWS],
    next: u32,
    next_sibling_order: u32,
    focus: Option<(u32, u32)>,
    system_modal: Option<SystemModal>,
    capture: Option<Capture>,
    caret: Option<(u32, u32)>,
    caret_position: [i32; 2],
    property_atoms: [Option<PropertyAtom>; PROPERTY_ATOM_SLOTS],
    classes: [Option<(u32, [u8; USER_CLASS_RECORD_BYTES])>; MAX_WINDOWS * 2],
}

impl SessionWindows {
    pub(crate) const fn new() -> Self {
        Self { windows: [None; MAX_WINDOWS], pm_data: [const { None }; MAX_WINDOWS],
            pm_window_dcs: [None; PM_WINDOW_DC_SLOTS], next_pm_window_dc: crate::ninep::pm_window_dc::FIRST_HANDLE,
            pm_damage: [const { PmDamage::Empty }; MAX_WINDOWS],
            pm_desktop_damage: PmDamage::Empty,
            pm_classes: [[0; PM_CLASS_BYTES]; MAX_WINDOWS], pm_root_enabled: [true; 2], pm_root_visible: [true, false],
            pm_update_lock: None, pm_visibility_lock: None,
            pm_focus: 0, pm_active: 0, pm_focus_change: None, pm_paint_generation: 0,
            pm_locks: [None; MAX_WINDOWS],
            pm_enumerations: [const { None }; PM_ENUMERATIONS], next_pm_enumeration: 1,
            stack: [None; MAX_WINDOWS], next: 1, next_sibling_order: 1, focus: None, system_modal: None,
            capture: None, caret: None, caret_position: [0; 2],
            property_atoms: [const { None }; PROPERTY_ATOM_SLOTS], classes: [None; MAX_WINDOWS * 2] }
    }

    pub(crate) fn reserve(&mut self, process: u32) -> Result<u32, u32> {
        if process == 0 {
            return Err(EPERM);
        }
        let slot = self.windows.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
        let id = self.next;
        self.next = id.checked_add(1).ok_or(EOVERFLOW)?;
        *slot = Some(Window { id, process, pm: None, registration: None, top_level: None, structural_parent: None, popup_owner: None, popup_owner_visibility: None, sibling_order: 0, parent_lost: false, client_bounds: None, parent_client_changed: false, names: None, pointer_bounds: None, child_pointer_bounds: None, modal_predecessor: None, dialog_recovery: None });
        Ok(id)
    }

    pub(crate) fn reserve_pm(&mut self, process: u32, queue: u32, parent: u32, child_id: u16) -> Result<u32, u32> {
        self.reserve_pm_configured(process, queue, PmWindowSpec { parent, child_id, ..PmWindowSpec::default() })
    }

    pub(crate) fn reserve_pm_configured(
        &mut self, process: u32, queue: u32, spec: PmWindowSpec<'_>,
    ) -> Result<u32, u32> {
        let PmWindowSpec { parent, owner, child_id, style, class, data } = spec;
        let data = data.map(PmWindowData);
        if !self.pm_exists(parent) || (owner != 0 && self.pm_window(owner).is_none()) { return Err(EPERM); }
        if class.len() >= PM_CLASS_BYTES || class.contains(&0) { return Err(EINVAL); }
        if self.next >= PM_HWND {
            return Err(EOVERFLOW);
        }
        let id = self.reserve(process)?;
        let slot = self.windows.iter().position(|window| window.is_some_and(|window| window.id == id)).unwrap();
        self.windows[slot].as_mut().unwrap().pm =
            Some(PmWindow { queue, parent, owner, child_id, style, hit_test: false, bounds: [0; 4], visible: false, positioned: false, iconified: false,
                paint_generation: 0, destroy_registrations: 0 });
        self.pm_data[slot] = data;
        self.pm_classes[slot].fill(0);
        self.pm_classes[slot][..class.len()].copy_from_slice(class);
        Ok(PM_HWND | id)
    }

    pub(crate) fn enable_pm_hit_test(&mut self, hwnd: u32) {
        if let Some(window) = self.pm_window_mut(hwnd) { window.hit_test = true; }
    }

    pub(crate) fn pm_hit_test(&self, hwnd: u32) -> bool {
        self.pm_window(hwnd).is_some_and(|window| window.hit_test)
    }

    fn pm_slot(&self, hwnd: u32) -> Option<usize> {
        if hwnd & PM_HWND == 0 { return None; }
        let id = hwnd & !PM_HWND;
        self.windows.iter().position(|window| window.as_ref().is_some_and(|window| window.id == id && window.pm.is_some()))
    }

    pub(crate) fn pm_class_name(&self, hwnd: u32) -> Option<&[u8]> {
        if matches!(hwnd, 1 | 2) { return Some(b"#32766"); }
        let name = &self.pm_classes[self.pm_slot(hwnd)?];
        let len = name.iter().position(|&byte| byte == 0)?;
        Some(&name[..len])
    }

    pub(crate) fn set_pm_owner(&mut self, process: u32, hwnd: u32, owner: u32) -> Result<(), u32> {
        let (window, pm) = self.pm_entry(hwnd).ok_or(ENOENT)?;
        if window.process != process || (owner != 0 && self.pm_queue(owner) != Some(pm.queue)) {
            return Err(EPERM);
        }
        self.pm_window_mut(hwnd).unwrap().owner = owner;
        Ok(())
    }

    pub(crate) fn query_pm_data(&self, hwnd: u32, index: i16, bytes: usize) -> Result<u32, u32> {
        let slot = self.pm_slot(hwnd).ok_or(ENOENT)?;
        let pm = self.windows[slot].unwrap().pm.unwrap();
        match (index, bytes) {
            (-1, 2) => return Ok(u32::from(pm.child_id)),
            (-2, 4) => return Ok(pm.style),
            (-4, 4) => return Ok(pm.queue),
            _ => (),
        }
        let (data, offset) = self.pm_data_range(slot, index, bytes)?;
        let mut word = [0; 4];
        data.read(offset, &mut word[..bytes]);
        Ok(u32::from_le_bytes(word))
    }

    pub(crate) fn set_pm_data(
        &mut self, process: u32, hwnd: u32, index: i16, bytes: usize, value: u32,
    ) -> Result<(), u32> {
        let slot = self.pm_slot(hwnd).ok_or(ENOENT)?;
        let window = self.windows[slot].unwrap();
        if window.process != process { return Err(EPERM); }
        match (index, bytes) {
            (-1, 2) => self.windows[slot].as_mut().unwrap().pm.as_mut().unwrap().child_id = value as u16,
            (-2, 4) => {
                self.position_pm(hwnd, window.pm.unwrap().bounds, value & PM_VISIBLE != 0, true, 0)?;
                self.windows[slot].as_mut().unwrap().pm.as_mut().unwrap().style = value;
            }
            _ => {
                let (data, offset) = self.pm_data_range(slot, index, bytes)?;
                data.write(offset, &value.to_le_bytes()[..bytes]);
            }
        }
        Ok(())
    }

    fn pm_data_range(&self, slot: usize, index: i16, bytes: usize) -> Result<(&SharedRam, usize), u32> {
        let offset = usize::try_from(index).map_err(|_| EINVAL)?;
        let data = &self.pm_data[slot].as_ref().ok_or(EINVAL)?.0;
        if !matches!(bytes, 2 | 4) || offset + bytes > data.len() { return Err(EINVAL); }
        Ok((data, offset))
    }

    fn pm_entry(&self, hwnd: u32) -> Option<(&Window, &PmWindow)> {
        let window = self.windows[self.pm_slot(hwnd)?].as_ref()?;
        Some((window, window.pm.as_ref()?))
    }

    fn pm_window(&self, hwnd: u32) -> Option<&PmWindow> {
        Some(self.pm_entry(hwnd)?.1)
    }

    pub(crate) fn pm_queue(&self, hwnd: u32) -> Option<u32> {
        Some(self.pm_window(hwnd)?.queue)
    }

    pub(crate) fn rebind_pm_window(&mut self, process: u32, hwnd: u32, queue: u32) -> Result<(), u32> {
        let (window, _) = self.pm_entry(hwnd).ok_or(ENOENT)?;
        if window.process != process { return Err(EPERM); }
        self.pm_window_mut(hwnd).unwrap().queue = queue;
        if let Some(Capture::Pm { queue: current, window, .. }) = &mut self.capture {
            if *window == hwnd { *current = queue; }
        }
        Ok(())
    }

    pub(crate) fn pm_exists(&self, hwnd: u32) -> bool {
        matches!(hwnd, 1 | 2) || self.pm_window(hwnd).is_some()
    }

    pub(crate) fn pm_client_size(&self, hwnd: u32, desktop: [i32; 2]) -> Option<[i32; 2]> {
        match hwnd {
            1 => Some(desktop),
            2 => Some([0; 2]),
            _ => self.pm_window(hwnd).map(|window| {
                let [_, _, width, height] = window.bounds;
                [width, height]
            }),
        }
    }

    pub(crate) fn pm_parent_size(&self, hwnd: u32, desktop: [i32; 2]) -> Option<[i32; 2]> {
        self.pm_client_size(self.pm_window(hwnd)?.parent, desktop)
    }

    pub(crate) fn pm_placement(&self, hwnd: u32) -> Option<([i32; 4], u32)> {
        let pm = self.pm_window(hwnd)?;
        let style = if pm.iconified { (pm.style & !PM_MAXIMIZED) | PM_MINIMIZED } else { pm.style & !PM_MINIMIZED };
        Some((pm.bounds, style))
    }

    pub(crate) fn reserve_pm_icon_position(
        &mut self, process: u32, hwnd: u32, preferred: Option<[i32; 2]>, screen: [i32; 2], icon: [i32; 2],
    ) -> Result<[i32; 4], u32> {
        let slot = self.pm_slot(hwnd).ok_or(ENOENT)?;
        let window = self.windows[slot].ok_or(ENOENT)?;
        if window.process != process { return Err(EPERM); }
        if self.pm_class_name(hwnd) != Some(b"#1") { return Err(EINVAL); }
        let position = self.find_pm_icon_position(hwnd, preferred, screen, icon, &[])?;
        self.store_pm_icon_position(slot, position)?;
        self.windows[slot].as_mut().unwrap().pm.as_mut().unwrap().style |= PM_MINIMIZED;
        Ok(position)
    }

    fn store_pm_icon_position(&self, slot: usize, [x, y, ..]: [i32; 4]) -> Result<(), u32> {
        let (data, offset) = self.pm_data_range(slot, MINIMIZED_POSITION, 4)?;
        let disk_position = [x as i16, y as i16].map(i16::to_le_bytes);
        data.write(offset, disk_position.as_flattened());
        Ok(())
    }

    fn find_pm_icon_position(
        &self, hwnd: u32, preferred: Option<[i32; 2]>, screen: [i32; 2], icon: [i32; 2],
        planned: &[Option<[i32; 4]>],
    ) -> Result<[i32; 4], u32> {
        let parent = self.pm_window(hwnd).ok_or(ENOENT)?.parent;
        if icon.into_iter().zip(screen).any(|(image, extent)| image <= 0 || image > extent) {
            return Err(ENOSPC);
        }

        // The icon grid leaves room for the label and the gap between icons.
        let limit = core::array::from_fn::<_, 2, _>(|axis| i64::from((screen[axis] - icon[axis]).min(i32::from(i16::MAX))));
        let origin: [i64; 2] = core::array::from_fn(|axis| [8, 14][axis].min(limit[axis]));
        let step = [i64::from(icon[0]) + 17, i64::from(icon[1]) + 18];
        let [columns, rows] = core::array::from_fn(|axis| (limit[axis] - origin[axis]) / step[axis] + 1);
        let mut start = 0;
        if let Some(point) = preferred {
            let [column, row] = core::array::from_fn(|axis| {
                i64::from(point[axis]).div_euclid(step[axis]).clamp(0, [columns, rows][axis] - 1)
            });
            start = row * columns + column;
        }
        let cells = columns * rows;
        (0..cells.min(2 * MAX_WINDOWS as i64)).find_map(|advance| {
            let cell = (start + advance) % cells;
            let x = (origin[0] + cell % columns * step[0]) as i16;
            let y = (origin[1] + cell / columns * step[1]) as i16;
            let packed = u32::from(x as u16) | (u32::from(y as u16) << 16);
            let taken = planned.iter().flatten().any(|position| position[..2] == [i32::from(x), i32::from(y)])
                || self.pm_children(parent).any(|(sibling, pm)| {
                let handle = sibling.id | PM_HWND;
                handle != hwnd && (
                    pm.iconified && pm.bounds[..2] == [i32::from(x), i32::from(y)]
                    || pm.style & PM_MINIMIZED != 0 && self.query_pm_data(handle, MINIMIZED_POSITION, 4) == Ok(packed)
                )
            });
            (!taken).then_some([i32::from(x), i32::from(y), icon[0], icon[1]])
        }).ok_or(ENOSPC)
    }

    pub(crate) fn plan_pm_icon_position(
        &self, hwnd: u32, screen: [i32; 2], icon: [i32; 2], planned: &[Option<[i32; 4]>],
    ) -> Result<[i32; 4], u32> {
        let window = self.pm_window(hwnd).ok_or(ENOENT)?;
        if self.pm_class_name(hwnd) != Some(b"#1") { return Err(EINVAL); }
        let preferred = if window.style & PM_MINIMIZED != 0 {
            let point = self.query_pm_data(hwnd, MINIMIZED_POSITION, 4)?;
            Some([i32::from(point as i16), i32::from((point >> 16) as i16)])
        } else {
            None
        };
        self.find_pm_icon_position(hwnd, preferred, screen, icon, planned)
    }

    fn pm_children(&self, parent: u32) -> impl Iterator<Item = (&Window, PmWindow)> {
        self.windows.iter().flatten().filter_map(move |window| {
            let pm = window.pm.filter(|pm| pm.parent == parent)?;
            Some((window, pm))
        })
    }

    pub(crate) fn pm_window_from_id(&self, parent: u32, id: u16) -> Option<u32> {
        self.pm_children(parent).filter(|(_, pm)| pm.child_id == id)
            .min_by_key(|(window, _)| window.pm_z_order())
            .map(|(window, _)| window.id | PM_HWND)
    }

    pub(crate) fn pm_ordered_children(&self, parent: u32) -> impl DoubleEndedIterator<Item = (u32, u16)> {
        let mut order = [((0, core::cmp::Reverse(0)), 0); MAX_WINDOWS];
        let mut len = 0;
        for (window, pm) in self.pm_children(parent) {
            order[len] = (window.pm_z_order(), pm.child_id);
            len += 1;
        }
        order[..len].sort_unstable_by_key(|&(key, _)| key);
        order.into_iter().take(len).map(|((_, id), child_id)| (id.0 | PM_HWND, child_id))
    }

    pub(crate) fn enum_pm_dialog_item(&self, dialog: u32, mut child: u32, code: u16) -> Option<u32> {
        const GROUP: u32 = 0x0001_0000;
        const TAB_STOP: u32 = 0x0002_0000;

        if code > 7 || !self.pm_exists(dialog) { return None; }
        if code >= 2 {
            loop {
                let parent = self.pm_window(child)?.parent;
                if parent == dialog { break; }
                child = parent;
            }
        }
        let mut order = [0; MAX_WINDOWS];
        let mut count = 0;
        for (hwnd, _) in self.pm_ordered_children(dialog) {
            order[count] = hwnd;
            count += 1;
        }
        let all = &order[..count];
        let index = if code >= 2 { all.iter().position(|&hwnd| hwnd == child)? } else { 0 };
        let (items, current) = if code >= 4 {
            let starts_group = |&hwnd| self.pm_window(hwnd).is_some_and(|pm| pm.style & GROUP != 0);
            let first = all[..=index].iter().rposition(starts_group).unwrap_or(0);
            let last = all[index + 1..].iter().position(starts_group)
                .map_or(count, |next| index + 1 + next);
            (&all[first..last], index - first)
        } else {
            (all, index)
        };
        let selectable = |&&hwnd: &&u32| self.pm_window(hwnd).is_some_and(|pm| {
            pm.visible && pm.style & PM_DISABLED == 0 && (code >= 4 || pm.style & TAB_STOP != 0)
        });
        match code {
            0 => items.iter().find(selectable),
            1 => items.iter().rev().find(selectable),
            2 | 6 => items.iter().cycle().skip(current + 1).take(items.len())
                .find(selectable).or_else(|| items.get(current)),
            3 | 7 => items.iter().rev().cycle().skip(items.len() - current).take(items.len())
                .find(selectable).or_else(|| items.get(current)),
            4 => items.first(),
            5 => items.last(),
            _ => None,
        }.copied()
    }

    pub(crate) fn pm_window_snapshot(&self, parent: u32, descendants: bool) -> Result<[u32; MAX_WINDOWS], u32> {
        if !self.pm_exists(parent) { return Err(ENOENT); }
        let mut pending = [0; MAX_WINDOWS];
        let mut count = 0;
        for (window, _) in self.pm_ordered_children(parent).rev() {
            pending[count] = window;
            count += 1;
        }
        let mut windows = [0; MAX_WINDOWS];
        for window in &mut windows {
            if count == 0 { break; }
            count -= 1;
            *window = pending[count];
            if descendants {
                for (child, _) in self.pm_ordered_children(*window).rev() {
                    pending[count] = child;
                    count += 1;
                }
            }
        }
        Ok(windows)
    }

    pub(crate) fn begin_pm_enumeration(&mut self, process: u32, parent: u32) -> Result<u32, u32> {
        let windows = self.pm_window_snapshot(parent, false)?;
        self.begin_pm_snapshot(process, windows)
    }

    pub(crate) fn begin_pm_snapshot(&mut self, process: u32, windows: [u32; MAX_WINDOWS]) -> Result<u32, u32> {
        let slot = self.pm_enumerations.iter().position(Option::is_none).ok_or(ENOSPC)?;
        let handle = self.next_pm_enumeration;
        self.next_pm_enumeration = handle.checked_add(1).ok_or(EOVERFLOW)?;
        self.pm_enumerations[slot] = Some(PmEnumeration { handle, process, windows, next: 0 });
        Ok(handle)
    }

    fn pm_enumeration(&self, process: u32, handle: u32) -> Option<usize> {
        self.pm_enumerations.iter().position(|slot| {
            slot.as_ref().is_some_and(|entry| entry.process == process && entry.handle == handle)
        })
    }

    pub(crate) fn next_pm_enumeration_window(
        &mut self, process: u32, handle: u32, destroying: impl Fn(&Self, u32) -> bool,
    ) -> Result<Option<u32>, u32> {
        self.next_pm_snapshot_window(process, handle, true, destroying)
    }

    pub(crate) fn next_pm_snapshot_window(
        &mut self, process: u32, handle: u32, lock: bool, destroying: impl Fn(&Self, u32) -> bool,
    ) -> Result<Option<u32>, u32> {
        let Some(slot) = self.pm_enumeration(process, handle) else { return Ok(None); };
        let mut next = self.pm_enumerations[slot].as_ref().unwrap().next;
        loop {
            let entry = self.pm_enumerations[slot].as_ref().unwrap();
            let Some(hwnd) = entry.windows.get(next).copied().filter(|hwnd| *hwnd != 0) else {
                self.pm_enumerations[slot].as_mut().unwrap().next = 0;
                return Ok(None);
            };
            next += 1;
            if self.pm_exists(hwnd) && !destroying(self, hwnd) {
                if lock { self.lock_pm_window(process, hwnd, true)?; }
                self.pm_enumerations[slot].as_mut().unwrap().next = next;
                return Ok(Some(hwnd));
            }
        }
    }

    pub(crate) fn end_pm_enumeration(&mut self, process: u32, handle: u32) -> bool {
        let Some(slot) = self.pm_enumeration(process, handle) else { return false; };
        self.pm_enumerations[slot] = None;
        true
    }

    pub(crate) fn query_pm_window(&self, hwnd: u32, relation: u16) -> Option<u32> {
        let (parent, reference, highest_key) = match relation {
            0 | 1 => {
                let (window, pm) = self.pm_entry(hwnd)?;
                (pm.parent, Some(window.pm_z_order()), relation == 1)
            }
            2 | 3 if self.pm_exists(hwnd) => (hwnd, None, relation == 3),
            4 => return Some(self.pm_window(hwnd)?.owner).filter(|&owner| owner != 0),
            5 => return Some(self.pm_window(hwnd)?.parent),
            6 | 7 => return self.query_pm_main_window(hwnd, relation == 7),
            8 => {
                let window = self.pm_window(hwnd)?;
                let mut owner = window.owner;
                while let Some(candidate) = self.pm_window(owner) {
                    if candidate.parent == window.parent { return Some(owner); }
                    owner = candidate.parent;
                }
                return None;
            }
            _ => return None,
        };
        let candidates = self.pm_children(parent).map(|(window, _)| window);
        let window = if highest_key {
            candidates.filter(|window| reference.is_none_or(|key| window.pm_z_order() < key))
                .max_by_key(|window| window.pm_z_order())
        } else {
            candidates.filter(|window| reference.is_none_or(|key| window.pm_z_order() > key))
                .min_by_key(|window| window.pm_z_order())
        }?;
        Some(window.id | PM_HWND)
    }

    pub(crate) fn pm_owned_by(&self, mut hwnd: u32, owner: u32) -> bool {
        for _ in 0..MAX_WINDOWS {
            let Some(parent) = self.query_pm_window(hwnd, 8) else { return false; };
            if parent == owner { return true; }
            hwnd = parent;
        }
        false
    }

    fn query_pm_main_window(&self, hwnd: u32, previous: bool) -> Option<u32> {
        let root = matches!(hwnd, 1 | 2);
        let parent = if root { hwnd } else { self.pm_window(hwnd)?.parent };
        if root && previous { return None; }

        let mut siblings = [(0, 0); MAX_WINDOWS];
        let mut len = 0;
        for (window, _) in self.pm_ordered_children(parent) {
            siblings[len] = (window, self.query_pm_window(window, 8).unwrap_or(0));
            len += 1;
        }
        let siblings = &siblings[..len];
        let mut stack = [(0, 0); MAX_WINDOWS + 1];
        let mut depth = 0;
        let mut found = root;
        let (mut first, mut last) = (None, None);
        while let Some((owner, next)) = stack.get_mut(depth) {
            let Some(index) = (*next..len).find(|&index| siblings[index].1 == *owner) else {
                if depth == 0 { break; }
                depth -= 1;
                continue;
            };
            *next = index + 1;
            let window = siblings[index].0;
            if window == hwnd {
                found = true;
                if previous && last.is_some() { return last; }
            } else if self.pm_class_name(window) == Some(b"#1") &&
                self.pm_visible(window) && self.pm_enabled(window)
            {
                if found && !previous { return Some(window); }
                first.get_or_insert(window);
                last = Some(window);
            }
            // Each window has one normalized owner. Traversal from owner zero visits
            // each reachable window once, leaving disconnected ownership cycles out.
            depth += 1;
            stack[depth] = (window, 0);
        }
        found.then_some(if previous { last } else { first }).flatten()
    }

    pub(crate) fn pm_lock_count(&self, hwnd: u32) -> u32 {
        self.pm_locks.iter().flatten().filter(|lock| lock.hwnd == hwnd)
            .map(|lock| u32::from(lock.count)).sum()
    }

    pub(crate) fn lock_pm_window(&mut self, process: u32, hwnd: u32, acquire: bool) -> Result<(), u32> {
        if !self.pm_exists(hwnd) { return Err(ENOENT); }
        let owned = self.pm_locks.iter().position(|lock|
            lock.is_some_and(|lock| lock.process == process && lock.hwnd == hwnd));
        if acquire {
            if self.pm_lock_count(hwnd) >= i16::MAX as u32 { return Err(EOVERFLOW); }
            let slot = owned.or_else(|| self.pm_locks.iter().position(Option::is_none)).ok_or(ENOSPC)?;
            let count = self.pm_locks[slot].map_or(1, |lock| lock.count + 1);
            self.pm_locks[slot] = Some(PmWindowLock { hwnd, process, count });
        } else {
            let slot = owned.ok_or(EPERM)?;
            let lock = self.pm_locks[slot].as_mut().unwrap();
            lock.count -= 1;
            if lock.count == 0 { self.pm_locks[slot] = None; }
        }
        Ok(())
    }

    pub(crate) fn pm_subtree_locked(&self, hwnd: u32) -> bool {
        self.pm_locks.iter().flatten().any(|lock| self.pm_in_subtree(hwnd, lock.hwnd))
    }

    fn reap_pm_locks(&mut self, exited_process: Option<u32>) {
        for index in 0..self.pm_locks.len() {
            if self.pm_locks[index].is_some_and(|lock| Some(lock.process) == exited_process || !self.pm_exists(lock.hwnd)) {
                self.pm_locks[index] = None;
            }
        }
    }

    fn pm_origin(&self, mut hwnd: u32) -> Option<[i64; 2]> {
        let mut origin = [0; 2];
        while !matches!(hwnd, 1 | 2) {
            let window = self.pm_window(hwnd)?;
            origin[0] += i64::from(window.bounds[0]);
            origin[1] += i64::from(window.bounds[1]);
            hwnd = window.parent;
        }
        Some(origin)
    }

    pub(crate) fn pm_map_offset(&self, from: u32, to: u32) -> Option<[i32; 2]> {
        let [fx, fy] = self.pm_origin(from)?;
        let [tx, ty] = self.pm_origin(to)?;
        Some([i32::from((fx - tx) as i16), i32::from((fy - ty) as i16)])
    }

    pub(crate) fn pm_window_from_point(
        &self, hwnd: u32, point: [i32; 2], descendants: bool, desktop: [i32; 2],
    ) -> Option<u32> {
        self.pm_window_at_point(hwnd, point, descendants, desktop, |_| true)
    }

    pub(crate) fn pm_window_at_point(
        &self, hwnd: u32, point: [i32; 2], descendants: bool, desktop: [i32; 2],
        accept: impl Fn(u32) -> bool,
    ) -> Option<u32> {
        fn contains([left, bottom, right, top]: [i64; 4], [x, y]: [i64; 2]) -> bool {
            (left..right).contains(&x) && (bottom..top).contains(&y)
        }

        let [x, y] = point.map(i64::from);
        if !self.pm_visible(hwnd) { return None; }
        let screen = [0, 0, i64::from(desktop[0]), i64::from(desktop[1])];
        let absolute = if hwnd == 1 {
            [x, y]
        } else {
            let placement = self.pm_surface_placement(hwnd)?;
            let [left, top] = placement.top_left;
            let absolute = [x + left, y + top - i64::from(self.pm_window(hwnd)?.bounds[3])];
            if !contains(placement.clip, absolute) { return None; }
            absolute
        };
        if !contains(screen, absolute) { return None; }
        if self.pm_window(hwnd).is_some_and(|window| window.iconified) {
            return accept(hwnd).then_some(hwnd);
        }

        self.windows.iter().flatten().filter_map(|window| {
            let candidate = window.id | PM_HWND;
            if candidate == hwnd || window.pm.is_none() || !accept(candidate) { return None; }
            let placement = self.pm_geometry(candidate, hwnd)?;
            (contains(placement.clip, [x, y]) && (descendants || placement.depth == 1))
                .then_some((candidate, placement.depth))
        }).max_by(|&a, &b| self.compare_pm_surfaces(a, b))
            .map(|(target, _)| target).or_else(|| accept(hwnd).then_some(hwnd))
    }

    pub(crate) fn pm_desktop_surface(&self, process: u32, hwnd: u32) -> Option<[i32; 4]> {
        let (window, pm) = self.pm_entry(hwnd)?;
        if window.process != process { return None; }
        let mut ancestor = pm.parent;
        while let Some(parent) = self.pm_window(ancestor) {
            ancestor = parent.parent;
        }
        (ancestor == 1).then_some(pm.bounds)
    }

    fn pm_window_dc_slot(&self, hwnd: u32) -> Option<usize> {
        match hwnd {
            1 | 2 => Some(MAX_WINDOWS + hwnd as usize - 1),
            _ => self.pm_slot(hwnd),
        }
    }

    pub(crate) fn open_pm_window_dc(
        &mut self, process: u32, hwnd: u32, cached: bool,
    ) -> Result<NonZeroU32, u32> {
        let slot = self.pm_window_dc_slot(hwnd).ok_or(ENOENT)?;
        if process == 0 || slot < MAX_WINDOWS && self.windows[slot].unwrap().process != process {
            return Err(EPERM);
        }
        let slot = if cached {
            self.pm_window_dcs[PERSISTENT_WINDOW_DCS..].iter().position(Option::is_none)
                .map(|index| PERSISTENT_WINDOW_DCS + index).ok_or(ENOSPC)?
        } else {
            if self.pm_window_dcs[slot].is_some() { return Err(EBUSY); }
            slot
        };
        let id = self.next_pm_window_dc;
        self.next_pm_window_dc = id.checked_add(crate::ninep::pm_window_dc::HANDLE_STEP).ok_or(EOVERFLOW)?;
        self.pm_window_dcs[slot] = Some(PmWindowDcLease { id, process, window: hwnd, clip_flags: None });
        Ok(id)
    }

    pub(crate) fn pm_window_dc_access(&self, hwnd: u32, id: NonZeroU32) -> Result<(usize, PmWindowDcLease), u32> {
        let slot = self.pm_window_dc_slot(hwnd).ok_or(crate::EBADF)?;
        if let Some(lease) = self.pm_window_dcs[slot].filter(|lease| lease.id == id) {
            return Ok((slot, lease));
        }
        self.pm_window_dcs.iter().enumerate().skip(PERSISTENT_WINDOW_DCS).find_map(|(slot, entry)| {
            entry.filter(|lease| lease.id == id && lease.window == hwnd).map(|lease| (slot, lease))
        }).ok_or(crate::EBADF)
    }

    pub(crate) fn set_pm_window_dc_clip(&mut self, slot: usize, flags: u32) -> Result<(), u32> {
        use crate::ninep::pm_window_dc::{CACHE_CLIP_FLAGS, PSF_CLIPDOWNWARDS, PSF_CLIPUPWARDS};

        let directions = PSF_CLIPUPWARDS | PSF_CLIPDOWNWARDS;
        if slot < PERSISTENT_WINDOW_DCS || flags & !CACHE_CLIP_FLAGS != 0 || flags & directions == directions {
            return Err(EINVAL);
        }
        let lease = self.pm_window_dcs[slot].as_mut().ok_or(crate::EBADF)?;
        if lease.clip_flags.is_some() { return Err(EBUSY); }
        lease.clip_flags = Some(flags);
        Ok(())
    }

    pub(crate) fn query_pm_window_dc(&self, process: u32, hwnd: u32) -> Option<NonZeroU32> {
        let slot = self.pm_window_dc_slot(hwnd)?;
        self.pm_window_dcs[slot].filter(|lease| lease.process == process).map(|lease| lease.id)
    }

    pub(crate) fn pm_window_from_dc(&self, process: u32, handle: u32) -> Option<u32> {
        self.pm_window_dcs[..PERSISTENT_WINDOW_DCS].iter().flatten()
            .find(|lease| lease.id.get() == handle && lease.process == process).map(|lease| lease.window)
    }

    pub(crate) fn close_pm_window_dc(&mut self, hwnd: u32, id: NonZeroU32) {
        if let Ok((slot, _)) = self.pm_window_dc_access(hwnd, id) {
            self.pm_window_dcs[slot] = None;
        }
    }

    pub(crate) fn pm_window_dc_geometry(
        &self, hwnd: u32, cached: bool, flags: Option<u32>, screen: [i32; 2], visible: &mut Region,
    ) -> Result<PmWindowDcGeometry, u32> {
        use crate::ninep::pm_window_dc::{
            PSF_CLIPCHILDREN, PSF_CLIPDOWNWARDS, PSF_CLIPSIBLINGS, PSF_CLIPUPWARDS,
            PSF_LOCKWINDOWUPDATE, PSF_PARENTCLIP,
        };

        *visible = Region::EMPTY;
        let size = self.pm_client_size(hwnd, screen).ok_or(ENOENT)?;
        let options = flags.unwrap_or_default();
        let children = options & PSF_CLIPCHILDREN != 0;
        let siblings = options & PSF_CLIPSIBLINGS != 0;
        let structural_clip = children || siblings;
        let mut clip_window = hwnd;
        if !structural_clip && options & PSF_PARENTCLIP != 0 {
            if let Some(window) = self.pm_window(hwnd) { clip_window = window.parent; }
        }
        if cached && (flags.is_none() || clip_window != hwnd) {
            while let Some(window) = self.pm_window(clip_window).filter(|window| window.style & PM_PARENT_CLIP != 0) {
                clip_window = window.parent;
            }
        }
        let parent_clip = clip_window != hwnd;
        let empty = PmWindowDcGeometry { size, origin: [0; 2], parent_clip };
        if clip_window == 2 || !self.pm_root_visible[0] || !self.pm_visible(hwnd)
            || options & PSF_LOCKWINDOWUPDATE == 0 && self.pm_output_locked(hwnd)
        {
            return Ok(empty);
        }
        let screen_clip = [0, 0, i64::from(screen[0]), i64::from(screen[1])];
        let to_screen = |[left, bottom, right, top]: [i64; 4]| {
            let [l, b, r, t] = screen_clip;
            let clip = [left.max(l), bottom.max(b), right.min(r), top.min(t)];
            if clip[0] >= clip[2] || clip[1] >= clip[3] { return None; }
            let [left, bottom, right, top] = clip.map(|point| point as i32);
            Some(RasterRect::new(left, bottom, right, top))
        };
        let clip = if clip_window == 1 {
            screen_clip
        } else {
            let Some(placement) = self.pm_surface_placement(clip_window) else { return Ok(empty); };
            placement.clip
        };
        let Some(clip) = to_screen(clip) else { return Ok(empty); };
        let [x, y] = self.pm_origin(hwnd).ok_or(ENOENT)?;
        let origin = [i32::try_from(x).map_err(|_| EOVERFLOW)?, i32::try_from(y).map_err(|_| EOVERFLOW)?];
        *visible = Region::rectangle(clip);
        let mut exclude = |hwnd| {
            if let Some(clip) = self.pm_surface_placement(hwnd).and_then(|item| to_screen(item.clip)) {
                visible.exclude_rect(clip).map_err(|_| ENOSPC)?;
            }
            Ok::<(), u32>(())
        };
        let custom = flags.is_some() && !parent_clip;
        let exclude_children = if custom {
            children
        } else {
            clip_window == 1 || self.pm_window(clip_window).is_some_and(|window| window.style & PM_CLIP_CHILDREN != 0)
        };
        if exclude_children {
            for (child, _) in self.pm_children(clip_window) {
                exclude(child.id | PM_HWND)?;
            }
        }
        let mut node = clip_window;
        while let Some((window, pm)) = self.pm_entry(node) {
            let (above, below) = if custom && node == hwnd {
                let above = siblings || !structural_clip && options & PSF_CLIPUPWARDS != 0;
                let below = !structural_clip && options & PSF_CLIPDOWNWARDS != 0;
                (above, below)
            } else {
                (pm.style & PM_CLIP_SIBLINGS != 0, false)
            };
            if above || below {
                for (sibling, _) in self.pm_children(pm.parent) {
                    let order = sibling.pm_z_order().cmp(&window.pm_z_order());
                    if above && order.is_lt() || below && order.is_gt() {
                        exclude(sibling.id | PM_HWND)?;
                    }
                }
            }
            node = pm.parent;
        }
        Ok(PmWindowDcGeometry { size, origin, parent_clip })
    }

    /// Window origin and visible ancestor bounds in desktop PM coordinates (y up).
    pub(crate) fn pm_surface_placement(&self, hwnd: u32) -> Option<PmSurfacePlacement> {
        if !self.pm_root_visible[0] { return None; }
        self.pm_geometry(hwnd, 1)
    }

    fn pm_geometry(&self, mut hwnd: u32, ancestor: u32) -> Option<PmSurfacePlacement> {
        let [_, _, width, height] = self.pm_window(hwnd)?.bounds.map(i64::from);
        let mut top_left = [0, height];
        let mut clip = [0, 0, width, height];
        let mut depth = 0;
        while hwnd != ancestor {
            let window = self.pm_window(hwnd)?;
            if !window.visible || (depth != 0 && window.iconified) { return None; }
            let [x, y, width, height] = window.bounds.map(i64::from);
            let [left, bottom, right, top] = clip;
            let bounds = [left.max(0), bottom.max(0), right.min(width), top.min(height)];
            if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] { return None; }
            let [left, bottom, right, top] = bounds;
            clip = [left + x, bottom + y, right + x, top + y];
            top_left[0] += x;
            top_left[1] += y;
            hwnd = window.parent;
            depth += 1;
        }
        if depth != 0 && self.pm_window(ancestor).is_some_and(|window| window.iconified) { return None; }
        Some(PmSurfacePlacement { depth, top_left, clip })
    }

    /// Back-to-front paint order: parent first, then sibling branches by z-order.
    pub(crate) fn compare_pm_surfaces(&self, (mut a, a_depth): (u32, usize), (mut b, b_depth): (u32, usize)) -> core::cmp::Ordering {
        for _ in b_depth..a_depth {
            a = self.pm_window(a).unwrap().parent;
        }
        for _ in a_depth..b_depth {
            b = self.pm_window(b).unwrap().parent;
        }
        if a == b { return a_depth.cmp(&b_depth); }
        loop {
            let (left, left_pm) = self.pm_entry(a).unwrap();
            let (right, right_pm) = self.pm_entry(b).unwrap();
            if left_pm.parent == right_pm.parent {
                return right.pm_z_order().cmp(&left.pm_z_order());
            }
            a = left_pm.parent;
            b = right_pm.parent;
        }
    }

    fn pm_window_mut(&mut self, hwnd: u32) -> Option<&mut PmWindow> {
        if hwnd & PM_HWND == 0 { return None; }
        let id = hwnd & !PM_HWND;
        self.windows.iter_mut().flatten().find(|window| window.id == id)?.pm.as_mut()
    }

    pub(crate) fn pm_visible(&self, mut hwnd: u32) -> bool {
        let initial = hwnd;
        while let Some(window) = self.pm_window(hwnd) {
            if !window.visible || (hwnd != initial && window.iconified) { return false; }
            hwnd = window.parent;
        }
        match hwnd {
            1 | 2 => self.pm_root_visible[hwnd as usize - 1],
            _ => false,
        }
    }

    pub(crate) fn pm_visibility_change(&self, queue: u32) -> Result<(), u32> {
        if self.pm_visibility_lock.is_some_and(|(_, owner, _)| owner != queue) {
            return Err(crate::EAGAIN);
        }
        Ok(())
    }

    pub(crate) fn lock_pm_visibility(&mut self, process: u32, queue: u32, lock: bool) -> Result<(), u32> {
        if lock {
            self.pm_visibility_change(queue)?;
            let depth = match self.pm_visibility_lock {
                Some((_, _, depth)) => depth.checked_add(1).ok_or(EOVERFLOW)?,
                None => NonZeroU32::MIN,
            };
            self.pm_visibility_lock = Some((process, queue, depth));
        } else {
            let Some((owner, holder, depth)) = self.pm_visibility_lock else { return Err(EINVAL); };
            if (owner, holder) != (process, queue) { return Err(EPERM); }
            self.pm_visibility_lock = NonZeroU32::new(depth.get() - 1).map(|depth| (owner, holder, depth));
        }
        Ok(())
    }

    pub(crate) fn pm_initial_hidden_position(&self, window: u32) -> bool {
        self.pm_window(window).is_some_and(|pm| !pm.positioned && !pm.visible)
    }

    pub(crate) fn pm_update_lock_available(&self, queue: u32) -> bool {
        self.pm_update_lock.is_none_or(|lock| lock.queue == queue)
    }

    pub(crate) fn pm_update_unlocked(&self) -> bool {
        self.pm_update_lock.is_none()
    }

    pub(crate) fn pm_output_locked(&self, window: u32) -> bool {
        self.pm_update_lock.is_some_and(|lock| self.pm_in_subtree(lock.window, window))
    }

    pub(crate) fn pm_locked_paint_origin(&self, window: u32) -> Option<[i32; 2]> {
        self.pm_output_locked(window).then(|| {
            self.pm_origin(window).unwrap().map(|coord| {
                (-coord).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
            })
        })
    }

    pub(crate) fn lock_pm_update(
        &mut self, process: u32, queue: u32, window: u32, screen: [i32; 2],
    ) -> Result<(), u32> {
        if window != 0 && !self.pm_in_subtree(1, window) {
            return Err(ENOENT);
        }
        if !self.pm_update_lock_available(queue) {
            return Err(crate::EAGAIN);
        }
        if window == 0 {
            self.release_pm_update_lock();
        } else if self.pm_update_lock.is_none() {
            self.pm_update_lock = Some(PmUpdateLock { process, queue, window, screen });
        }
        Ok(())
    }

    fn release_pm_update_lock(&mut self) {
        if let Some(lock) = self.pm_update_lock.take() {
            self.invalidate_pm_desktop(Some(lock.screen));
        }
    }

    pub(crate) fn enable_pm_update(&mut self, hwnd: u32, enabled: bool) -> Result<bool, u32> {
        if matches!(hwnd, 1 | 2) {
            let old = core::mem::replace(&mut self.pm_root_visible[hwnd as usize - 1], enabled);
            return Ok(old != enabled);
        }
        let pm = self.pm_window(hwnd).ok_or(ENOENT)?;
        if pm.visible == enabled { return Ok(false); }
        self.position_pm(hwnd, pm.bounds, enabled, true, 0)?;
        Ok(true)
    }

    pub(crate) fn pm_enabled(&self, hwnd: u32) -> bool {
        match hwnd {
            1 | 2 => self.pm_root_enabled[hwnd as usize - 1],
            _ => self.pm_window(hwnd).is_some_and(|pm| pm.style & PM_DISABLED == 0),
        }
    }

    pub(crate) fn pm_focus(&self) -> u32 {
        self.pm_focus
    }

    pub(crate) fn pm_active_window(&self) -> u32 {
        self.pm_active
    }

    pub(crate) fn pm_desktop_queues(&self) -> impl Iterator<Item = u32> + '_ {
        let top = self.query_pm_window(1, 2);
        core::iter::successors(top, |&window| self.query_pm_window(window, 0))
            .filter_map(|window| self.pm_queue(window))
    }

    fn repair_pm_focus(&mut self) {
        if !self.pm_exists(self.pm_focus) {
            self.pm_focus = 0;
            self.pm_active = 0;
        }
        if !self.pm_exists(self.pm_active) { self.pm_active = 0; }
    }

    fn pm_parent_frame(&self, mut hwnd: u32) -> Option<u32> {
        while let Some(window) = self.pm_window(hwnd) {
            if self.pm_class_name(hwnd) == Some(b"#1") { return Some(hwnd); }
            hwnd = window.parent;
        }
        None
    }

    pub(crate) fn pm_activation_behind(&self, hwnd: u32) -> Option<u32> {
        let pm = self.pm_window(hwnd)?;
        if self.pm_class_name(hwnd) != Some(b"#1") { return None; }
        let behind = self.pm_children(pm.parent)
            .filter(|(candidate, _)| {
                let window = candidate.id | PM_HWND;
                window != hwnd && self.pm_owned_by(window, hwnd)
            })
            .max_by_key(|(window, _)| window.pm_z_order())
            .map_or(3, |(window, _)| window.id | PM_HWND);
        Some(behind)
    }

    pub(crate) fn pm_deactivation_target(&self, hwnd: u32) -> Result<u32, u32> {
        if self.pm_active != hwnd { return Ok(self.pm_focus); }
        let next = self.pm_children(1)
            .filter(|(window, _)| {
                let window = window.id | PM_HWND;
                window != hwnd && self.pm_visible(window) && self.pm_enabled(window)
                    && self.pm_class_name(window) == Some(b"#1")
            })
            .min_by_key(|(window, _)| window.pm_z_order());
        let Some((frame, _)) = next else { return Ok(0); };
        self.pm_activation_target(frame.id | PM_HWND)
    }

    pub(crate) fn pm_activation_target(&self, requested: u32) -> Result<u32, u32> {
        let frame = self.pm_parent_frame(requested).ok_or(ENOENT)?;
        if self.pm_window(frame).is_some_and(|window| window.iconified) { return Ok(frame); }
        let saved = self.query_pm_data(frame, 24, 4).unwrap_or_default();
        if saved != 0 && self.pm_in_subtree(frame, saved) {
            return Ok(saved);
        }
        Ok(self.pm_window_from_id(frame, 0x8008).unwrap_or(frame))
    }

    /// Apply a frame's default focus processing during the serialized focus change.
    pub(crate) fn apply_pm_frame_focus(
        &mut self, queue: u32, frame: u32, gaining: bool, forwarded_flags: u16,
    ) -> Result<[u32; 2], u32> {
        use crate::ninep::pm_queue::{FRAME_FOCUS_ACTIVATE, FRAME_FOCUS_RAISE, FRAME_FOCUS_SKIP_DEFAULT};

        const NO_SET_ACTIVE: u16 = 0x0004;
        const NO_LOSE_ACTIVE: u16 = 0x0008;
        const NO_RAISE: u16 = 0x0040 | 0x0080;

        let change = self.pm_focus_change.filter(|change| change.committed == gaining).ok_or(EPERM)?;
        let focus = self.pm_focus;
        if self.pm_queue(frame) != Some(queue) || self.pm_parent_frame(focus) != Some(frame) {
            return Err(EPERM);
        }
        let flags = change.flags | forwarded_flags;
        let mut actions = u32::from(flags) << 16;
        if flags & FRAME_FOCUS_SKIP_DEFAULT != 0 { return Ok([focus, actions]); }
        if gaining {
            let slot = self.pm_slot(frame).ok_or(ENOENT)?;
            let (data, offset) = self.pm_data_range(slot, 24, 4)?;
            data.write(offset, &focus.to_le_bytes());
            if self.pm_active != frame && flags & NO_RAISE == 0 { actions |= FRAME_FOCUS_RAISE; }
            if flags & NO_SET_ACTIVE == 0 {
                if self.pm_active != frame { actions |= FRAME_FOCUS_ACTIVATE; }
                self.pm_active = frame;
            }
        } else if self.pm_active == frame && flags & NO_LOSE_ACTIVE == 0
            && self.pm_parent_frame(change.target) != Some(frame)
        {
            self.pm_active = 0;
            actions |= FRAME_FOCUS_ACTIVATE;
        }
        Ok([focus, actions])
    }

    pub(crate) fn begin_pm_focus(&mut self, process: u32, queue: u32, target: u32) -> Result<u32, u32> {
        self.begin_pm_focus_with_flags(process, queue, target, 0)
    }

    pub(crate) fn begin_pm_focus_with_flags(&mut self, process: u32, queue: u32, target: u32, flags: u16) -> Result<u32, u32> {
        if self.pm_focus_change.is_some() { return Err(EBUSY); }
        if target != 0 && !self.pm_in_subtree(1, target) { return Err(ENOENT); }
        if target != self.pm_focus {
            self.pm_focus_change = Some(PmFocusChange { process, queue, target, flags, committed: false });
        }
        Ok(self.pm_focus)
    }

    pub(crate) fn commit_pm_focus(&mut self, queue: u32, target: u32) -> Result<(), u32> {
        if target != 0 && !self.pm_in_subtree(1, target) { return Err(ENOENT); }
        let change = self.pm_focus_change.as_mut().filter(|change| {
            change.queue == queue && change.target == target && !change.committed
        }).ok_or(EPERM)?;
        change.committed = true;
        self.pm_focus = target;
        Ok(())
    }

    pub(crate) fn end_pm_focus(&mut self, queue: u32) -> Result<(), u32> {
        if !self.pm_focus_change.is_some_and(|change| change.queue == queue) { return Err(EPERM); }
        self.pm_focus_change = None;
        Ok(())
    }

    // The returned flag requests WM_ENABLE for a changed application window.
    pub(crate) fn set_pm_enabled(&mut self, hwnd: u32, enabled: bool) -> Result<bool, u32> {
        if matches!(hwnd, 1 | 2) {
            self.pm_root_enabled[hwnd as usize - 1] = enabled;
            return Ok(false);
        }
        let pm = self.pm_window_mut(hwnd).ok_or(ENOENT)?;
        let style = if enabled { pm.style & !PM_DISABLED } else { pm.style | PM_DISABLED };
        let changed = style != pm.style;
        pm.style = style;
        Ok(changed)
    }

    fn pm_parent_coverage(&self, child: &PmWindow) -> Option<[i32; 4]> {
        if !child.visible { return None; }
        let parent = self.pm_window(child.parent)?;
        let placement = self.pm_surface_placement(child.parent)?;
        let [parent_x, parent_top] = placement.top_left;
        let parent_y = parent_top - i64::from(parent.bounds[3]);
        let [l, b, r, t] = placement.clip;
        let clip = [(l - parent_x) as i32, (b - parent_y) as i32, (r - parent_x) as i32, (t - parent_y) as i32];
        let [x, y, width, height] = child.bounds;
        pm_clip([x, y, x.saturating_add(width), y.saturating_add(height)], clip)
    }

    fn pm_invalidate_exposure(&mut self, hwnd: u32, old: PmWindow, new: PmWindow) {
        let old_cover = self.pm_parent_coverage(&old);
        let new_cover = self.pm_parent_coverage(&new);
        if let Some(exposed) = old_cover.and_then(|cover| pm_uncovered(cover, new_cover)) {
            self.invalidate_pm_placement(old.parent, exposed);
        }

        let [x, y, width, height] = new.bounds;
        let [old_x, old_y, old_width, old_height] = old.bounds;
        let moved = (x, y) != (old_x, old_y) && (width, height) == (old_width, old_height);
        if let Some([l, b, r, t]) = new_cover.filter(|_| moved && old.visible) {
            let old_local = old_cover.map(|[l, b, r, t]| [l - old_x, b - old_y, r - old_x, t - old_y]);
            if let Some([l, b, r, t]) = pm_uncovered([l - x, b - y, r - x, t - y], old_local) {
                self.invalidate_pm_placement(hwnd, [l, b, r, t]);
                self.invalidate_pm_placement(old.parent, [l + x, b + y, r + x, t + y]);
            }
        }
    }

    pub(crate) fn position_pm_batch(
        &mut self, queue: u32, batch: impl Iterator<Item = Result<PmPlacement, u32>> + Clone,
    ) -> Result<(), u32> {
        self.position_pm_batch_with_icons(queue, batch, [0; 2], [0; 2], PmPlacementAccess::Queue)
    }

    pub(crate) fn position_pm_batch_with_icons(
        &mut self, queue: u32, batch: impl Iterator<Item = Result<PmPlacement, u32>> + Clone,
        screen: [i32; 2], icon: [i32; 2], access: PmPlacementAccess,
    ) -> Result<(), u32> {
        self.position_pm_batch_preserving_pixels(queue, batch, screen, icon, access, |_, _, _, _, _| None)
    }

    pub(crate) fn position_pm_batch_preserving_pixels(
        &mut self, queue: u32, batch: impl Iterator<Item = Result<PmPlacement, u32>> + Clone,
        screen: [i32; 2], icon: [i32; 2], access: PmPlacementAccess,
        mut copy_pixels: impl FnMut(u32, i32, [i32; 2], PmResizeCopy, &[[i32; 4]]) -> Option<PmDamage>,
    ) -> Result<(), u32> {
        let first = batch.clone().next().ok_or(EINVAL)??;
        let parent = self.pm_window(first.window).ok_or(ENOENT)?.parent;
        if matches!(access, PmPlacementAccess::Siblings { parent: expected } if expected != parent) {
            return Err(EINVAL);
        }
        let mut seen = [None; MAX_WINDOWS];
        let mut planned_icons = [None; MAX_WINDOWS];
        for placement in batch.clone() {
            let placement = placement?;
            let slot = self.pm_slot(placement.window).ok_or(ENOENT)?;
            let entry = self.windows[slot].unwrap();
            let window = entry.pm.unwrap();
            if window.queue != queue {
                let allowed = match access {
                    PmPlacementAccess::Queue => false,
                    PmPlacementAccess::Owned => batch.clone().any(|root| {
                        root.is_ok_and(|root| {
                            self.pm_queue(root.window) == Some(queue) && self.pm_owned_by(placement.window, root.window)
                        })
                    }),
                    PmPlacementAccess::Process(process) => entry.process == process,
                    PmPlacementAccess::Siblings { .. } => true,
                };
                if !allowed { return Err(EPERM); }
            }
            if window.parent != parent || placement.bounds[2] < 0 || placement.bounds[3] < 0 {
                return Err(EINVAL);
            }
            if !matches!(placement.behind, 0 | 3 | 4)
                && (placement.behind == placement.window
                    || self.pm_window(placement.behind).is_none_or(|sibling| sibling.parent != parent))
            {
                return Err(EINVAL);
            }
            let changes_frame = !matches!(placement.frame, PmFramePlacement::Unchanged);
            if seen[slot].is_some_and(|earlier| earlier || changes_frame) { return Err(EINVAL); }
            seen[slot] = Some(changes_frame);
            if changes_frame {
                if self.pm_class_name(placement.window) != Some(b"#1") { return Err(EINVAL); }
                if matches!(placement.frame, PmFramePlacement::Maximize([_, _, width, height])
                    | PmFramePlacement::Minimize([_, _, width, height]) if width < 0 || height < 0) {
                    return Err(EINVAL);
                }
                self.pm_data_range(slot, RESTORE_POSITION, 4)?;
                self.pm_data_range(slot, RESTORE_SIZE, 4)?;
            }
            if matches!(placement.frame, PmFramePlacement::Minimize(_)) {
                self.pm_data_range(slot, MINIMIZED_POSITION, 4)?;
                planned_icons[slot] = Some(self.plan_pm_icon_position(
                    placement.window, screen, icon, &planned_icons,
                )?);
            }
        }
        for placement in batch {
            let PmPlacement { window, bounds, visible, redraw, behind, frame, copy } = placement?;
            let slot = self.pm_slot(window).ok_or(ENOENT)?;
            let bounds = planned_icons[slot].unwrap_or(bounds);
            let old = self.pm_window(window).ok_or(ENOENT)?;
            let [_, _, width, height] = bounds;
            let preserve = old.visible && visible && redraw && !self.pm_output_locked(window)
                && matches!(frame, PmFramePlacement::Unchanged) && old.bounds[2..] != bounds[2..];
            let damage = copy.filter(|_| preserve).and_then(|copy| {
                copy_pixels(window, old.bounds[3], [width, height], copy, self.pm_damage[slot].rectangles())
            });
            self.position_pm(window, bounds, visible, redraw, behind)?;
            if let Some(damage) = damage { self.pm_damage[slot] = damage; }
            self.apply_pm_frame_placement(window, frame)?;
            if let Some(position) = planned_icons[slot] { self.store_pm_icon_position(slot, position)?; }
            if visible && redraw && !matches!(frame, PmFramePlacement::Unchanged) && bounds[2] > 0 && bounds[3] > 0 {
                self.invalidate_pm_placement(window, [0, 0, bounds[2], bounds[3]]);
            }
        }
        Ok(())
    }

    fn apply_pm_frame_placement(&mut self, hwnd: u32, frame: PmFramePlacement) -> Result<(), u32> {
        let style = match frame {
            PmFramePlacement::Unchanged => return Ok(()),
            PmFramePlacement::Maximize(restore) | PmFramePlacement::Minimize(restore) => {
                let slot = self.pm_slot(hwnd).ok_or(ENOENT)?;
                let (data, offset) = self.pm_data_range(slot, RESTORE_POSITION, 4)?;
                data.write(offset, restore.map(i16::to_le_bytes).as_flattened());
                if matches!(frame, PmFramePlacement::Minimize(_)) { PM_MINIMIZED } else { PM_MAXIMIZED }
            }
            PmFramePlacement::Restore => 0,
        };
        let window = self.pm_window_mut(hwnd).ok_or(ENOENT)?;
        window.iconified = style == PM_MINIMIZED;
        window.style = (window.style & !(PM_MAXIMIZED | PM_MINIMIZED)) | style;
        Ok(())
    }

    pub(crate) fn position_pm(
        &mut self, hwnd: u32, bounds: [i32; 4], visible: bool, redraw: bool, behind: u32,
    ) -> Result<(), u32> {
        let Some(old) = self.pm_window(hwnd).copied() else { return Err(ENOENT); };
        if behind != 0 {
            let mut siblings = [(0, 0); MAX_WINDOWS];
            let mut len = 0;
            for (slot, window) in self.windows.iter().enumerate() {
                if let Some(window) = window.filter(|window| window.pm.is_some_and(|pm| pm.parent == old.parent)
                    && (window.id | PM_HWND) != hwnd)
                {
                    siblings[len] = (window.sibling_order, slot);
                    len += 1;
                }
            }
            siblings[..len].sort_unstable();
            let insert = match behind {
                3 => 0,
                4 => len,
                other => siblings[..len].iter().position(|&(_, slot)| {
                    (self.windows[slot].unwrap().id | PM_HWND) == other
                }).ok_or(EINVAL)? + 1,
            };
            for (rank, &(_, slot)) in siblings[..len].iter().enumerate() {
                self.windows[slot].as_mut().unwrap().sibling_order =
                    (rank + usize::from(rank >= insert)) as u32;
            }
            let id = hwnd & !PM_HWND;
            self.windows.iter_mut().flatten().find(|window| window.id == id).unwrap().sibling_order = insert as u32;
        }
        let window = self.pm_window_mut(hwnd).unwrap();
        window.bounds = bounds;
        window.visible = visible;
        window.positioned = true;
        window.style = (window.style & !PM_VISIBLE) | if visible { PM_VISIBLE } else { 0 };
        let [_, _, width, height] = bounds;
        let resized = (old.bounds[2], old.bounds[3]) != (width, height);
        let moved_root_window = matches!(old.parent, 1 | 2) && old.bounds != bounds;
        let client = [0, 0, width, height];
        let slot = self.pm_slot(hwnd).unwrap();
        self.pm_damage[slot].clip(client);
        if visible && redraw && (resized || moved_root_window || !old.visible || behind != 0) {
            if let Some(bounds) = pm_clip(client, client) {
                self.invalidate_pm_placement(hwnd, bounds);
            }
        }
        if redraw {
            self.pm_invalidate_exposure(hwnd, old, *self.pm_window(hwnd).unwrap());
        }
        Ok(())
    }

    fn invalidate_pm_placement(&mut self, hwnd: u32, rect: [i32; 4]) {
        if self.invalidate_pm_window(hwnd, rect).is_ok() { return; }
        if let Some(slot) = self.pm_slot(hwnd) {
            // A committed placement can still repaint conservatively when region storage is exhausted.
            let damage = &mut self.pm_damage[slot];
            *damage = PmDamage::Rectangle(damage.bounds().map_or(rect, |old| pm_union(old, rect)));
        }
    }

    fn invalidate_pm_window(&mut self, hwnd: u32, rect: [i32; 4]) -> Result<(), u32> {
        let slot = self.pm_slot(hwnd).ok_or(ENOENT)?;
        let was_clean = self.pm_damage[slot].rectangles().is_empty();
        self.pm_damage[slot].add(rect)?;
        if was_clean {
            self.pm_paint_generation = self.pm_paint_generation.saturating_add(1);
            self.windows[slot].as_mut().unwrap().pm.as_mut().unwrap().paint_generation = self.pm_paint_generation;
        }
        Ok(())
    }

    pub(crate) fn invalidate_pm(&mut self, hwnd: u32, bounds: Option<[i32; 4]>, children: bool) -> Result<(), u32> {
        if hwnd == 2 { return Ok(()); }
        let [_, _, width, height] = self.pm_window(hwnd).ok_or(ENOENT)?.bounds;
        self.invalidate_pm_client(hwnd, bounds, children, [width, height])
    }

    pub(crate) fn invalidate_pm_desktop_rect(
        &mut self, bounds: Option<[i32; 4]>, children: bool, desktop: [i32; 2],
    ) -> Result<(), u32> {
        self.invalidate_pm_client(1, bounds, children, desktop)
    }

    fn invalidate_pm_client(
        &mut self, hwnd: u32, bounds: Option<[i32; 4]>, children: bool, [width, height]: [i32; 2],
    ) -> Result<(), u32> {
        let client = [0, 0, width, height];
        let Some(rect) = pm_clip(bounds.unwrap_or(client), client) else { return Ok(()); };
        if hwnd == 1 { self.pm_desktop_damage.add(rect)?; }
        else { self.invalidate_pm_window(hwnd, rect)?; }
        if children && self.pm_visible(hwnd) {
            let [left, bottom, right, top] = rect.map(i64::from);
            for slot in 0..self.windows.len() {
                let Some(window) = self.windows[slot].as_ref() else { continue; };
                let Some(child) = window.pm else { continue; };
                let target = window.id | PM_HWND;
                if target == hwnd { continue; }
                let Some(placement) = self.pm_geometry(target, hwnd) else { continue; };
                let [cl, cb, cr, ct] = placement.clip;
                let clipped = [left.max(cl), bottom.max(cb), right.min(cr), top.min(ct)];
                if clipped[0] < clipped[2] && clipped[1] < clipped[3] {
                    let [x, top_y] = placement.top_left;
                    let y = top_y - i64::from(child.bounds[3]);
                    let [l, b, r, t] = clipped;
                    self.invalidate_pm_window(target, [(l - x) as i32, (b - y) as i32, (r - x) as i32, (t - y) as i32])?;
                }
            }
        }
        Ok(())
    }

    pub(crate) fn invalidate_pm_region(
        &mut self, hwnd: u32, region: Option<&Region>, children: bool, desktop: [i32; 2],
    ) -> Result<[u32; MAX_WINDOWS], u32> {
        if hwnd == 2 { return Ok([0; MAX_WINDOWS]); }
        let [width, height] = self.pm_client_size(hwnd, desktop).ok_or(ENOENT)?;
        let client = [0, 0, i64::from(width), i64::from(height)];
        let descendants = children && self.pm_visible(hwnd);
        // Keep both raster work regions off the graphics server's stack.
        const EMPTY: [Region; 2] = [Region::EMPTY; 2];
        let mut storage = DamageBuffer::new();
        #[cfg(not(target_arch = "dcpu32"))]
        {
            storage.try_reserve_exact(EMPTY.len()).map_err(|_| crate::ENOMEM)?;
            storage.extend_from_slice(&EMPTY);
        }
        #[cfg(target_arch = "dcpu32")]
        storage.extend(&EMPTY)?;
        let [added, current] = storage.as_chunks_mut::<2>().0.first_mut().ok_or(EINVAL)?;
        let desktop_update = if hwnd == 1 {
            self.invalidation_for_window(&self.pm_desktop_damage, hwnd, region, client, [0; 2], false, added, current)?
        } else { None };
        let mut updates = [const { None }; MAX_WINDOWS];
        let mut synchronous = [0; MAX_WINDOWS];
        for (slot, (update, sync)) in updates.iter_mut().zip(&mut synchronous).enumerate() {
            let Some(window) = self.windows[slot].as_ref() else { continue; };
            let Some(pm) = window.pm else { continue; };
            let target = window.id | PM_HWND;
            let (clip, origin) = if target == hwnd {
                (client, [0; 2])
            } else if descendants {
                let Some(placement) = self.pm_geometry(target, hwnd) else { continue; };
                let [left, bottom, right, top] = placement.clip;
                let [x, y] = placement.top_left;
                ([left.max(0), bottom.max(0), right.min(client[2]), top.min(client[3])],
                 [x, y - i64::from(pm.bounds[3])])
            } else {
                continue;
            };
            let clip_children = children && pm.style & PM_CLIP_CHILDREN != 0;
            *update = self.invalidation_for_window(&self.pm_damage[slot], target, region, clip, origin, clip_children, added, current)?;
            if update.is_some() && pm.style & PM_SYNC_PAINT != 0 && self.pm_visible(target) {
                *sync = target;
            }
        }
        // Every affected window is prepared before any damage or generation is changed.
        if let Some(update) = desktop_update { self.pm_desktop_damage = update; }
        for (slot, update) in updates.into_iter().enumerate() {
            let Some(update) = update else { continue; };
            let was_clean = self.pm_damage[slot].rectangles().is_empty();
            self.pm_damage[slot] = update;
            if was_clean {
                self.pm_paint_generation = self.pm_paint_generation.saturating_add(1);
                self.windows[slot].as_mut().unwrap().pm.as_mut().unwrap().paint_generation = self.pm_paint_generation;
            }
        }
        Ok(synchronous)
    }

    #[inline(never)]
    fn invalidation_for_window(
        &self, damage: &PmDamage, target: u32, source: Option<&Region>, clip: [i64; 4], origin: [i64; 2],
        clip_children: bool, added: &mut Region, current: &mut Region,
    ) -> Result<Option<PmDamage>, u32> {
        let to_local = |part: [i64; 4]| {
            let left = part[0].max(clip[0]) - origin[0];
            let bottom = part[1].max(clip[1]) - origin[1];
            let right = part[2].min(clip[2]) - origin[0];
            let top = part[3].min(clip[3]) - origin[1];
            (left < right && bottom < top).then(|| RasterRect::new(left as i32, bottom as i32, right as i32, top as i32))
        };
        if let Some(source) = source {
            added.load_disjoint_rects(source.rectangles().iter().filter_map(|rect| {
                to_local([rect.left, rect.top, rect.right, rect.bottom].map(i64::from))
            })).map_err(|_| EINVAL)?;
        } else {
            added.set_rectangle(to_local(clip).unwrap_or_default());
        }
        if clip_children {
            for (window, _) in self.pm_children(target) {
                if let Some(placement) = self.pm_geometry(window.id | PM_HWND, target) {
                    let [l, b, r, t] = placement.clip.map(|point| {
                        point.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
                    });
                    added.exclude_rect(RasterRect::new(l, b, r, t)).map_err(|_| ENOSPC)?;
                }
            }
        }
        if added.rectangles().is_empty() { return Ok(None); }
        damage.after_invalidation(added, current).map(Some)
    }

    pub(crate) fn invalidate_pm_desktop(&mut self, visible_on: Option<[i32; 2]>) {
        for slot in 0..self.windows.len() {
            let Some(window) = self.windows[slot].as_ref() else { continue; };
            let Some(pm) = window.pm else { continue; };
            let [_, _, width, height] = pm.bounds;
            let hwnd = window.id | PM_HWND;
            let visible = visible_on.is_none_or(|[screen_width, screen_height]| {
                self.pm_surface_placement(hwnd).is_some_and(|placement| {
                    let [left, bottom, right, top] = placement.clip;
                    left.max(0) < right.min(i64::from(screen_width))
                        && bottom.max(0) < top.min(i64::from(screen_height))
                })
            });
            if width > 0 && height > 0 && visible {
                let _ = self.invalidate_pm_window(hwnd, [0, 0, width, height]);
            }
        }
    }

    pub(crate) fn validate_pm(&mut self, hwnd: u32, children: bool) -> Result<(), u32> {
        self.validate_pm_rect(hwnd, None, children)
    }

    pub(crate) fn validate_pm_rect(&mut self, hwnd: u32, bounds: Option<[i32; 4]>, children: bool) -> Result<(), u32> {
        if hwnd != 2 {
            let damage = if hwnd == 1 { &mut self.pm_desktop_damage }
                else { &mut self.pm_damage[self.pm_slot(hwnd).ok_or(ENOENT)?] };
            if let Some(rect) = bounds {
                damage.subtract(rect)?;
            } else {
                *damage = PmDamage::Empty;
            }
        }
        if children {
            let [from_x, from_y] = self.pm_origin(hwnd).ok_or(ENOENT)?;
            for slot in 0..self.windows.len() {
                let Some(window) = self.windows[slot].as_ref() else { continue; };
                let target = window.id | PM_HWND;
                if target != hwnd && self.pm_in_subtree(hwnd, target) {
                    if let Some(rect) = bounds {
                        let [to_x, to_y] = self.pm_origin(target).ok_or(ENOENT)?;
                        let offsets = [from_x - to_x, from_y - to_y];
                        let translated = core::array::from_fn(|i| {
                            (i64::from(rect[i]) + offsets[i % 2]).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
                        });
                        self.pm_damage[slot].subtract(translated)?;
                    } else {
                        self.pm_damage[slot] = PmDamage::Empty;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate_pm_region(&mut self, hwnd: u32, region: &Region, children: bool) -> Result<(), u32> {
        let [from_x, from_y] = self.pm_origin(hwnd).ok_or(ENOENT)?;
        let desktop_update = if hwnd == 1 && !self.pm_desktop_damage.rectangles().is_empty() {
            self.pm_desktop_damage.after_validation(region, [0; 2])?
        }
            else { None };
        let mut updates = [const { None }; MAX_WINDOWS];
        for (slot, update) in updates.iter_mut().enumerate() {
            let Some(window) = self.windows[slot].as_ref() else { continue; };
            let damage = &self.pm_damage[slot];
            if damage.rectangles().is_empty() { continue; }
            let target = window.id | PM_HWND;
            if target == hwnd || (children && self.pm_in_subtree(hwnd, target)) {
                let [to_x, to_y] = self.pm_origin(target).ok_or(ENOENT)?;
                *update = damage.after_validation(region, [from_x - to_x, from_y - to_y])?;
            }
        }
        for (damage, update) in self.pm_damage.iter_mut().zip(updates) {
            if let Some(update) = update { *damage = update; }
        }
        if let Some(update) = desktop_update { self.pm_desktop_damage = update; }
        Ok(())
    }

    pub(crate) fn pm_damage(&self, hwnd: u32) -> Result<Option<[i32; 4]>, u32> {
        Ok(self.pm_damage_for(hwnd)?.bounds())
    }

    fn pm_damage_for(&self, hwnd: u32) -> Result<&PmDamage, u32> {
        match hwnd {
            1 => Ok(&self.pm_desktop_damage),
            2 => Ok(&PmDamage::Empty),
            _ => self.pm_slot(hwnd).map(|slot| &self.pm_damage[slot]).ok_or(ENOENT),
        }
    }

    pub(crate) fn pm_damage_rectangles(&self, hwnd: u32) -> Result<&[[i32; 4]], u32> {
        Ok(self.pm_damage_for(hwnd)?.rectangles())
    }

    pub(crate) fn pm_damage_covers_client(&self, hwnd: u32, desktop: [i32; 2]) -> bool {
        let Some([width, height]) = self.pm_client_size(hwnd, desktop) else { return false; };
        let area = i64::from(width) * i64::from(height);
        area > 0 && self.pm_damage_rectangles(hwnd).is_ok_and(|rects| {
            rects.iter().map(|&[l, b, r, t]| {
                (i64::from(r) - i64::from(l)) * (i64::from(t) - i64::from(b))
            }).sum::<i64>() == area
        })
    }

    pub(crate) fn snapshot_pm_damage(&self, hwnd: u32) -> Result<PmDamage, u32> {
        PmDamage::from_rectangles(self.pm_damage_rectangles(hwnd)?.iter().copied())
    }

    pub(crate) fn pm_ready_for_update(&self, hwnd: u32, [width, height]: [i32; 2]) -> bool {
        let Some(window) = self.pm_window(hwnd) else { return false; };
        let rects = self.pm_damage[self.pm_slot(hwnd).unwrap()].rectangles();
        if rects.is_empty() { return false; }
        let Some(placement) = self.pm_surface_placement(hwnd) else { return false; };
        let [x, top] = placement.top_left;
        let y = top - i64::from(window.bounds[3]);
        let [left, bottom, right, top] = placement.clip;
        if !rects.iter().any(|rect| {
            let [l, b, r, t] = rect.map(i64::from);
            (l + x).max(left).max(0) < (r + x).min(right).min(i64::from(width))
                && (b + y).max(bottom).max(0) < (t + y).min(top).min(i64::from(height))
        }) {
            return false;
        }
        let mut ancestor = window.parent;
        // A dirty ancestor without WS_CLIPCHILDREN paints first.
        while let Some(parent) = self.pm_window(ancestor) {
            if parent.style & PM_CLIP_CHILDREN == 0 && self.pm_damage(ancestor).ok().flatten().is_some() {
                return false;
            }
            ancestor = parent.parent;
        }
        true
    }

    pub(crate) fn pm_has_synchronous_damage_target(&self, hwnd: u32, children: bool) -> bool {
        let eligible = |window| self.pm_window(window).is_some_and(|pm| pm.style & PM_SYNC_PAINT != 0)
            && self.pm_visible(window);
        if eligible(hwnd) { return true; }
        children && self.pm_visible(hwnd) && self.windows.iter().flatten().any(|entry| {
            let window = entry.id | PM_HWND;
            entry.pm.is_some_and(|pm| pm.style & PM_SYNC_PAINT != 0)
                && self.pm_in_subtree(hwnd, window) && eligible(window)
        })
    }

    pub(crate) fn pm_sync_paint_ready(&self, hwnd: u32, desktop: [i32; 2]) -> bool {
        self.pm_window(hwnd).is_some_and(|window| window.style & PM_SYNC_PAINT != 0)
            && self.pm_ready_for_update(hwnd, desktop)
    }

    fn pm_damaged_windows(&self, queue: u32) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.windows.iter().zip(&self.pm_damage).filter_map(move |(window, damage)| {
            let window = window.as_ref()?;
            let hwnd = window.id | PM_HWND;
            let pm = window.pm?;
            (pm.queue == queue && !damage.rectangles().is_empty() && self.pm_in_subtree(1, hwnd) && self.pm_visible(hwnd))
                .then_some((hwnd, pm.paint_generation))
        })
    }

    pub(crate) fn pm_paint(&self, queue: u32, ancestor: u32) -> Option<u32> {
        self.pm_damaged_windows(queue).find_map(|(hwnd, _)| {
            (ancestor == 0 || self.pm_in_subtree(ancestor, hwnd)).then_some(hwnd)
        })
    }

    pub(crate) fn pending_pm_paint(&self, queue: u32) -> u64 {
        self.pm_damaged_windows(queue).map(|(_, generation)| generation).max().unwrap_or_default()
    }

    pub(crate) fn pm_in_subtree(&self, ancestor: u32, mut hwnd: u32) -> bool {
        while hwnd != ancestor {
            let Some(window) = self.pm_window(hwnd) else { return false; };
            hwnd = window.parent;
        }
        self.pm_exists(ancestor)
    }

    pub(crate) fn reparent_pm_window(&mut self, hwnd: u32, parent: u32, redraw: bool) -> Result<(), u32> {
        let old = self.pm_window(hwnd).copied().ok_or(ENOENT)?;
        if !self.pm_exists(parent) || self.pm_in_subtree(hwnd, parent) { return Err(EINVAL); }
        if old.parent == parent { return Ok(()); }

        let old_coverage = if redraw { self.pm_parent_coverage(&old) } else { None };
        self.pm_window_mut(hwnd).unwrap().parent = parent;
        self.position_pm(hwnd, old.bounds, old.visible, false, 3)?;

        if let Some(coverage) = old_coverage {
            self.invalidate_pm_window(old.parent, coverage)?;
        }
        if redraw && self.pm_visible(hwnd) {
            let new = self.pm_window(hwnd).unwrap();
            let [x, y, width, height] = new.bounds;
            if let Some([l, b, r, t]) = self.pm_parent_coverage(new) {
                self.invalidate_pm_window(parent, [l, b, r, t])?;
                self.invalidate_pm_window(hwnd, [l - x, b - y, r - x, t - y])?;
            } else if parent == 1 && width > 0 && height > 0 {
                self.invalidate_pm_window(hwnd, [0, 0, width, height])?;
            }
        }
        Ok(())
    }

    pub(crate) fn register_pm_destroy(&mut self, hwnd: u32, register: bool) -> Result<(), u32> {
        if matches!(hwnd, 1 | 2) { return Ok(()); }
        let window = self.pm_window_mut(hwnd).ok_or(ENOENT)?;
        if register {
            window.destroy_registrations = window.destroy_registrations.checked_add(1).ok_or(EOVERFLOW)?;
        } else {
            window.destroy_registrations = window.destroy_registrations.saturating_sub(1);
        }
        Ok(())
    }

    pub(crate) fn pm_destroy_registered(&self, hwnd: u32) -> bool {
        self.pm_window(hwnd).is_some_and(|window| window.destroy_registrations != 0)
    }

    pub(crate) fn release_pm(&mut self, hwnd: u32) {
        if let Some(slot) = self.pm_slot(hwnd) {
            self.windows[slot] = None;
            self.pm_data[slot] = None;
            self.pm_window_dcs[slot] = None;
            for entry in &mut self.pm_window_dcs[PERSISTENT_WINDOW_DCS..] {
                if entry.is_some_and(|lease| lease.window == hwnd) { *entry = None; }
            }
            self.pm_damage[slot] = PmDamage::Empty;
            if self.pm_focus == hwnd {
                self.pm_focus = 0;
                self.pm_active = 0;
            }
            if self.pm_active == hwnd { self.pm_active = 0; }
            if self.pm_capture().is_some_and(|(_, window)| window == hwnd) {
                self.capture = None;
            }
            self.replace_lost_pm_modal();
            if self.pm_update_lock.is_some_and(|lock| lock.window == hwnd) {
                self.release_pm_update_lock();
            }
        }
    }

    pub(crate) fn expose_pm_parent(&mut self, hwnd: u32) -> Result<(), u32> {
        let window = self.pm_window(hwnd).ok_or(ENOENT)?;
        if let Some(cover) = self.pm_parent_coverage(window) {
            self.invalidate_pm_window(window.parent, cover)?;
        }
        Ok(())
    }

    pub(crate) fn pm_in_queue_scope(&self, queue: u32, mut hwnd: u32) -> bool {
        while let Some(window) = self.pm_window(hwnd) {
            if window.queue == queue { return true; }
            hwnd = window.parent;
        }
        false
    }

    pub(crate) fn pm_queue_scope(&self, queue: u32) -> [u32; MAX_WINDOWS] {
        let mut scope = [0; MAX_WINDOWS];
        for (slot, window) in scope.iter_mut().zip(self.windows.iter().flatten().filter_map(|window| {
            let hwnd = window.id | PM_HWND;
            (window.pm.is_some() && self.pm_in_queue_scope(queue, hwnd)).then_some(hwnd)
        })) {
            *slot = window;
        }
        scope
    }

    pub(crate) fn reset_pm_queue(&mut self, queue: u32) -> [u32; MAX_WINDOWS] {
        if self.pm_visibility_lock.is_some_and(|(_, owner, _)| owner == queue) {
            self.pm_visibility_lock = None;
        }
        let scope = self.pm_queue_scope(queue);
        if self.pm_update_lock.is_some_and(|lock| lock.queue == queue) {
            self.release_pm_update_lock();
        }
        if self.pm_capture().is_some_and(|(owner, _)| owner == queue) {
            self.capture = None;
        }
        for hwnd in scope.into_iter().take_while(|&hwnd| hwnd != 0) {
            self.release_pm(hwnd);
        }
        if self.pm_focus_change.is_some_and(|change| change.queue == queue) { self.pm_focus_change = None; }
        self.repair_pm_focus();
        self.replace_lost_pm_modal();
        self.reap_pm_locks(None);
        scope
    }

    pub(crate) fn publish(&mut self, id: u32) -> Result<(), u32> {
        let index = self.windows.iter().position(|window| window.is_some_and(|window| window.id == id && window.pm.is_none()))
            .ok_or(ENOENT)?;
        let process = self.windows[index].unwrap().process;
        let registration = self.process_registration(process).unwrap_or_else(|| NonZeroU32::new(id).unwrap());
        self.windows[index].as_mut().unwrap().registration = Some(registration);
        Ok(())
    }

    pub(crate) fn owns(&self, process: u32, id: u32) -> bool {
        self.windows.iter().flatten().any(|window| {
            window.id == id && window.process == process && window.is_published()
        })
    }

    pub(crate) fn set_structural_parent(
        &mut self, process: u32, id: u32, parent: (u32, u32),
    ) -> Result<(), u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        let parent = match parent {
            (0, 0) => None,
            (0, _) | (_, 0) => return Err(EINVAL),
            parent if self.owns(parent.0, parent.1) => Some(parent),
            _ => return Err(ENOENT),
        };
        let child = (process, id);
        self.check_parent_chain(child, parent)?;
        let index = self.windows.iter().position(|window| window.is_some_and(|window| window.id == id)).unwrap();
        if parent.is_some() && self.windows[index].unwrap().popup_owner.is_some() {
            return Err(EINVAL);
        }
        self.apply_structural_parent(index, parent)
    }

    fn apply_structural_parent(&mut self, index: usize, parent: Option<(u32, u32)>) -> Result<(), u32> {
        let window = self.windows[index].as_mut().unwrap();
        if parent.is_some() && window.structural_parent != parent {
            let order = self.next_sibling_order;
            self.next_sibling_order = order.checked_add(1).ok_or(EOVERFLOW)?;
            window.sibling_order = order;
        }
        window.structural_parent = parent;
        window.child_pointer_bounds = None;
        window.parent_client_changed = false;
        window.parent_lost = false;
        if parent.is_some() {
            self.remove_top_level(index);
        }
        Ok(())
    }

    fn remove_top_level(&mut self, index: usize) {
        let window = self.windows[index].as_mut().unwrap();
        if window.top_level.take().is_some() {
            window.names = None;
            window.pointer_bounds = None;
            if let Some(slot) = self.stack.iter_mut().find(|slot| **slot == Some(index)) {
                *slot = None;
            }
        }
    }

    /// Replace the role of a window relation in one registry write.
    pub(crate) fn replace_window_relation(
        &mut self, process: u32, id: u32, related: (u32, u32), structural: bool,
    ) -> Result<(), u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        let related = match related {
            (0, 0) => None,
            (0, _) | (_, 0) => return Err(EINVAL),
            related if self.owns(related.0, related.1) => Some(related),
            _ => return Err(ENOENT),
        };
        self.check_parent_chain((process, id), related)?;
        let index = self.windows.iter().position(|window| window.is_some_and(|window| window.id == id)).unwrap();
        let parent = related.filter(|_| structural);
        if self.windows[index].unwrap().structural_parent != parent {
            self.apply_structural_parent(index, parent)?;
        }
        if structural && parent.is_none() {
            self.remove_top_level(index);
        }
        let window = self.windows[index].as_mut().unwrap();
        let owner = related.filter(|_| !structural);
        if window.popup_owner != owner {
            window.popup_owner = owner;
            window.popup_owner_visibility = None;
        }
        window.parent_lost = false;
        Ok(())
    }

    fn check_parent_chain(&self, child: (u32, u32), mut parent: Option<(u32, u32)>) -> Result<(), u32> {
        for _ in 0..MAX_WINDOWS {
            let Some(current) = parent else { return Ok(()) };
            if current == child {
                return Err(EINVAL);
            }
            parent = self.parent_or_owner(current);
        }
        Err(EINVAL)
    }

    pub(crate) fn set_popup_owner(&mut self, process: u32, id: u32, owner: (u32, u32)) -> Result<(), u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        let owner = match owner {
            (0, 0) => None,
            (0, _) | (_, 0) => return Err(EINVAL),
            owner if self.owns(owner.0, owner.1) => Some(owner),
            _ => return Err(ENOENT),
        };
        self.check_parent_chain((process, id), owner)?;
        let popup = self.windows.iter_mut().flatten().find(|window| window.id == id).unwrap();
        if owner.is_some() && popup.structural_parent.is_some() {
            return Err(EINVAL);
        }
        if popup.popup_owner != owner {
            popup.popup_owner = owner;
            popup.popup_owner_visibility = None;
            popup.parent_lost = false;
        }
        Ok(())
    }

    pub(crate) fn notify_popup_owner_visibility(&mut self, process: u32, id: u32, show: bool) -> Result<(), u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        for popup in self.windows.iter_mut().flatten().filter(|popup| {
            popup.process != process && popup.popup_owner == Some((process, id))
        }) {
            popup.popup_owner_visibility = Some(show);
        }
        Ok(())
    }

    pub(crate) fn take_popup_owner_visibility(&mut self, process: u32) -> Option<SessionMessage> {
        let popup = self.windows.iter_mut().flatten().find(|popup| {
            popup.process == process && popup.popup_owner_visibility.is_some() && !popup.parent_lost
        })?;
        let (owner_process, owner) = popup.popup_owner?;
        let show = popup.popup_owner_visibility.take()?;
        Some(SessionMessage {
            process, window: popup.id,
            id: if show { USER_POPUP_OWNER_OPENED } else { USER_POPUP_OWNER_CLOSED },
            wparam: owner, lparam: owner_process as i32,
        })
    }

    pub(crate) fn raise_child(&mut self, process: u32, id: u32) -> Result<(), u32> {
        let window = self.windows.iter_mut().flatten().find(|window| {
            window.id == id && window.process == process && window.is_published()
        }).ok_or(EPERM)?;
        if window.structural_parent.is_none() {
            return Err(EINVAL);
        }
        let order = self.next_sibling_order;
        self.next_sibling_order = order.checked_add(1).ok_or(EOVERFLOW)?;
        window.sibling_order = order;
        Ok(())
    }

    /// Compare back to front within one top-level tree. Descendants stay in their branch.
    pub(crate) fn compare_branches(
        &self, (left_depth, left_id, left_process): (usize, u32, u32),
        (right_depth, right_id, right_process): (usize, u32, u32),
    ) -> Ordering {
        let mut left = (left_process, left_id);
        let mut right = (right_process, right_id);
        for _ in right_depth..left_depth {
            left = self.structural_parent(left).unwrap_or(left);
        }
        for _ in left_depth..right_depth {
            right = self.structural_parent(right).unwrap_or(right);
        }
        if left == right {
            return left_depth.cmp(&right_depth);
        }
        let order = |(process, id)| self.windows.iter().flatten()
            .find(|window| window.is_published() && (window.process, window.id) == (process, id))
            .map_or(0, |window| window.sibling_order);
        for _ in 0..left_depth.min(right_depth) {
            let left_parent = self.structural_parent(left);
            let right_parent = self.structural_parent(right);
            if left_parent == right_parent {
                return (order(left), left.1).cmp(&(order(right), right.1));
            }
            match (left_parent, right_parent) {
                (Some(a), Some(b)) => (left, right) = (a, b),
                _ => break,
            }
        }
        left_id.cmp(&right_id)
    }

    pub(crate) fn publish_bounds(&mut self, process: u32, bytes: &[u8], pointer: bool) -> Result<(), u32> {
        let (records, tail) = bytes.as_chunks::<USER_CLIENT_BOUNDS_RECORD_BYTES>();
        if records.is_empty() || records.len() > MAX_WINDOWS || !tail.is_empty() {
            return Err(EINVAL);
        }
        let decode = |record: &[u8; USER_CLIENT_BOUNDS_RECORD_BYTES]| {
            let (id, rect) = record.split_at(4);
            let id = u32::from_le_bytes(id.try_into().unwrap());
            let bounds = core::array::from_fn(|i| i32::from_le_bytes(rect[i * 4..i * 4 + 4].try_into().unwrap()));
            (id, bounds)
        };
        for (index, record) in records.iter().enumerate() {
            let (id, [left, top, right, bottom]) = decode(record);
            if !self.owns(process, id) || pointer && !self.structural_parent((process, id))
                .is_some_and(|parent| self.owns(parent.0, parent.1))
            {
                return Err(EPERM);
            }
            if left > right || top > bottom || records[..index].iter().any(|prior| prior[..4] == record[..4]) {
                return Err(EINVAL);
            }
        }
        for record in records {
            let (id, bounds) = decode(record);
            let window = self.windows.iter_mut().flatten().find(|window| window.id == id).unwrap();
            if pointer {
                window.child_pointer_bounds = (bounds[0] < bounds[2] && bounds[1] < bounds[3]).then_some(bounds);
            } else if window.client_bounds.replace(bounds) != Some(bounds) {
                for child in self.windows.iter_mut().flatten() {
                    if child.process != process && child.structural_parent == Some((process, id)) {
                        child.parent_client_changed = true;
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn take_parent_client_notice(
        &mut self, process: u32, can_read_bounds: bool,
    ) -> Result<Option<(SessionMessage, [i32; 4])>, u32> {
        let Some(index) = self.windows.iter().position(|window| window.is_some_and(|window| {
            window.process == process && window.parent_client_changed && !window.parent_lost
        })) else { return Ok(None) };
        if !can_read_bounds {
            return Err(EINVAL);
        }
        let window = self.windows[index].as_mut().unwrap();
        window.parent_client_changed = false;
        let child = window.id;
        let Some((owner, parent)) = window.structural_parent else { return Ok(None) };
        let Some(bounds) = self.windows.iter().flatten()
            .find(|window| window.process == owner && window.id == parent && window.is_published())
            .and_then(|window| window.client_bounds)
        else { return Ok(None) };
        Ok(Some((SessionMessage {
            process, window: child, id: USER_PARENT_CLIENT_CHANGED, wparam: parent, lparam: owner as i32,
        }, bounds)))
    }

    pub(crate) fn structural_parent(&self, child: (u32, u32)) -> Option<(u32, u32)> {
        self.windows.iter().flatten()
            .find(|window| window.is_published() && (window.process, window.id) == child)?
            .structural_parent
    }

    pub(crate) fn parent_or_owner(&self, child: (u32, u32)) -> Option<(u32, u32)> {
        let window = self.windows.iter().flatten()
            .find(|window| window.is_published() && (window.process, window.id) == child)?;
        window.structural_parent.or(window.popup_owner)
    }

    pub(crate) fn next_foreign_child(
        &self, parent: (u32, u32), after: u32,
    ) -> Option<(u32, u32)> {
        self.windows.iter().flatten()
            .filter(|window| window.is_published() && window.process != parent.0
                && window.id > after && window.structural_parent == Some(parent))
            .min_by_key(|window| window.id)
            .map(|window| (window.process, window.id))
    }

    pub(crate) fn next_foreign_refresh_root(&self, caller: u32, after: u32) -> Option<(u32, u32)> {
        self.windows.iter().flatten()
            .filter(|window| window.is_published() && window.process != caller && window.id > after
                && (window.top_level.is_some() || window.structural_parent
                    .is_some_and(|(owner, parent)| owner != window.process && self.owns(owner, parent))))
            .min_by_key(|window| window.id)
            .map(|window| (window.process, window.id))
    }

    pub(crate) fn is_structural_descendant(
        &self, ancestor: (u32, u32), mut child: (u32, u32),
    ) -> bool {
        if child == ancestor || !self.owns(ancestor.0, ancestor.1) {
            return false;
        }
        for _ in 0..MAX_WINDOWS {
            let Some(parent) = self.structural_parent(child) else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            child = parent;
        }
        false
    }

    fn first_published_window(&self, process: u32) -> Option<&Window> {
        self.windows.iter().flatten().find(|window| window.process == process && window.is_published())
    }

    pub(crate) fn first_published(&self, process: u32) -> Option<u32> {
        self.first_published_window(process).map(|window| window.id)
    }

    pub(crate) fn process_registration(&self, process: u32) -> Option<NonZeroU32> {
        self.first_published_window(process)?.registration
    }

    pub(crate) fn first_process(&self) -> Option<u32> {
        self.windows.iter().flatten().next().map(|window| window.process)
            .or_else(|| self.classes.iter().flatten().next().map(|&(process, _)| process))
    }

    pub(crate) fn replace_classes(&mut self, process: u32, bytes: &[u8]) -> Result<(), u32> {
        let (records, tail) = bytes.as_chunks::<USER_CLASS_RECORD_BYTES>();
        if !tail.is_empty() || records.len() > USER_CLASS_SNAPSHOT_LIMIT || records.iter().any(|entry| {
            let len = usize::from(entry[0]);
            len == 0 || len > USER_WINDOW_CLASS_BYTES || entry[1..=len].contains(&0)
        }) {
            return Err(EINVAL);
        }
        let available = |slot: &Option<(u32, [u8; USER_CLASS_RECORD_BYTES])>| {
            slot.is_none_or(|(owner, _)| owner == process)
        };
        if self.classes.iter().filter(|slot| available(slot)).count() < records.len() {
            return Err(ENOSPC);
        }
        let mut records = records.iter().copied();
        for slot in self.classes.iter_mut().filter(|slot| available(slot)) {
            *slot = records.next().map(|record| (process, record));
        }
        Ok(())
    }

    pub(crate) fn update_property_atom(&mut self, process: u32, bytes: &[u8]) -> Result<(), u32> {
        let (&[operation, a, b, c, d], name) = bytes.split_first_chunk::<5>().ok_or(EINVAL)?;
        let window = u32::from_le_bytes([a, b, c, d]);
        if operation > 1 || name.is_empty() || name.len() > u8::MAX as usize || name.contains(&0) {
            return Err(EINVAL);
        }
        if !self.owns(process, window) {
            return Err(EPERM);
        }
        let existing = self.property_atoms.iter_mut().find(|slot| {
            slot.as_ref().is_some_and(|atom| atom.window == window && same_name(atom.name(), name))
        });
        if let Some(slot) = existing {
            if operation == 0 {
                *slot = None;
            }
        } else if operation == 1 {
            let owned = self.property_atoms.iter().flatten().filter(|atom| atom.process == process).count();
            if owned >= USER_PROPERTY_ATOM_PROCESS_LIMIT {
                return Err(ENOSPC);
            }
            // Every owner carries the first spelling, so it survives the first owner's exit.
            let name = self.property_atom_name(name).unwrap_or(name);
            let mut atom = PropertyAtom { process, window, len: name.len() as u8, name: [0; u8::MAX as usize] };
            atom.name[..name.len()].copy_from_slice(name);
            let slot = self.property_atoms.iter_mut().find(|slot| slot.is_none()).ok_or(ENOSPC)?;
            *slot = Some(atom);
        }
        Ok(())
    }

    pub(crate) fn known_property_atom(&self, name: &[u8]) -> bool {
        self.property_atom_name(name).is_some()
    }

    pub(crate) fn property_atom_name(&self, name: &[u8]) -> Option<&[u8]> {
        self.property_atoms.iter().flatten().map(PropertyAtom::name)
            .find(|candidate| same_name(candidate, name))
    }

    pub(crate) fn known_class(&self, name: &[u8]) -> bool {
        if name.is_empty() {
            return false;
        }
        self.classes.iter().flatten().any(|(_, record)| &record[1..=usize::from(record[0])] == name)
            || self.windows.iter().flatten().any(|window| {
                window.names.as_ref().is_some_and(|labels| labels.matches(Some(name), None))
            })
    }

    pub(crate) fn system_modal(&self) -> Option<(u32, u32)> {
        self.system_modal.map(SystemModal::identity)
    }

    pub(crate) fn pm_system_modal(&self) -> Option<u32> {
        match self.system_modal {
            Some(SystemModal::Pm(_, window)) => Some(window),
            _ => None,
        }
    }

    pub(crate) fn set_pm_system_modal(&mut self, hwnd: u32) -> Result<(), u32> {
        self.system_modal = match hwnd {
            0 => None,
            1 | 2 => Some(SystemModal::Pm(dcpu32_os_abi::GRAPHICS_PID, hwnd)),
            _ => Some(SystemModal::Pm(self.pm_entry(hwnd).ok_or(ENOENT)?.0.process, hwnd)),
        };
        Ok(())
    }

    fn keep_system_modal(&self, modal: SystemModal) -> bool {
        match modal {
            SystemModal::Win32(process, window) => self.owns(process, window),
            SystemModal::Pm(_, window) => self.pm_exists(window),
        }
    }

    fn replace_lost_pm_modal(&mut self) {
        if self.pm_system_modal().is_some_and(|hwnd| !self.pm_exists(hwnd)) {
            let next = self.pm_ordered_children(1).map(|(hwnd, _)| hwnd)
                .find(|&hwnd| self.pm_visible(hwnd) && self.pm_enabled(hwnd)).unwrap_or_default();
            let _ = self.set_pm_system_modal(next);
        }
    }

    pub(crate) fn exchange_system_modal(
        &mut self,
        process: u32,
        id: u32,
        active: bool,
    ) -> Result<Option<(u32, u32)>, u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        let previous = self.system_modal;
        let target = SystemModal::Win32(process, id);
        if active {
            if previous.is_some_and(|entry| entry.identity().0 != process) {
                return Err(EBUSY);
            }
            self.system_modal = Some(target);
        } else if previous == Some(target) {
            self.system_modal = None;
        } else {
            return Ok(None);
        }
        Ok(previous.map(SystemModal::identity))
    }

    pub(crate) fn replace_system_modal(
        &mut self,
        target: Option<(u32, u32)>,
    ) -> Result<Option<(u32, u32)>, u32> {
        if target.is_some_and(|(process, id)| !self.owns(process, id)) {
            return Err(ENOENT);
        }
        let target = target.map(|(process, window)| SystemModal::Win32(process, window));
        Ok(core::mem::replace(&mut self.system_modal, target).map(SystemModal::identity))
    }

    pub(crate) fn activate_system_modal(&mut self, process: u32, id: u32) -> Result<Option<(u32, u32)>, u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        let previous = self.system_modal;
        self.system_modal = previous.map(|_| SystemModal::Win32(process, id));
        Ok(previous.map(SystemModal::identity))
    }

    pub(crate) fn enter_dialog_system_modal(
        &mut self, process: u32, id: u32,
    ) -> Result<Option<(u32, u32)>, u32> {
        let window = self.windows.iter_mut().flatten()
            .find(|window| window.is_published() && window.process == process && window.id == id)
            .ok_or(EPERM)?;
        let previous = self.system_modal;
        let target = SystemModal::Win32(process, id);
        if let Some(previous) = previous.filter(|&window| window != target) {
            window.modal_predecessor = Some(previous);
            self.system_modal = Some(target);
        }
        Ok(previous.map(SystemModal::identity))
    }

    pub(crate) fn leave_dialog_system_modal(&mut self, process: u32, id: u32) -> Result<Option<(u32, u32)>, u32> {
        let window = self.windows.iter_mut().flatten()
            .find(|window| window.is_published() && window.process == process && window.id == id)
            .ok_or(EPERM)?;
        let target = SystemModal::Win32(process, id);
        let previous = window.modal_predecessor.take().filter(|&identity| identity != target);
        if self.system_modal == Some(target) {
            self.system_modal = previous.filter(|&modal| self.keep_system_modal(modal));
        }
        self.splice_modal_predecessor(target, previous);
        Ok(self.system_modal())
    }

    fn splice_modal_predecessor(&mut self, removed: SystemModal, previous: Option<SystemModal>) {
        for window in self.windows.iter_mut().flatten() {
            if window.modal_predecessor == Some(removed) {
                window.modal_predecessor = previous.filter(|&identity| identity != SystemModal::Win32(window.process, window.id));
            }
        }
    }

    pub(crate) fn transfer_system_modal(
        &mut self,
        source: (u32, u32),
        target: Option<(u32, u32)>,
    ) -> Result<(u32, u32), u32> {
        if !self.owns(source.0, source.1) {
            return Err(EPERM);
        }
        if self.system_modal != Some(SystemModal::Win32(source.0, source.1)) {
            return Err(EAGAIN);
        }
        self.replace_system_modal(target)?;
        Ok(source)
    }

    pub(crate) fn accepts_hardware_input(&self, process: u32) -> bool {
        self.system_modal.is_none_or(|modal| matches!(modal, SystemModal::Win32(owner, _) if owner == process))
    }

    pub(crate) fn focus(&self) -> Option<(u32, u32)> {
        self.focus
    }

    pub(crate) fn update_focus(&mut self, process: u32, id: u32, focused: bool) -> Result<(), u32> {
        if focused {
            if !self.accepts_hardware_input(process) {
                return Err(EBUSY);
            }
            if !self.owns(process, id) {
                return Err(EPERM);
            }
            self.focus = Some((process, id));
        } else if self.focus == Some((process, id)) {
            self.focus = None;
        }
        Ok(())
    }

    pub(crate) fn capture(&self) -> Option<(u32, u32)> {
        match self.capture {
            Some(Capture::Win32(process, id)) => Some((process, id)),
            _ => None,
        }
    }

    pub(crate) fn pm_capture(&self) -> Option<(u32, u32)> {
        match self.capture {
            Some(Capture::Pm { queue, window, .. }) => Some((queue, window)),
            _ => None,
        }
    }

    pub(crate) fn set_pm_capture(&mut self, process: u32, queue: u32, window: u32) -> Result<bool, u32> {
        if window == 0 {
            return match self.capture {
                None => Ok(false),
                Some(Capture::Pm { queue: owner, .. }) if owner == queue => {
                    self.capture = None;
                    Ok(true)
                }
                _ => Err(EBUSY),
            };
        }

        // Thread capture produces queue messages with a NULL HWND. The object
        // window belongs to the system and has no application queue.
        if window != 2 && window != HWND_THREADCAPTURE && self.pm_queue(window) != Some(queue) {
            return Err(ENOENT);
        }
        let target = Capture::Pm { process, queue, window };
        if self.capture.is_some_and(|capture| capture != target) {
            return Err(EBUSY);
        }
        self.capture = Some(target);
        Ok(false)
    }

    pub(crate) fn update_capture(&mut self, process: u32, id: u32, captured: bool) -> Result<(), u32> {
        if captured {
            if self.pm_capture().is_some() || !self.accepts_hardware_input(process) {
                return Err(EBUSY);
            }
            if !self.owns(process, id) {
                return Err(EPERM);
            }
            self.capture = Some(Capture::Win32(process, id));
        } else if self.capture == Some(Capture::Win32(process, id)) {
            self.capture = None;
        }
        Ok(())
    }

    pub(crate) fn caret(&self) -> Option<(u32, u32)> {
        self.caret
    }

    pub(crate) fn caret_position(&self) -> [i32; 2] {
        self.caret_position
    }

    pub(crate) fn claim_caret(&mut self, process: u32, id: u32, position: [i32; 2]) -> Result<(), u32> {
        if !self.owns(process, id) {
            return Err(EPERM);
        }
        if position != self.caret_position {
            return Err(EAGAIN);
        }
        self.caret = Some((process, id));
        Ok(())
    }

    pub(crate) fn move_caret(&mut self, process: u32, id: u32, position: [i32; 2]) -> Result<(), u32> {
        if self.caret != Some((process, id)) {
            return Err(EPERM);
        }
        self.caret_position = position;
        Ok(())
    }

    pub(crate) fn release_caret(&mut self, process: u32, id: u32) {
        if self.caret == Some((process, id)) {
            self.caret = None;
        }
    }

    pub(crate) fn reset_caret_position(&mut self) {
        self.caret_position = [0; 2];
    }

    pub(crate) fn replace_top_level<'a>(
        &mut self, process: u32, order: impl Iterator<Item = Result<TopLevelUpdate<'a>, u32>>,
    ) -> Result<(), u32> {
        let mut next = [None; MAX_WINDOWS];
        let mut labels = [None; MAX_WINDOWS];
        let mut bounds = [None; MAX_WINDOWS];
        let mut requested = [0; MAX_WINDOWS];
        let mut requested_len = 0;
        let mut moved = [false; MAX_WINDOWS];
        for (rank, update) in order.enumerate() {
            let TopLevelUpdate { id, group, raise, labels: update_labels, pointer_bounds, tile_origin } = update?;
            let slot = self.windows.iter().position(|window| {
                window.is_some_and(|window| window.id == id && window.process == process && window.is_published())
            }).ok_or(EPERM)?;
            if self.windows[slot].is_some_and(|window| window.structural_parent.is_some()) {
                return Err(EINVAL);
            }
            if group > 3 || (tile_origin.is_some() && group != 0) || next[slot].is_some() || update_labels.is_some_and(|names| {
                names.class.len() > USER_WINDOW_CLASS_BYTES || names.caption.len() > USER_WINDOW_CAPTION_BYTES
                    || names.raw_caption.len() != names.caption.len()
                    || names.class.contains(&0) || names.caption.contains(&0) || names.raw_caption.contains(&0)
            }) {
                return Err(EINVAL);
            }
            if pointer_bounds.is_some_and(|[left, top, right, bottom]| left >= right || top >= bottom) {
                return Err(EINVAL);
            }
            next[slot] = Some(TopLevelOrder { group, rank: rank as u32, tile_origin });
            labels[slot] = update_labels;
            bounds[slot] = pointer_bounds;
            requested[rank] = slot;
            requested_len += 1;
            moved[slot] = raise || self.windows[slot].unwrap().top_level.is_none_or(|old| old.group != group);
        }
        self.stack = self.merge_top_level(process, &requested[..requested_len], &next, &moved);
        for (((slot, order), labels), pointer_bounds) in self.windows.iter_mut().zip(next).zip(labels).zip(bounds) {
            if let Some(window) = slot.as_mut().filter(|window| window.process == process) {
                window.top_level = order;
                window.names = labels.map(WindowNames::from_labels);
                window.pointer_bounds = pointer_bounds;
            }
        }
        Ok(())
    }

    fn merge_top_level(
        &self, process: u32, requested: &[usize], next: &[Option<TopLevelOrder>; MAX_WINDOWS],
        moved: &[bool; MAX_WINDOWS],
    ) -> [Option<usize>; MAX_WINDOWS] {
        let mut stack = [None; MAX_WINDOWS];
        let mut end = 0;
        for group in 0..4 {
            let mut insertion = end;
            let requested_group = requested.iter().copied()
                .filter(|&slot| next[slot].unwrap().group == group);
            let mut staying = requested_group.clone().filter(|&slot| !moved[slot]);
            // Same-group survivors occupy the process's old positions. Other
            // processes retain their positions relative to each other.
            for &slot in self.stack.iter().flatten() {
                let window = self.windows[slot].unwrap();
                if window.top_level.unwrap().group != group {
                    continue;
                }
                if window.process != process {
                    stack[end] = Some(slot);
                } else if !moved[slot] && next[slot].is_some() {
                    stack[end] = Some(staying.next().unwrap());
                } else {
                    continue;
                }
                end += 1;
            }
            for slot in requested_group {
                if moved[slot] {
                    stack.copy_within(insertion..end, insertion + 1);
                    stack[insertion] = Some(slot);
                    end += 1;
                    insertion += 1;
                } else {
                    let position = stack[insertion..end].iter().position(|&entry| entry == Some(slot)).unwrap();
                    insertion += position + 1;
                }
            }
        }
        stack
    }

    pub(crate) fn top_level(&self) -> impl Iterator<Item = (u32, u32, TopLevelOrder)> + '_ {
        self.stack.iter().flatten().map(|&slot| {
            let window = self.windows[slot].as_ref().unwrap();
            (window.process, window.id, window.top_level.unwrap())
        })
    }

    pub(crate) fn layout_counts(&self) -> (u32, u32) {
        let (mut tiles, mut ordinary) = (0, 0);
        for (_, _, order) in self.top_level() {
            tiles += u32::from(order.tile_origin.is_some());
            // Groups 0 (ordinary) and 1 (iconic) both belong to the desktop window list.
            ordinary += u32::from(order.group <= 1);
        }
        (tiles, ordinary)
    }

    pub(crate) fn enumerated_top_level(&self) -> impl Iterator<Item = (u32, u32, TopLevelOrder)> + '_ {
        self.enumerated_windows().map(|window| (window.process, window.id, window.top_level.unwrap()))
    }

    fn enumerated_windows(&self) -> impl Iterator<Item = &Window> {
        let mut indices = [0; MAX_WINDOWS];
        let mut count = 0;
        for (index, slot) in self.stack.iter().enumerate() {
            if slot.is_some() {
                indices[count] = index;
                count += 1;
            }
        }
        indices[..count].sort_unstable_by_key(|&index| {
            let window = self.windows[self.stack[index].unwrap()].as_ref().unwrap();
            let origin = window.top_level.unwrap().tile_origin;
            (origin.is_none(), origin, index)
        });
        indices.into_iter().take(count).map(|index| self.windows[self.stack[index].unwrap()].as_ref().unwrap())
    }

    pub(crate) fn top_level_at(&self, x: i32, y: i32) -> Option<(u32, u32)> {
        self.top_levels_at(x, y).next()
    }

    pub(crate) fn owns_foreign_child(&self, process: u32, window: u32) -> bool {
        self.structural_parent((process, window))
            .is_some_and(|(owner, id)| owner != process && self.owns(owner, id))
    }

    pub(crate) fn foreign_layer_clip(
        &self, process: u32, window: u32, bounds: [i32; 4],
        ancestor_mask_bounds: impl FnMut((u32, u32)) -> Option<[i32; 4]>,
    ) -> Option<((u32, u32), usize, [i32; 4])> {
        self.owns_foreign_child(process, window).then_some(())?;
        self.structural_layer_clip((process, window), bounds, ancestor_mask_bounds)
    }

    pub(crate) fn structural_layer_clip(
        &self, mut identity: (u32, u32), mut bounds: [i32; 4],
        mut ancestor_mask_bounds: impl FnMut((u32, u32)) -> Option<[i32; 4]>,
    ) -> Option<((u32, u32), usize, [i32; 4])> {
        if self.windows.iter().flatten().any(|window|
            (window.process, window.id) == identity && window.top_level.is_some()
        ) {
            return None;
        }
        let mut clip = |[left, top, right, bottom]: [i32; 4]| {
            bounds = [bounds[0].max(left), bounds[1].max(top), bounds[2].min(right), bounds[3].min(bottom)];
        };
        for depth in 1..MAX_WINDOWS {
            identity = self.structural_parent(identity)?;
            let ancestor = self.windows.iter().flatten().find(|ancestor| {
                ancestor.is_published() && (ancestor.process, ancestor.id) == identity
            })?;
            if let Some(client) = ancestor.client_bounds {
                clip(client);
            }
            if ancestor.top_level.is_some() {
                clip(ancestor.pointer_bounds?);
                return Some((identity, depth, bounds));
            }
            if let Some(mask) = ancestor_mask_bounds(identity) {
                clip(mask);
            }
        }
        None
    }

    pub(crate) fn foreign_pointer_candidates<'a>(
        &'a self, root: (u32, u32), x: i32, y: i32, covers: impl Fn((u32, u32)) -> bool + 'a,
    ) -> impl Iterator<Item = (usize, u32, u32)> + 'a {
        let contains = move |[left, top, right, bottom]: [i32; 4]| (left..right).contains(&x) && (top..bottom).contains(&y);
        self.windows.iter().flatten().filter_map(move |window| {
            if !window.is_published() || window.top_level.is_some() || !window.child_pointer_bounds.is_some_and(contains)
                || !window.structural_parent.is_some_and(|parent| parent.0 != window.process)
                || !self.accepts_hardware_input(window.process)
            {
                return None;
            }
            let mut identity = (window.process, window.id);
            if !covers(identity) {
                return None;
            }
            for depth in 1..MAX_WINDOWS {
                identity = self.structural_parent(identity)?;
                let ancestor = self.windows.iter().flatten().find(|ancestor| {
                    ancestor.is_published() && (ancestor.process, ancestor.id) == identity
                })?;
                if ancestor.client_bounds.is_some_and(|bounds| !contains(bounds))
                    || ancestor.structural_parent.is_some_and(|parent| parent.0 != ancestor.process)
                        && (!ancestor.child_pointer_bounds.is_some_and(contains) || !covers(identity))
                {
                    return None;
                }
                if identity == root {
                    return Some((depth, window.id, window.process));
                }
                if ancestor.top_level.is_some() {
                    return None;
                }
            }
            None
        })
    }

    pub(crate) fn child_accepts_pointer(&self, process: u32, id: u32, x: i32, y: i32) -> bool {
        self.windows.iter().flatten().any(|window| {
            window.process == process && window.id == id && window.is_published()
                && window.child_pointer_bounds.is_some_and(|[left, top, right, bottom]| {
                    (left..right).contains(&x) && (top..bottom).contains(&y)
                })
        })
    }

    pub(crate) fn pointer_slot(&self, process: u32, id: u32) -> Option<usize> {
        self.windows.iter().position(|window| window.is_some_and(|window| {
            window.process == process && window.id == id && window.is_published()
        }))
    }

    pub(crate) fn top_levels_at(&self, x: i32, y: i32) -> impl Iterator<Item = (u32, u32)> + '_ {
        // Icons overlay the tiled area and ordinary popups. Popup menus use capture.
        [1, 2, 0].into_iter().flat_map(move |group| {
            self.stack.iter().flatten().map(move |&slot| self.windows[slot].as_ref().unwrap())
                .filter(move |window| window.top_level.unwrap().group == group
                    && window.pointer_bounds.is_some_and(|[left, top, right, bottom]| {
                        (left..right).contains(&x) && (top..bottom).contains(&y)
                    }))
                .map(|window| (window.process, window.id))
        })
    }

    pub(crate) fn published_process(&self, id: u32) -> Option<u32> {
        self.windows.iter().flatten().find(|window| window.id == id && window.is_published())
            .map(|window| window.process)
    }

    pub(crate) fn find_top_level(&self, class: Option<&[u8]>, caption: Option<&[u8]>) -> Option<(u32, u32)> {
        self.enumerated_windows().find(|window| {
            (class.is_none() && caption.is_none()) || window.names.as_ref().is_some_and(|names| {
                names.matches(class, caption)
            })
        }).map(|window| (window.process, window.id))
    }

    pub(crate) fn named_top_level<'a>(&'a self, class: Option<&'a [u8]>) -> impl Iterator<Item = u32> + 'a {
        self.enumerated_windows()
            .filter(move |window| window.names.as_ref().is_some_and(|names| names.matches(class, None)))
            .map(|window| window.id)
    }

    pub(crate) fn candidate(&self, id: u32) -> Option<WindowCandidate<'_>> {
        let window = self.windows.iter().flatten().find(|window| window.id == id)?;
        let names = window.names.as_ref()?;
        Some(WindowCandidate {
            process: window.process,
            caption: (!names.custom_text).then(|| &names.raw_caption[..usize::from(names.caption_len)]),
        })
    }

    pub(crate) fn cancel_reservation(&mut self, id: u32) {
        if let Some(slot) = self.windows.iter_mut().find(|slot| {
            slot.is_some_and(|window| window.id == id && window.pm.is_none() && !window.is_published())
        }) {
            *slot = None;
        }
    }

    pub(crate) fn remove(
        &mut self, process: u32, id: u32, modal_predecessor: Option<(u32, u32)>,
    ) -> Result<bool, u32> {
        let Some(slot) = self.windows.iter().position(|slot| slot.is_some_and(|window| window.id == id)) else {
            return Ok(false);
        };
        if !self.windows[slot].is_some_and(|window| window.process == process && window.is_published()) {
            return Err(EPERM);
        }
        let removed = self.windows[slot].take().unwrap();
        for atom in &mut self.property_atoms {
            if atom.as_ref().is_some_and(|atom| atom.window == id) {
                *atom = None;
            }
        }
        for child in self.windows.iter_mut().flatten() {
            if child.process != process
                && child.structural_parent.or(child.popup_owner) == Some((process, id))
            {
                child.parent_lost = true;
                child.parent_client_changed = false;
                child.popup_owner_visibility = None;
            }
        }
        let previous = removed.modal_predecessor.filter(|&modal| self.keep_system_modal(modal));
        let target = SystemModal::Win32(process, id);
        self.splice_modal_predecessor(target, previous);
        if self.system_modal == Some(target) {
            self.system_modal = previous.or_else(|| modal_predecessor
                .filter(|&(owner, window)| self.owns(owner, window))
                .map(|(owner, window)| SystemModal::Win32(owner, window)));
        }
        if self.focus == Some((process, id)) {
            self.focus = None;
        }
        if self.capture == Some(Capture::Win32(process, id)) {
            self.capture = None;
        }
        if self.caret == Some((process, id)) {
            self.caret = None;
        }
        if let Some(position) = self.stack.iter_mut().find(|entry| **entry == Some(slot)) {
            *position = None;
        }
        Ok(true)
    }

    pub(crate) fn prepare_dialog_recovery(
        &mut self, caller: u32, token: u32, target: SessionMessage, focus: u32, active: bool,
    ) -> Result<(), u32> {
        if focus != 0 && !self.owns(target.process, focus) {
            return Err(ENOENT);
        }
        let window = self.windows.iter_mut().flatten()
            .find(|window| window.is_published() && window.process == target.process && window.id == target.window)
            .ok_or(ENOENT)?;
        if window.dialog_recovery.is_some() {
            return Err(EBUSY);
        }
        window.dialog_recovery = Some(DialogRecovery { caller: Some(caller), pending_reply: Some(token), focus, active });
        Ok(())
    }

    pub(crate) fn finish_dialog_recovery(&mut self, caller: u32, target: SessionMessage, token: Option<u32>) {
        if let Some(window) = self.windows.iter_mut().flatten().find(|window|
            window.process == target.process && window.id == target.window)
        {
            if window.dialog_recovery.is_some_and(|state| state.caller == Some(caller) && token.is_none_or(|token| state.pending_reply == Some(token))) {
                window.dialog_recovery = None;
            }
        }
    }

    pub(crate) fn resolve_dialog_suspend(
        &mut self, caller: u32, token: u32, target: SessionMessage, delivered: bool,
    ) {
        let recovery = self.windows.iter_mut().flatten()
            .find(|window| window.process == target.process && window.id == target.window)
            .and_then(|window| window.dialog_recovery.as_mut());
        if let Some(state) = recovery.filter(|state| state.caller == Some(caller) && state.pending_reply == Some(token)) {
            if delivered {
                state.pending_reply = None;
            } else {
                state.caller = None;
            }
        }
    }

    pub(crate) fn take_orphan_notice(&mut self, process: u32) -> Option<SessionMessage> {
        let window = self.windows.iter_mut().flatten()
            .find(|window| window.process == process && window.parent_lost)?;
        window.parent_lost = false;
        Some(SessionMessage { process, window: window.id, id: USER_DESTROY_ORPHANED_CHILD, wparam: 0, lparam: 0 })
    }

    pub(crate) fn lifecycle_notice_ready(&self, process: u32) -> bool {
        self.windows.iter().flatten().any(|window| window.process == process
            && (window.parent_lost || window.parent_client_changed
                || window.popup_owner_visibility.is_some()
                || window.dialog_recovery.is_some_and(|state| state.caller.is_none())))
    }

    pub(crate) fn take_dialog_recovery(&mut self, process: u32) -> Option<SessionMessage> {
        let window = self.windows.iter_mut().flatten().find(|window|
            window.process == process && window.dialog_recovery.is_some_and(|state| state.caller.is_none()))?;
        let state = window.dialog_recovery.take()?;
        Some(SessionMessage {
            process, window: window.id, id: USER_RECOVER_DIALOG_OWNER,
            wparam: state.focus, lparam: i32::from(state.active),
        })
    }

    fn modal_after_process_reset(
        &self, mut current: Option<SystemModal>, process: u32,
    ) -> Option<SystemModal> {
        for _ in 0..MAX_WINDOWS {
            let modal = current?;
            let (owner, id) = modal.identity();
            if owner != process {
                return current.filter(|&modal| self.keep_system_modal(modal));
            }
            if matches!(modal, SystemModal::Pm(..)) { return None; }
            let window = self.windows.iter().flatten()
                .find(|window| window.is_published() && window.process == owner && window.id == id)?;
            current = window.modal_predecessor;
        }
        None
    }

    pub(crate) fn reset_process(&mut self, process: u32) {
        for entry in &mut self.pm_window_dcs {
            if entry.is_some_and(|lease| lease.process == process) { *entry = None; }
        }
        if self.pm_visibility_lock.is_some_and(|(owner, _, _)| owner == process) {
            self.pm_visibility_lock = None;
        }
        for entry in &mut self.pm_enumerations {
            if entry.as_ref().is_some_and(|enumeration| enumeration.process == process) {
                *entry = None;
            }
        }
        for entry in &mut self.classes {
            if entry.is_some_and(|(owner, _)| owner == process) {
                *entry = None;
            }
        }
        if self.system_modal.is_some_and(|modal| matches!(modal, SystemModal::Win32(owner, _) if owner == process)) {
            self.system_modal = self.modal_after_process_reset(self.system_modal, process);
        }
        if self.focus.is_some_and(|(owner, _)| owner == process) {
            self.focus = None;
        }
        if self.capture.is_some_and(|capture| capture.process() == process) {
            self.capture = None;
        }
        if self.caret.is_some_and(|(owner, _)| owner == process) {
            self.caret = None;
        }
        for index in 0..self.windows.len() {
            let Some(window) = self.windows[index] else { continue };
            if window.process != process && window.structural_parent.or(window.popup_owner).is_some_and(|(owner, id)| {
                owner == process && self.owns(owner, id)
            }) {
                let child = self.windows[index].as_mut().unwrap();
                child.parent_lost = true;
                child.parent_client_changed = false;
                child.popup_owner_visibility = None;
            }
            if window.process != process && window.modal_predecessor.is_some_and(|modal| modal.identity().0 == process) {
                let previous = self.modal_after_process_reset(window.modal_predecessor, process);
                self.windows[index].as_mut().unwrap().modal_predecessor =
                    previous.filter(|&identity| identity != SystemModal::Win32(window.process, window.id));
            }
        }
        for atom in &mut self.property_atoms {
            if atom.as_ref().is_some_and(|atom| atom.process == process) {
                *atom = None;
            }
        }
        for (index, slot) in self.windows.iter_mut().enumerate() {
            if slot.is_some_and(|window| window.process == process) {
                *slot = None;
                self.pm_data[index] = None;
                self.pm_damage[index] = PmDamage::Empty;
            }
        }
        if self.pm_focus_change.is_some_and(|change| change.process == process) { self.pm_focus_change = None; }
        self.repair_pm_focus();
        self.replace_lost_pm_modal();
        self.reap_pm_locks(Some(process));
        if self.pm_update_lock.is_some_and(|lock| lock.process == process || !self.pm_exists(lock.window)) {
            self.release_pm_update_lock();
        }
        for state in self.windows.iter_mut().flatten().filter_map(|window| window.dialog_recovery.as_mut()) {
            if state.caller == Some(process) {
                state.caller = None;
            }
        }
        for entry in &mut self.stack {
            if entry.is_some_and(|slot| self.windows[slot].is_none()) {
                *entry = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_activation_follows_authorized_default_focus_processing() {
        let mut windows = SessionWindows::new();
        let frame = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
        }).unwrap();
        let client = windows.reserve_pm(10, 20, frame, 0x8008).unwrap();
        let sibling = windows.reserve_pm(10, 20, frame, 0x8010).unwrap();
        let other = windows.reserve_pm(11, 21, 1, 0).unwrap();
        assert_eq!(windows.pm_activation_target(frame), Ok(client));
        assert_eq!(windows.pm_activation_target(other), Err(ENOENT));
        assert_eq!(windows.begin_pm_focus(10, 20, sibling), Ok(0));
        assert_eq!(windows.apply_pm_frame_focus(20, frame, true, 0), Err(EPERM));
        assert_eq!(windows.commit_pm_focus(20, sibling), Ok(()));
        assert_eq!(windows.pm_active_window(), 0);
        assert_eq!(windows.apply_pm_frame_focus(21, frame, true, 0), Err(EPERM));
        assert_eq!(windows.apply_pm_frame_focus(20, frame, true, 0), Ok([sibling, 3]));
        assert_eq!(windows.pm_active_window(), frame);
        assert_eq!(windows.query_pm_data(frame, 24, 4), Ok(sibling));
        assert_eq!(windows.end_pm_focus(20), Ok(()));

        assert_eq!(windows.begin_pm_focus(11, 21, other), Ok(sibling));
        assert_eq!(windows.apply_pm_frame_focus(20, frame, false, 0), Ok([sibling, 1]));
        assert_eq!(windows.pm_active_window(), 0);
        assert_eq!(windows.commit_pm_focus(21, other), Ok(()));
        assert_eq!(windows.end_pm_focus(21), Ok(()));
        assert_eq!(windows.pm_activation_target(client), Ok(sibling));
        windows.release_pm(sibling);
        assert_eq!(windows.pm_activation_target(frame), Ok(client));
    }

    #[test]
    fn focus_flags_can_retain_the_active_frame_without_retaining_focus() {
        let mut windows = SessionWindows::new();
        let (first, second) = (
            windows.reserve_pm_configured(10, 20, PmWindowSpec {
                parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
            }).unwrap(),
            windows.reserve_pm_configured(11, 21, PmWindowSpec {
                parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
            }).unwrap(),
        );
        assert_eq!(windows.begin_pm_focus(10, 20, first), Ok(0));
        assert_eq!(windows.commit_pm_focus(20, first), Ok(()));
        assert_eq!(windows.apply_pm_frame_focus(20, first, true, 0), Ok([first, 3]));
        assert_eq!(windows.end_pm_focus(20), Ok(()));

        assert_eq!(windows.begin_pm_focus_with_flags(11, 21, second, 0x4c), Ok(first));
        assert_eq!(windows.apply_pm_frame_focus(20, first, false, 0), Ok([first, 0x4c0000]));
        assert_eq!(windows.commit_pm_focus(21, second), Ok(()));
        assert_eq!(windows.apply_pm_frame_focus(21, second, true, 0), Ok([second, 0x4c0000]));
        assert_eq!(windows.pm_focus(), second);
        assert_eq!(windows.pm_active_window(), first);
        assert_eq!(windows.query_pm_data(second, 24, 4), Ok(second));
        assert_eq!(windows.end_pm_focus(21), Ok(()));
    }

    #[test]
    fn pm_activation_keeps_owned_windows_above_the_frame_and_replaces_active_frames() {
        let mut windows = SessionWindows::new();
        let owner = windows.reserve_pm_configured(40, 100, PmWindowSpec {
            parent: 1, class: b"#1", ..PmWindowSpec::default()
        }).unwrap();
        let popup = windows.reserve_pm_configured(40, 100, PmWindowSpec {
            parent: 1, class: b"#1", owner, ..PmWindowSpec::default()
        }).unwrap();
        let hidden = windows.reserve_pm_configured(40, 100, PmWindowSpec {
            parent: 1, class: b"#1", ..PmWindowSpec::default()
        }).unwrap();
        for window in [owner, popup] {
            windows.position_pm(window, [0, 0, 40, 30], true, false, 3).unwrap();
        }
        windows.position_pm(hidden, [0, 0, 40, 30], false, false, 3).unwrap();
        assert_eq!(windows.pm_activation_behind(owner), Some(popup));
        assert_eq!(windows.pm_activation_behind(popup), Some(3));
        windows.pm_active = owner;
        windows.pm_focus = owner;
        assert_eq!(windows.pm_deactivation_target(owner), Ok(popup));
        assert_eq!(windows.pm_deactivation_target(hidden), Ok(owner));
        windows.position_pm(popup, [0, 0, 40, 30], false, false, 0).unwrap();
        assert_eq!(windows.pm_deactivation_target(owner), Ok(0));
    }

    #[test]
    fn pm_focus_is_published_between_notifications_and_cleared_on_teardown() {
        let mut windows = SessionWindows::new();
        let first = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let second = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let object = windows.reserve_pm(10, 20, 2, 0).unwrap();
        assert_eq!(windows.begin_pm_focus(10, 20, object), Err(ENOENT));
        assert_eq!(windows.begin_pm_focus(10, 20, first), Ok(0));
        assert_eq!(windows.pm_focus(), 0);
        assert_eq!(windows.commit_pm_focus(21, first), Err(EPERM));
        assert_eq!(windows.commit_pm_focus(20, first), Ok(()));
        assert_eq!(windows.pm_focus(), first);
        assert_eq!(windows.begin_pm_focus(11, 21, second), Err(EBUSY));
        assert_eq!(windows.end_pm_focus(20), Ok(()));
        assert_eq!(windows.begin_pm_focus(11, 21, second), Ok(first));
        assert_eq!(windows.pm_focus(), first);
        windows.reset_pm_queue(21);
        assert_eq!(windows.pm_focus(), first);
        assert_eq!(windows.begin_pm_focus(10, 20, 0), Ok(first));
        assert_eq!(windows.commit_pm_focus(20, 0), Ok(()));
        assert_eq!(windows.end_pm_focus(20), Ok(()));
        assert_eq!(windows.begin_pm_focus(10, 20, first), Ok(0));
        assert_eq!(windows.commit_pm_focus(20, first), Ok(()));
        windows.release_pm(first);
        assert_eq!(windows.pm_focus(), 0);
        windows.reset_process(10);
        assert_eq!(windows.begin_pm_focus(11, 22, 0), Ok(0));
    }

    #[test]
    fn pending_pm_paint_changes_generation_when_a_window_becomes_dirty_again() {
        let mut windows = SessionWindows::new();
        let first = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let second = windows.reserve_pm(10, 20, 1, 0).unwrap();
        windows.position_pm(first, [0, 0, 20, 20], true, true, 0).unwrap();
        let initial = windows.pending_pm_paint(20);
        assert!(initial > 0);
        windows.invalidate_pm(first, None, false).unwrap();
        assert_eq!(windows.pending_pm_paint(20), initial);
        windows.position_pm(second, [20, 0, 20, 20], true, true, 0).unwrap();
        let next = windows.pending_pm_paint(20);
        assert!(next > initial);
        windows.validate_pm(second, false).unwrap();
        assert_eq!(windows.pending_pm_paint(20), initial);
        windows.validate_pm(first, false).unwrap();
        assert_eq!(windows.pending_pm_paint(20), 0);
        windows.invalidate_pm(first, None, false).unwrap();
        assert!(windows.pending_pm_paint(20) > next);
    }

    #[test]
    fn pm_validate_rectangle_preserves_disjoint_damage_and_translates_to_children() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        windows.position_pm(parent, [5, 6, 100, 40], true, false, 0).unwrap();
        windows.position_pm(child, [20, 10, 40, 20], true, false, 0).unwrap();
        windows.invalidate_pm(parent, None, true).unwrap();
        let first = windows.pending_pm_paint(20);

        assert_eq!(windows.validate_pm_rect(parent, Some([30, 0, 50, 40]), true), Ok(()));
        let parent_slot = windows.pm_slot(parent).unwrap();
        let child_slot = windows.pm_slot(child).unwrap();
        assert_eq!(windows.pm_damage[parent_slot].rectangles(), &[[0, 0, 30, 40], [50, 0, 100, 40]]);
        assert_eq!(windows.pm_damage[child_slot].rectangles(), &[[0, 0, 10, 20], [30, 0, 40, 20]]);
        assert_eq!(windows.pm_damage(parent), Ok(Some([0, 0, 100, 40])));
        assert_eq!(windows.pending_pm_paint(20), first);

        windows.invalidate_pm(parent, Some([40, 0, 45, 40]), false).unwrap();
        windows.position_pm(parent, [5, 6, 45, 40], true, false, 0).unwrap();
        assert_eq!(windows.pm_damage[parent_slot].rectangles(), &[[0, 0, 30, 40], [40, 0, 45, 40]]);
        windows.validate_pm(parent, true).unwrap();
        assert_eq!(windows.pending_pm_paint(20), 0);
    }

    #[test]
    fn pm_invalidate_region_targets_only_intersecting_children_and_keeps_old_parent_damage() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let sibling = windows.reserve_pm(10, 20, parent, 13).unwrap();
        for (hwnd, bounds) in [(parent, [20, 30, 100, 100]), (child, [5, 6, 15, 15]), (sibling, [30, 30, 20, 20])] {
            windows.position_pm(hwnd, bounds, true, false, 0).unwrap();
        }
        windows.pm_window_mut(parent).unwrap().style |= PM_CLIP_CHILDREN;
        windows.pm_window_mut(child).unwrap().style |= PM_SYNC_PAINT;
        let local = Region::from_disjoint_rects([
            RasterRect::new(5, 6, 20, 21), RasterRect::new(75, 75, 90, 90),
        ].into_iter()).unwrap();
        let desktop = [720, 350];
        let no_children = windows.invalidate_pm_region(parent, Some(&local), false, desktop).unwrap();
        assert!(no_children.into_iter().all(|hwnd| hwnd == 0));
        assert_eq!(windows.pm_damage(child), Ok(None));
        let original_parent = windows.pm_damage_rectangles(parent).unwrap().to_vec();
        assert_eq!(original_parent, [[5, 6, 20, 21], [75, 75, 90, 90]]);
        let targets = windows.invalidate_pm_region(parent, Some(&local), true, desktop).unwrap();
        assert!(targets.into_iter().filter(|&hwnd| hwnd != 0).eq([child]));
        assert_eq!(windows.pm_damage_rectangles(parent).unwrap(), original_parent);
        assert_eq!(windows.pm_damage(child), Ok(Some([0, 0, 15, 15])));
        assert_eq!(windows.pm_damage(sibling), Ok(None));

        windows.validate_pm(parent, true).unwrap();
        let targets = windows.invalidate_pm_region(parent, Some(&local), true, desktop).unwrap();
        assert!(targets.into_iter().filter(|&hwnd| hwnd != 0).eq([child]));
        assert_eq!(windows.pm_damage_rectangles(parent).unwrap(), [[75, 75, 90, 90]]);
        let screen = Region::rectangle(RasterRect::new(25, 36, 40, 51));
        windows.validate_pm(parent, true).unwrap();
        assert!(windows.invalidate_pm_region(1, Some(&screen), false, desktop).unwrap().into_iter().all(|hwnd| hwnd == 0));
        assert_eq!(windows.pm_damage(child), Ok(None));
        assert!(windows.invalidate_pm_region(1, Some(&screen), true, desktop).unwrap().into_iter().filter(|&hwnd| hwnd != 0).eq([child]));
    }

    #[test]
    fn pm_validate_region_changes_only_the_selected_window_and_intersecting_descendants() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let sibling = windows.reserve_pm(10, 20, parent, 13).unwrap();
        for (hwnd, bounds) in [(parent, [20, 30, 100, 100]), (child, [5, 6, 15, 15]), (sibling, [30, 30, 20, 20])] {
            windows.position_pm(hwnd, bounds, true, false, 0).unwrap();
        }
        windows.invalidate_pm(parent, None, true).unwrap();
        let local = Region::from_disjoint_rects([
            RasterRect::new(5, 6, 20, 21), RasterRect::new(40, 70, 60, 90),
        ].into_iter()).unwrap();
        windows.validate_pm_region(parent, &local, false).unwrap();
        assert_eq!(windows.pm_damage(child), Ok(Some([0, 0, 15, 15])));
        windows.validate_pm_region(parent, &local, true).unwrap();
        assert_eq!(windows.pm_damage(child), Ok(None));
        assert_eq!(windows.pm_damage(sibling), Ok(Some([0, 0, 20, 20])));
        assert!(windows.pm_damage_rectangles(parent).unwrap().len() > 2);

        windows.invalidate_pm(child, None, false).unwrap();
        let desk = Region::rectangle(RasterRect::new(25, 36, 40, 51));
        windows.validate_pm_region(1, &desk, false).unwrap();
        assert_eq!(windows.pm_damage(child), Ok(Some([0, 0, 15, 15])));
        windows.validate_pm_region(1, &desk, true).unwrap();
        assert_eq!(windows.pm_damage(child), Ok(None));
    }

    #[test]
    fn pm_output_lock_preserves_window_visibility_and_repaints_on_release() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let outsider = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let hidden = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let offscreen = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let screen = [720, 348];
        for (hwnd, x, visible) in [
            (parent, 0, true), (child, 0, true), (outsider, -4, true),
            (hidden, 0, false), (offscreen, screen[0], true),
        ] {
            windows.position_pm(hwnd, [x, 0, 40, 30], visible, false, 0).unwrap();
        }
        assert_eq!(windows.lock_pm_update(10, 20, parent, screen), Ok(()));
        assert!(windows.pm_visible(child));
        assert!(windows.pm_output_locked(parent));
        assert!(windows.pm_output_locked(child));
        assert!(!windows.pm_output_locked(outsider));
        assert_eq!(windows.lock_pm_update(10, 20, outsider, screen), Ok(()));
        assert!(!windows.pm_output_locked(outsider));
        assert_eq!(windows.lock_pm_update(11, 21, outsider, screen), Err(crate::EAGAIN));
        windows.invalidate_pm(child, None, false).unwrap();
        assert_eq!(windows.pm_paint(20, child), Some(child));
        windows.validate_pm(child, false).unwrap();
        assert_eq!(windows.lock_pm_update(10, 20, 0, screen), Ok(()));
        assert!(!windows.pm_output_locked(child));
        assert_eq!(windows.pm_damage(child), Ok(Some([0, 0, 40, 30])));
        assert_eq!(windows.pm_damage(outsider), Ok(Some([0, 0, 40, 30])));
        assert_eq!(windows.pm_damage(hidden), Ok(None));
        assert_eq!(windows.pm_damage(offscreen), Ok(None));
        assert_eq!(windows.lock_pm_update(11, 21, parent, screen), Ok(()));
        windows.reset_pm_queue(21);
        assert!(windows.pm_update_lock_available(20));
        assert!(!windows.pm_output_locked(parent));
    }

    #[test]
    fn pm_update_toggle_changes_effective_visibility_and_repaints_restored_windows() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        for hwnd in [parent, child] { windows.position_pm(hwnd, [0, 0, 40, 30], true, true, 3).unwrap(); }
        assert_eq!(windows.enable_pm_update(parent, false), Ok(true));
        assert!(!windows.pm_visible(child));
        assert!(windows.pm_enabled(parent));
        assert_eq!(windows.pm_paint(20, parent), None);
        assert_eq!(windows.enable_pm_update(parent, true), Ok(true));
        assert!(windows.pm_visible(child));
        assert_eq!(windows.pm_damage(parent), Ok(Some([0, 0, 40, 30])));
        windows.validate_pm(parent, false).unwrap();
        assert_eq!(windows.enable_pm_update(parent, true), Ok(false));
        assert_eq!(windows.pm_damage(parent), Ok(None));
        assert_eq!(windows.enable_pm_update(1, false), Ok(true));
        assert!(!windows.pm_visible(parent));
        assert!(windows.pm_surface_placement(parent).is_none());
        assert_eq!(windows.enable_pm_update(1, true), Ok(true));
        assert!(windows.pm_visible(parent));
        assert!(!windows.pm_visible(2));
        assert_eq!(windows.enable_pm_update(2, true), Ok(true));
        let object = windows.reserve_pm(10, 21, 2, 0).unwrap();
        windows.position_pm(object, [0, 0, 40, 30], true, true, 3).unwrap();
        assert!(windows.pm_visible(object));
        assert_eq!(windows.pm_paint(21, object), None);
    }

    #[test]
    fn pm_enabled_reports_own_style_without_mutating_descendants() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        assert_eq!(windows.set_pm_enabled(0, false), Err(ENOENT));
        assert_eq!(windows.set_pm_enabled(parent, false), Ok(true));
        assert_eq!(windows.set_pm_enabled(parent, false), Ok(false));
        assert!(!windows.pm_enabled(parent));
        assert!(windows.pm_enabled(child));
        assert_eq!(windows.query_pm_data(parent, -2, 4), Ok(PM_DISABLED));
        assert_eq!(windows.set_pm_enabled(child, false), Ok(true));
        assert_eq!(windows.set_pm_enabled(parent, true), Ok(true));
        assert!(windows.pm_enabled(parent));
        assert!(!windows.pm_enabled(child));
        assert_eq!(windows.set_pm_data(10, child, -2, 4, 0), Ok(()));
        assert!(windows.pm_enabled(child));
        assert_eq!(windows.set_pm_enabled(1, false), Ok(false));
        assert!(!windows.pm_enabled(1));
        assert!(windows.pm_enabled(2));
        assert!(windows.pm_enabled(child));
    }

    #[test]
    fn pm_window_classes_and_owner_relationships_are_bound_to_live_handles() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let owner = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let nested_owner = windows.reserve_pm(10, 20, owner, 14).unwrap();
        let other_queue = windows.reserve_pm(10, 21, 1, 15).unwrap();
        let owned = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent, owner, class: b"ProbeWindow", ..PmWindowSpec::default()
        }).unwrap();
        assert_eq!(windows.pm_class_name(owned), Some(&b"ProbeWindow"[..]));
        assert_eq!(windows.pm_class_name(1), Some(&b"#32766"[..]));
        assert_eq!(windows.pm_class_name(2), Some(&b"#32766"[..]));
        assert_eq!(windows.query_pm_window(owned, 4), Some(owner));
        assert_eq!(windows.set_pm_owner(9, owned, nested_owner), Err(EPERM));
        assert_eq!(windows.set_pm_owner(10, owned, other_queue), Err(EPERM));
        assert_eq!(windows.set_pm_owner(10, owned, nested_owner), Ok(()));
        assert_eq!(windows.query_pm_window(owned, 4), Some(nested_owner));
        assert_eq!(windows.query_pm_window(owned, 8), Some(owner));
        windows.release_pm(nested_owner);
        assert_eq!(windows.query_pm_window(owned, 4), Some(nested_owner));
        assert_eq!(windows.query_pm_window(owned, 8), None);
        assert_eq!(windows.set_pm_owner(10, owned, 0), Ok(()));
        assert_eq!(windows.query_pm_window(owned, 4), None);
        windows.release_pm(owned);
        assert_eq!(windows.pm_class_name(owned), None);
    }

    #[test]
    fn pm_main_window_order_walks_normalized_owners_and_wraps() {
        let mut windows = SessionWindows::new();
        let mut frame = |owner| {
            let hwnd = windows.reserve_pm_configured(10, 20, PmWindowSpec {
                parent: 1, owner, class: b"#1", ..PmWindowSpec::default()
            }).unwrap();
            windows.position_pm(hwnd, [0, 0, 40, 30], true, true, 3).unwrap();
            hwnd
        };
        let first = frame(0);
        let second = frame(0);
        let child = frame(second);
        let third = frame(0);
        assert_eq!(windows.query_pm_window(1, 6), Some(third));
        assert_eq!(windows.query_pm_window(1, 7), None);
        assert_eq!(windows.query_pm_window(third, 6), Some(second));
        assert_eq!(windows.query_pm_window(second, 6), Some(child));
        assert_eq!(windows.query_pm_window(child, 6), Some(first));
        assert_eq!(windows.query_pm_window(first, 6), Some(third));
        assert_eq!(windows.query_pm_window(third, 7), Some(first));
        assert_eq!(windows.query_pm_window(child, 7), Some(second));
        windows.position_pm(second, [0, 0, 40, 30], false, false, 0).unwrap();
        assert_eq!(windows.query_pm_window(third, 6), Some(child));
        windows.set_pm_enabled(child, false).unwrap();
        assert_eq!(windows.query_pm_window(third, 6), Some(first));
        windows.set_pm_owner(10, child, child).unwrap();
        assert_eq!(windows.query_pm_window(child, 6), None);
        assert_eq!(windows.query_pm_window(third, 6), Some(first));
    }

    #[test]
    fn pm_window_data_is_bounded_shared_by_width_and_released_with_window() {
        let mut windows = SessionWindows::new();
        let data = SharedRam::allocate(8).unwrap();
        let hwnd = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, child_id: 12, data: Some(data), ..PmWindowSpec::default()
        }).unwrap();
        assert_eq!(windows.query_pm_data(hwnd, 0, 4), Ok(0));
        assert_eq!(windows.set_pm_data(9, hwnd, 1, 2, 0x1234), Err(EPERM));
        assert_eq!(windows.set_pm_data(10, hwnd, 1, 2, 0x1234), Ok(()));
        assert_eq!(windows.query_pm_data(hwnd, 0, 4), Ok(0x0012_3400));
        assert_eq!(windows.set_pm_data(10, hwnd, 4, 4, 0x7654_3210), Ok(()));
        assert_eq!(windows.set_pm_data(10, hwnd, 7, 2, 0xffff), Err(EINVAL));
        assert_eq!(windows.query_pm_data(hwnd, 4, 4), Ok(0x7654_3210));
        assert_eq!(windows.query_pm_data(hwnd, 5, 4), Err(EINVAL));
        assert_eq!(windows.set_pm_data(10, hwnd, -1, 2, 42), Ok(()));
        assert_eq!(windows.pm_window_from_id(1, 12), None);
        assert_eq!(windows.pm_window_from_id(1, 42), Some(hwnd));
        windows.release_pm(hwnd);
        assert!(windows.pm_data.iter().all(Option::is_none));
        assert_eq!(windows.query_pm_data(hwnd, 0, 4), Err(ENOENT));
    }

    #[test]
    fn pm_icon_slots_reserve_under_the_same_parent_and_release_on_destroy() {
        let mut windows = SessionWindows::new();
        let frame = |windows: &mut SessionWindows, process| windows.reserve_pm_configured(process, process, PmWindowSpec {
            parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
        }).unwrap();
        let first = frame(&mut windows, 10);
        let second = frame(&mut windows, 20);
        let screen = [45, 50];
        let icon = [32, 32];
        assert_eq!(windows.reserve_pm_icon_position(20, first, None, screen, icon), Err(EPERM));
        assert_eq!(windows.reserve_pm_icon_position(10, first, None, screen, icon), Ok([8, 14, 32, 32]));
        assert_eq!(windows.reserve_pm_icon_position(20, second, None, screen, icon), Err(ENOSPC));
        assert_eq!(windows.query_pm_data(second, -2, 4), Ok(0));
        assert_eq!(windows.query_pm_data(second, MINIMIZED_POSITION, 4), Ok(0));
        windows.release_pm(first);
        assert_eq!(windows.reserve_pm_icon_position(20, second, None, screen, icon), Ok([8, 14, 32, 32]));

        let parent = windows.reserve_pm(10, 10, 1, 0).unwrap();
        windows.position_pm(parent, [110, 30, 47, 51], true, false, 0).unwrap();
        let nested = windows.reserve_pm_configured(10, 10, PmWindowSpec {
            parent, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
        }).unwrap();
        assert_eq!(windows.reserve_pm_icon_position(10, nested, Some([120, 45]), [640, 350], icon), Ok([106, 14, 32, 32]));
    }

    #[test]
    fn pm_batch_validates_frame_state_before_saving_restore_geometry() {
        let mut windows = SessionWindows::new();
        let frame = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
        }).unwrap();
        let maximize = PmPlacement {
            window: frame, bounds: [-4, -4, 648, 358],
            frame: PmFramePlacement::Maximize([84, 90, 160, 120]), ..PmPlacement::default()
        };
        assert_eq!(windows.position_pm_batch(20, [Ok(maximize), Ok(PmPlacement::default())].into_iter()), Err(ENOENT));
        assert_eq!(windows.query_pm_data(frame, RESTORE_POSITION, 4), Ok(0));
        assert_eq!(windows.query_pm_data(frame, -2, 4), Ok(0));
        assert_eq!(windows.position_pm_batch(20, core::iter::once(Ok(maximize))), Ok(()));
        assert_eq!(windows.query_pm_data(frame, RESTORE_POSITION, 2), Ok(84));
        assert_eq!(windows.query_pm_data(frame, RESTORE_SIZE, 2), Ok(160));
        assert_eq!(windows.query_pm_data(frame, -2, 4), Ok(PM_MAXIMIZED));
        let restore = PmPlacement { bounds: [84, 90, 160, 120], frame: PmFramePlacement::Restore, ..maximize };
        assert_eq!(windows.position_pm_batch(20, core::iter::once(Ok(restore))), Ok(()));
        assert_eq!(windows.query_pm_data(frame, -2, 4), Ok(0));
        assert_eq!(windows.pm_window(frame).unwrap().bounds, [84, 90, 160, 120]);
    }

    #[test]
    fn pm_batch_minimize_reserves_distinct_icons_and_hides_descendants() {
        let mut windows = SessionWindows::new();
        let frame = |windows: &mut SessionWindows| windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, class: b"#1", data: Some(SharedRam::allocate(74).unwrap()), ..PmWindowSpec::default()
        }).unwrap();
        let first = frame(&mut windows);
        let second = frame(&mut windows);
        let child = windows.reserve_pm(10, 20, first, 0).unwrap();
        let normal = [10, 20, 100, 80];
        windows.position_pm(first, normal, true, false, 0).unwrap();
        windows.position_pm(child, [1, 1, 70, 60], true, false, 0).unwrap();
        let placements = [first, second].map(|window| Ok(PmPlacement {
            window, bounds: normal, visible: true, frame: PmFramePlacement::Minimize([10, 20, 100, 80]),
            ..PmPlacement::default()
        }));
        assert_eq!(windows.plan_pm_icon_position(first, [640, 350], [32, 32], &[]), Ok([8, 14, 32, 32]));
        assert_eq!(windows.query_pm_data(first, -2, 4), Ok(PM_VISIBLE));
        assert_eq!(windows.position_pm_batch_with_icons(20, placements.into_iter(), [45, 50], [32, 32], PmPlacementAccess::Queue), Err(ENOSPC));
        assert_eq!(windows.pm_placement(first), Some((normal, PM_VISIBLE)));
        assert!(windows.pm_visible(child));
        assert_eq!(windows.position_pm_batch_with_icons(20, placements.into_iter(), [640, 350], [32, 32], PmPlacementAccess::Queue), Ok(()));
        assert_eq!(windows.pm_placement(first), Some(([8, 14, 32, 32], PM_VISIBLE | PM_MINIMIZED)));
        assert_eq!(windows.pm_placement(second), Some(([57, 14, 32, 32], PM_VISIBLE | PM_MINIMIZED)));
        assert!(windows.pm_surface_placement(first).is_some());
        assert!(!windows.pm_visible(child));
        assert!(windows.pm_surface_placement(child).is_none());
        let restore = PmPlacement { window: first, bounds: normal, visible: true, frame: PmFramePlacement::Restore,
            ..PmPlacement::default() };
        assert_eq!(windows.position_pm_batch(20, core::iter::once(Ok(restore))), Ok(()));
        assert!(windows.pm_visible(child));
        assert!(windows.pm_surface_placement(child).is_some());
    }

    #[test]
    fn pm_position_batch_validates_the_entire_batch_before_changing_geometry() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let first = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let second = windows.reserve_pm(10, 20, parent, 13).unwrap();
        let nested = windows.reserve_pm(10, 20, second, 14).unwrap();
        let mut batch = [
            PmPlacement { window: first, bounds: [20, 30, 40, 50], behind: 3, ..PmPlacement::default() },
            PmPlacement { window: nested, bounds: [1, 2, 3, 4], ..PmPlacement::default() },
        ];
        assert_eq!(windows.position_pm_batch(20, batch.iter().copied().map(Ok)), Err(EINVAL));
        assert_eq!(windows.pm_window(first).unwrap().bounds, [0; 4]);
        batch[1].window = second;
        batch[1].behind = second;
        assert_eq!(windows.position_pm_batch(20, batch.iter().copied().map(Ok)), Err(EINVAL));
        assert_eq!(windows.pm_window(first).unwrap().bounds, [0; 4]);
        batch[1].behind = first;
        assert_eq!(windows.position_pm_batch(21, batch.iter().copied().map(Ok)), Err(EPERM));
        assert_eq!(windows.position_pm_batch(20, batch.iter().copied().map(Ok)), Ok(()));
        assert_eq!(windows.pm_window(first).unwrap().bounds, batch[0].bounds);
        assert_eq!(windows.pm_window(second).unwrap().bounds, batch[1].bounds);
        assert_eq!(windows.query_pm_window(parent, 2), Some(first));
    }

    #[test]
    fn pm_owned_position_batch_rejects_an_unrelated_window_without_moving_the_owner() {
        let mut windows = SessionWindows::new();
        let owner = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let owned = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, owner, ..PmWindowSpec::default()
        }).unwrap();
        let unrelated = windows.reserve_pm(10, 21, 1, 0).unwrap();
        let foreign = windows.reserve_pm(11, 22, 1, 0).unwrap();
        windows.rebind_pm_window(10, owned, 21).unwrap();
        let first = PmPlacement { window: owner, bounds: [20, 30, 40, 50], ..PmPlacement::default() };
        let second = |window| PmPlacement { window, bounds: [1, 2, 3, 4], ..PmPlacement::default() };
        for (window, scope) in [(unrelated, PmPlacementAccess::Owned), (foreign, PmPlacementAccess::Owned), (owned, PmPlacementAccess::Queue)] {
            let batch = [Ok(first), Ok(second(window))];
            assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], scope), Err(EPERM));
            assert_eq!(windows.pm_window(owner).unwrap().bounds, [0; 4]);
            assert_eq!(windows.pm_window(window).unwrap().bounds, [0; 4]);
        }
        let batch = [Ok(first), Ok(second(owned))];
        assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], PmPlacementAccess::Owned), Ok(()));
        assert_eq!(windows.pm_window(owner).unwrap().bounds, first.bounds);
        assert_eq!(windows.pm_window(owned).unwrap().bounds, second(owned).bounds);
    }

    #[test]
    fn pm_process_position_batch_validates_every_queue_and_parent_before_commit() {
        let mut windows = SessionWindows::new();
        let main = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let second_thread = windows.reserve_pm(10, 21, 1, 0).unwrap();
        let other_parent = windows.reserve_pm(10, 21, second_thread, 0).unwrap();
        let foreign = windows.reserve_pm(11, 22, 1, 0).unwrap();
        let placement = |window| Ok(PmPlacement {
            window, bounds: [20, 30, 40, 50], ..PmPlacement::default()
        });
        let access = PmPlacementAccess::Process(10);
        for (window, error) in [(foreign, EPERM), (other_parent, EINVAL)] {
            let batch = [placement(main), placement(second_thread), placement(window)];
            assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], access), Err(error));
            assert_eq!(windows.pm_window(main).unwrap().bounds, [0; 4]);
            assert_eq!(windows.pm_window(second_thread).unwrap().bounds, [0; 4]);
        }
        let batch = [placement(main), placement(second_thread)];
        assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], access), Ok(()));
        assert_eq!(windows.pm_window(main).unwrap().bounds, [20, 30, 40, 50]);
        assert_eq!(windows.pm_window(second_thread).unwrap().bounds, [20, 30, 40, 50]);
    }

    #[test]
    fn pm_child_created_below_a_foreign_queue_is_released_with_either_queue() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 21, 1, 0).unwrap();
        let foreign = windows.reserve_pm(11, 22, parent, 70).unwrap();
        assert_eq!(windows.query_pm_window(foreign, 5), Some(parent));
        assert_eq!(windows.pm_queue(foreign), Some(22));
        let child = windows.reserve_pm(10, 20, parent, 70).unwrap();
        assert_eq!(windows.query_pm_window(child, 5), Some(parent));
        assert_eq!(windows.pm_queue(child), Some(20));
        let owned = windows.reserve_pm_configured(10, 20, PmWindowSpec {
            parent: 1, owner: parent, ..PmWindowSpec::default()
        }).unwrap();
        assert_eq!(windows.query_pm_window(owned, 4), Some(parent));
        let owned_by_foreign = windows.reserve_pm_configured(11, 22, PmWindowSpec {
            parent: 1, owner: parent, ..PmWindowSpec::default()
        }).unwrap();
        assert_eq!(windows.query_pm_window(owned_by_foreign, 4), Some(parent));
        assert_eq!(windows.pm_queue(owned_by_foreign), Some(22));
        assert!(windows.reset_pm_queue(20).contains(&child));
        assert_eq!(windows.pm_queue(parent), Some(21));
        let child = windows.reserve_pm(10, 20, parent, 70).unwrap();
        let removed = windows.reset_pm_queue(21);
        assert!(removed.contains(&child) && removed.contains(&parent) && removed.contains(&foreign));
    }

    #[test]
    fn pm_session_position_batch_rejects_reparenting_before_applying_any_window() {
        let mut windows = SessionWindows::new();
        let first = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let second = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let parent = windows.reserve_pm(11, 21, 1, 0).unwrap();
        let placement = |window| Ok(PmPlacement {
            window, bounds: [20, 30, 40, 50], ..PmPlacement::default()
        });
        let access = PmPlacementAccess::Siblings { parent: 1 };
        let batch = [placement(first), placement(second)];
        windows.reparent_pm_window(second, parent, false).unwrap();
        assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], access), Err(EINVAL));
        assert_eq!(windows.pm_window(first).unwrap().bounds, [0; 4]);
        assert_eq!(windows.pm_window(second).unwrap().bounds, [0; 4]);
        windows.reparent_pm_window(second, 1, false).unwrap();
        assert_eq!(windows.position_pm_batch_with_icons(20, batch.into_iter(), [0; 2], [0; 2], access), Ok(()));
        assert_eq!(windows.pm_window(first).unwrap().bounds, [20, 30, 40, 50]);
        assert_eq!(windows.pm_window(second).unwrap().bounds, [20, 30, 40, 50]);
    }

    #[test]
    fn pm_relationships_follow_z_order_even_when_siblings_are_hidden() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let first = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let second = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let grandchild = windows.reserve_pm(10, 20, first, 14).unwrap();
        for hwnd in [parent, first, second, grandchild] {
            windows.position_pm(hwnd, [0; 4], false, false, 3).unwrap();
        }
        assert_eq!(windows.query_pm_window(parent, 2), Some(second));
        assert_eq!(windows.query_pm_window(parent, 3), Some(first));
        assert_eq!(windows.query_pm_window(second, 0), Some(first));
        assert_eq!(windows.query_pm_window(first, 1), Some(second));
        assert_eq!(windows.query_pm_window(first, 0), None);
        assert_eq!(windows.query_pm_window(grandchild, 5), Some(first));
        assert_eq!(windows.query_pm_window(parent, 5), Some(1));
        assert_eq!(windows.query_pm_window(1, 2), Some(parent));
        windows.position_pm(first, [0; 4], false, false, 3).unwrap();
        assert_eq!(windows.query_pm_window(first, 0), Some(second));
        windows.release_pm(second);
        assert_eq!(windows.query_pm_window(first, 0), None);
    }

    #[test]
    fn pm_child_snapshot_survives_reordering_and_skips_destroyed_handles() {
        let mut windows = SessionWindows::new();
        let parent = windows.reserve_pm(10, 20, 1, 0).unwrap();
        let child = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let sister = windows.reserve_pm(10, 20, parent, 12).unwrap();
        let grandchild = windows.reserve_pm(10, 20, child, 14).unwrap();
        for hwnd in [parent, child, sister, grandchild] {
            windows.position_pm(hwnd, [0; 4], false, false, 3).unwrap();
        }
        assert_eq!(windows.pm_window_from_id(parent, 12), Some(sister));
        assert_eq!(windows.pm_window_from_id(parent, 14), None);
        assert_eq!(windows.begin_pm_enumeration(15, 0), Err(ENOENT));
        let snapshot = windows.begin_pm_enumeration(15, parent).unwrap();

        let not_destroying = |_: &SessionWindows, _| false;
        assert_eq!(windows.next_pm_enumeration_window(10, snapshot, not_destroying), Ok(None));
        assert!(!windows.end_pm_enumeration(10, snapshot));
        windows.position_pm(child, [0; 4], false, false, 3).unwrap();
        assert_eq!(windows.pm_window_from_id(parent, 12), Some(child));
        let added = windows.reserve_pm(10, 20, parent, 12).unwrap();
        windows.position_pm(added, [0; 4], false, false, 3).unwrap();
        assert_eq!(windows.next_pm_enumeration_window(15, snapshot, not_destroying), Ok(Some(sister)));
        assert_eq!(windows.pm_lock_count(sister), 1);
        assert_eq!(windows.lock_pm_window(15, sister, false), Ok(()));
        windows.release_pm(grandchild);
        windows.release_pm(child);
        assert_eq!(windows.next_pm_enumeration_window(15, snapshot, not_destroying), Ok(None));
        assert_eq!(windows.next_pm_enumeration_window(15, snapshot, not_destroying), Ok(Some(sister)));
        assert!(windows.end_pm_enumeration(15, snapshot));
        assert_eq!(windows.pm_lock_count(sister), 1);
        assert!(!windows.end_pm_enumeration(15, snapshot));

        let fresh = windows.begin_pm_enumeration(15, parent).unwrap();
        assert_ne!(fresh, snapshot);
        assert_eq!(windows.next_pm_enumeration_window(15, fresh, not_destroying), Ok(Some(added)));
        windows.reset_process(15);
        assert_eq!(windows.next_pm_enumeration_window(15, fresh, not_destroying), Ok(None));
        assert_eq!(windows.pm_lock_count(sister), 0);
        assert_eq!(windows.pm_lock_count(added), 0);
        assert_eq!(windows.pm_window_from_id(parent, 12), Some(added));
    }

    #[test]
    fn closing_a_middle_dialog_keeps_the_live_modal_chain() {
        for end_middle in [0, 1, 2] {
            let mut windows = SessionWindows::new();
            let first = windows.reserve(10).unwrap();
            let middle = windows.reserve(20).unwrap();
            let last = windows.reserve(30).unwrap();
            for id in [first, middle, last] {
                windows.publish(id).unwrap();
            }
            windows.replace_system_modal(Some((10, first))).unwrap();
            assert_eq!(windows.enter_dialog_system_modal(20, middle), Ok(Some((10, first))));
            assert_eq!(windows.enter_dialog_system_modal(30, last), Ok(Some((20, middle))));
            match end_middle {
                0 => windows.reset_process(20),
                1 => { assert_eq!(windows.remove(20, middle, None), Ok(true)); }
                _ => { assert_eq!(windows.leave_dialog_system_modal(20, middle), Ok(Some((30, last)))); }
            }
            assert_eq!(windows.system_modal(), Some((30, last)));
            assert_eq!(windows.leave_dialog_system_modal(30, last), Ok(Some((10, first))));
        }
    }

    #[test]
    fn resetting_process_unwinds_nested_dialogs_to_a_live_modal_predecessor() {
        let mut windows = SessionWindows::new();
        let owner = windows.reserve(10).unwrap();
        let outer = windows.reserve(20).unwrap();
        let inner = windows.reserve(20).unwrap();
        let newer = windows.reserve(30).unwrap();
        for id in [owner, outer, inner, newer] {
            windows.publish(id).unwrap();
        }

        windows.replace_system_modal(Some((10, owner))).unwrap();
        assert_eq!(windows.enter_dialog_system_modal(20, outer), Ok(Some((10, owner))));
        assert_eq!(windows.enter_dialog_system_modal(20, inner), Ok(Some((20, outer))));
        windows.reset_process(20);
        assert_eq!(windows.system_modal(), Some((10, owner)));

        let dialog = windows.reserve(20).unwrap();
        windows.publish(dialog).unwrap();
        assert_eq!(windows.enter_dialog_system_modal(20, dialog), Ok(Some((10, owner))));
        windows.replace_system_modal(Some((30, newer))).unwrap();
        windows.reset_process(20);
        assert_eq!(windows.system_modal(), Some((30, newer)));

        let dialog = windows.reserve(20).unwrap();
        windows.publish(dialog).unwrap();
        assert_eq!(windows.enter_dialog_system_modal(20, dialog), Ok(Some((30, newer))));
        windows.reset_process(30);
        windows.reset_process(20);
        assert_eq!(windows.system_modal(), None);
    }

    #[test]
    fn removal_restores_modality_only_for_the_current_dialog_and_live_predecessor() {
        let mut windows = SessionWindows::new();
        let owner = windows.reserve(10).unwrap();
        let dialog = windows.reserve(20).unwrap();
        let newer = windows.reserve(30).unwrap();
        for id in [owner, dialog, newer] {
            windows.publish(id).unwrap();
        }
        windows.replace_system_modal(Some((20, dialog))).unwrap();
        assert_eq!(windows.remove(10, dialog, Some((10, owner))), Err(EPERM));
        assert_eq!(windows.system_modal(), Some((20, dialog)));
        assert_eq!(windows.remove(20, dialog, Some((10, owner))), Ok(true));
        assert_eq!(windows.system_modal(), Some((10, owner)));

        let dialog = windows.reserve(20).unwrap();
        windows.publish(dialog).unwrap();
        windows.replace_system_modal(Some((30, newer))).unwrap();
        assert_eq!(windows.remove(20, dialog, Some((10, owner))), Ok(true));
        assert_eq!(windows.system_modal(), Some((30, newer)));

        let dialog = windows.reserve(20).unwrap();
        windows.publish(dialog).unwrap();
        windows.replace_system_modal(Some((20, dialog))).unwrap();
        assert_eq!(windows.remove(10, owner, None), Ok(true));
        assert_eq!(windows.remove(20, dialog, Some((10, owner))), Ok(true));
        assert_eq!(windows.system_modal(), None);
    }

    #[test]
    fn property_atom_quota_is_per_process_and_releases_slots() {
        let mut windows = SessionWindows::new();
        let first = windows.reserve(10).unwrap();
        let second = windows.reserve(20).unwrap();
        windows.publish(first).unwrap();
        windows.publish(second).unwrap();
        let update = |windows: &mut SessionWindows, process, window: u32, op, name| {
            let [a, b, c, d] = window.to_le_bytes();
            windows.update_property_atom(process, &[op, a, b, c, d, name])
        };

        for name in 1..=32 {
            assert_eq!(update(&mut windows, 10, first, 1, name), Ok(()));
        }
        assert_eq!(update(&mut windows, 10, first, 1, 33), Err(ENOSPC));
        assert_eq!(update(&mut windows, 10, first, 1, 32), Ok(()));
        assert_eq!(update(&mut windows, 20, second, 1, 33), Ok(()));
        assert_eq!(update(&mut windows, 10, first, 0, 1), Ok(()));
        assert_eq!(update(&mut windows, 10, first, 1, 33), Ok(()));
        windows.reset_process(10);
        assert!(!windows.known_property_atom(&[32]));
        assert!(windows.known_property_atom(&[33]));
        assert_eq!(windows.remove(20, second, None), Ok(true));
        assert!(!windows.known_property_atom(&[33]));
    }

    #[test]
    fn tile_enumeration_preserves_pointer_stacking() {
        let mut windows = SessionWindows::new();
        let mut publish = |process, x| {
            let id = windows.reserve(process).unwrap();
            windows.publish(id).unwrap();
            windows.replace_top_level(process, [Ok(TopLevelUpdate {
                id, group: 0, raise: true, labels: Some(WindowLabels {
                    class: b"tile", caption: b"shared", raw_caption: b"Shared", custom_text: false,
                }),
                tile_origin: Some([x, 0]), pointer_bounds: Some([0, 0, 16, 16]),
            })].into_iter()).unwrap();
            id
        };
        let left = publish(10, -5);
        let right = publish(20, 10);
        assert!(windows.enumerated_top_level().map(|(_, id, _)| id).eq([left, right]));
        assert_eq!(windows.find_top_level(Some(b"tile"), Some(b"shared")), Some((10, left)));
        assert!(windows.named_top_level(Some(b"tile")).eq([left, right]));
        assert_eq!(windows.top_level_at(4, 4), Some((20, right)));
    }

    #[test]
    fn structural_parent_changes_remove_top_level_entries_and_validate_the_edge() {
        let mut windows = SessionWindows::new();
        let child = windows.reserve(10).unwrap();
        let parent = windows.reserve(20).unwrap();
        windows.publish(child).unwrap();
        windows.publish(parent).unwrap();
        let root = || Ok(TopLevelUpdate {
            id: child, group: 0, raise: false, labels: None,
            tile_origin: None, pointer_bounds: Some([0, 0, 16, 16]),
        });
        windows.replace_top_level(10, [root()].into_iter()).unwrap();
        assert_eq!(windows.top_level_at(4, 4), Some((10, child)));
        assert_eq!(windows.set_structural_parent(20, child, (20, parent)), Err(EPERM));
        assert_eq!(windows.set_structural_parent(10, child, (0, parent)), Err(EINVAL));
        assert_eq!(windows.top_level_at(4, 4), Some((10, child)));
        assert_eq!(windows.set_structural_parent(10, child, (20, parent)), Ok(()));
        assert_eq!(windows.top_level_at(4, 4), None);
        assert_eq!(windows.structural_parent((10, child)), Some((20, parent)));
        assert_eq!(windows.replace_top_level(10, [root()].into_iter()), Err(EINVAL));
        assert_eq!(windows.set_structural_parent(20, parent, (10, child)), Err(EINVAL));
        assert_eq!(windows.set_structural_parent(10, child, (0, 0)), Ok(()));
        assert_eq!(windows.structural_parent((10, child)), None);
        windows.replace_top_level(10, [root()].into_iter()).unwrap();
        assert_eq!(windows.top_level_at(4, 4), Some((10, child)));
    }

    #[test]
    fn refresh_roots_include_foreign_children_and_exclude_same_owner_descendants() {
        let mut windows = SessionWindows::new();
        let ids = [10, 20, 20, 30, 30, 40].map(|process| {
            let id = windows.reserve(process).unwrap();
            windows.publish(id).unwrap();
            id
        });
        for (process, id) in [(10, ids[0]), (20, ids[1])] {
            windows.replace_top_level(process, core::iter::once(Ok(TopLevelUpdate {
                id, group: 0, raise: false, labels: None, tile_origin: None, pointer_bounds: None,
            }))).unwrap();
        }
        windows.set_structural_parent(20, ids[2], (20, ids[1])).unwrap();
        windows.set_structural_parent(30, ids[3], (20, ids[2])).unwrap();
        windows.set_structural_parent(30, ids[4], (30, ids[3])).unwrap();
        assert_eq!(windows.next_foreign_refresh_root(10, 0), Some((20, ids[1])));
        assert_eq!(windows.next_foreign_refresh_root(10, ids[1]), Some((30, ids[3])));
        assert_eq!(windows.next_foreign_refresh_root(10, ids[3]), None);
        assert_eq!(windows.next_foreign_refresh_root(30, ids[1]), None);
        windows.reset_process(20);
        assert_eq!(windows.next_foreign_refresh_root(10, 0), None);
    }

    #[test]
    fn top_level_stack_preserves_other_processes_on_reorder_and_group_changes() {
        let mut windows = SessionWindows::new();
        let register = |windows: &mut SessionWindows, process| {
            let window = windows.reserve(process).unwrap();
            windows.publish(window).unwrap();
            window
        };
        let update = |windows: &mut SessionWindows, process, entries: &[(u32, u32, bool)]| {
            let updates = entries.iter().map(|&(id, group, raise)| {
                Ok(TopLevelUpdate { id, group, raise, labels: None, tile_origin: None, pointer_bounds: None })
            });
            windows.replace_top_level(process, updates).unwrap();
        };
        let check = |windows: &SessionWindows, expected: &[u32]| {
            assert!(windows.top_level().map(|(_, id, _)| id).eq(expected.iter().copied()));
        };
        let first = register(&mut windows, 10);
        let second = register(&mut windows, 10);
        let foreign_first = register(&mut windows, 20);
        let foreign_second = register(&mut windows, 20);
        let foreign = [(foreign_first, 0, false), (foreign_second, 0, false)];
        update(&mut windows, 10, &[(first, 0, false), (second, 0, false)]);
        update(&mut windows, 20, &foreign);
        check(&windows, &[foreign_first, foreign_second, first, second]);

        update(&mut windows, 10, &[(second, 0, true), (first, 0, false)]);
        update(&mut windows, 20, &foreign);
        check(&windows, &[second, foreign_first, foreign_second, first]);

        update(&mut windows, 10, &[(first, 0, false), (second, 0, false)]);
        check(&windows, &[first, foreign_first, foreign_second, second]);
        update(&mut windows, 10, &[(second, 1, false), (first, 1, false)]);
        check(&windows, &[foreign_first, foreign_second, second, first]);

        assert_eq!(windows.remove(20, foreign_first, None), Ok(true));
        let replacement = register(&mut windows, 20);
        check(&windows, &[foreign_second, second, first]);
        update(&mut windows, 20, &[(replacement, 0, false), (foreign_second, 0, false)]);
        check(&windows, &[replacement, foreign_second, second, first]);
        windows.reset_process(20);
        check(&windows, &[second, first]);
    }
}
