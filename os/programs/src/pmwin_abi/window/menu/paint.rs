use dcpu32_gpi::{bitmap::Compression, Gpi, Point, Rect};
use dcpu32_win_user::pmwin::{Paint, RectL, Thread, HWND_DESKTOP};

use super::{edit_menu, items, owner_draw, Item, MIS_SUBMENU, MIS_TEXT, WINDOWS};
use super::super::{
    alloc::{boxed::Box, vec::Vec}, begin_paint, end_paint, query_window_rect, query_window_ulong,
    query_window_ushort, validate_rect,
};

const MS_ACTIONBAR: u32 = 1;
pub(super) const MIS_SEPARATOR: u16 = 4;
const MIA_CHECKED: u16 = 0x2000;
pub(super) const MIA_DISABLED: u16 = 0x4000;
pub(super) const MIA_HILITED: u16 = 0x8000;
const CELL: i32 = 8;
const PADDING: i32 = 4;
const MIN_HEIGHT: i32 = 12;

#[cfg(feature = "fontations")]
use crate::opentype::SystemText;

pub(in crate::pmwin_abi) fn bar_height(hwnd: u32, width: i32, height: i32) -> Option<i32> {
    WINDOWS.with_table(|table| {
        let items = items(table, hwnd)?;
        let height = measured_height(items, height.max(MIN_HEIGHT));
        let mut layout = BarRows::new(width, height);
        for item in items {
            layout.next(item);
        }
        Some(layout.height())
    }).flatten()
}

struct BarRows {
    width: i32,
    row_height: i32,
    x: i32,
    used_height: i32,
}

impl BarRows {
    fn new(width: i32, row_height: i32) -> Self {
        Self { width: width.max(1), row_height, x: 0, used_height: row_height }
    }

    fn next(&mut self, item: &Item) -> RectL {
        let width = item_width(item).min(self.width);
        if self.x != 0 && width > self.width - self.x {
            self.x = 0;
            self.used_height = self.used_height.saturating_add(self.row_height);
        }
        let item = RectL::new(self.x, -self.used_height, self.x + width, self.row_height - self.used_height);
        self.x += width;
        item
    }

    fn height(&self) -> i32 {
        self.used_height
    }
}

fn label(bytes: &[u8]) -> impl Iterator<Item = (u8, bool)> + '_ {
    let mut bytes = bytes.iter().copied();
    core::iter::from_fn(move || {
        let byte = bytes.next()?;
        Some(if byte == b'~' {
            match bytes.next() {
                Some(next) => (next, next != b'~'),
                None => (b'~', false),
            }
        } else {
            (byte, false)
        })
    })
}

pub(super) fn mnemonic(item: &Item, key: u8) -> bool {
    let title = item.text.split(|&byte| byte == b'\t').next().unwrap_or_default();
    label(title).any(|(byte, marked)| marked && byte.eq_ignore_ascii_case(&key))
}

fn text_width(text: &[u8]) -> i32 {
    #[cfg(feature = "fontations")]
    if let Some(width) = SystemText::load().and_then(|system| {
        system.extent(&plain_label(text)?).ok().map(|(bounds, _)| bounds.width())
    }) {
        return width;
    }
    i32::try_from(label(text).count()).unwrap_or(i32::MAX).saturating_mul(CELL)
}

#[cfg(feature = "fontations")]
fn plain_label(text: &[u8]) -> Option<Vec<u8>> {
    let mut plain = Vec::new();
    plain.try_reserve_exact(text.len()).ok()?;
    plain.extend(label(text).map(|(byte, _)| byte));
    Some(plain)
}

fn item_width(item: &Item) -> i32 {
    if item.info.style & MIS_SEPARATOR != 0 {
        return PADDING * 2;
    }
    let first = item.text.splitn(2, |&byte| byte == b'\t').next().unwrap_or_default();
    let content = item.owner_size.map_or(0, |size| size.x);
    let bitmap = item.bitmap.as_ref().map_or(0, |b| i32::from(b.info.width));
    text_width(first).max(content).max(bitmap).max(CELL).saturating_add(PADDING * 2)
}

fn fill(ps: &mut Gpi<'_>, rect: RectL, color: i32) {
    let _ = ps.fill_device_rectangle(Rect::new(rect.left, rect.bottom, rect.right, rect.top), color);
}

fn draw_label(ps: &mut Gpi<'_>, text: &[u8], clip: RectL, color: i32) {
    let width = clip.right.saturating_sub(clip.left);
    if text.is_empty() || width <= 0 {
        return;
    }
    let center = clip.bottom + (clip.top - clip.bottom) / 2;
    #[cfg(feature = "fontations")]
    if draw_system_label(ps, text, clip, center, color).is_some() {
        return;
    }
    let x = clip.left;
    let baseline = center - CELL / 2 + 1;
    let cells = (width / CELL) as usize;
    let mut plain = super::super::alloc::vec::Vec::new();
    if plain.try_reserve_exact(cells.min(text.len())).is_err() { return; }
    plain.extend(label(text).take(cells).map(|(byte, _)| byte));
    let _ = ps.set_attrs(2, 1, 0, &color.to_le_bytes());
    let _ = ps.char_string_at(Point::new(x, baseline), None, &plain);
    for (column, (_, mnemonic)) in label(text).take(cells).enumerate() {
        if mnemonic {
            let x = x + column as i32 * CELL;
            fill(ps, RectL::new(x, baseline, x + CELL - 1, baseline + 1), color);
        }
    }
}

#[cfg(feature = "fontations")]
fn draw_system_label(ps: &mut Gpi<'_>, text: &[u8], clip: RectL, center: i32, color: i32) -> Option<()> {
    use dcpu32_gpi::font::FormattedText;

    if !ps.uses_device_system_text() {
        return None;
    }
    let system = SystemText::load()?;
    let plain = plain_label(text)?;
    let (extent, _) = system.extent(&plain).ok()?;
    let x = clip.left;
    let baseline = center.saturating_sub(extent.top.saturating_add(extent.bottom).div_euclid(2));
    let line = FormattedText {
        text: &plain,
        start: Point::new(x, baseline),
        clip: Rect::new(clip.left, clip.bottom, clip.right, clip.top),
        colors: Some((color, -3)),
        erase: None,
        halftone: false,
        underline: None,
        strikeout: false,
    };
    // A paint can fail after modifying the raster. Leave recovery to the
    // ordinary invalidation path rather than drawing a second font over it.
    if system.paint(ps, &line).is_ok() {
        for (index, (_, marked)) in label(text).enumerate() {
            if marked {
                if let Some((from, to)) = system.mnemonic_span(&plain, index) {
                    fill(ps, RectL::new(x.saturating_add(from).max(clip.left), baseline.max(clip.bottom),
                        x.saturating_add(to).min(clip.right), baseline.saturating_add(1).min(clip.top)), color);
                }
            }
        }
    }
    Some(())
}

fn draw_item(ps: &mut Gpi<'_>, item: &Item, rect: RectL, bar: bool) {
    let center = rect.bottom + (rect.top - rect.bottom) / 2;
    if item.info.style & MIS_SEPARATOR != 0 {
        let line = if bar {
            RectL::new(rect.left + PADDING, rect.bottom + 2, rect.left + PADDING + 1, rect.top - 2)
        } else {
            RectL::new(rect.left + PADDING, center, rect.right - PADDING, center + 1)
        };
        fill(ps, line, -18);
        return;
    }
    let highlighted = item.info.attributes & MIA_HILITED != 0 && item.info.attributes & MIA_DISABLED == 0;
    if highlighted {
        fill(ps, rect, -18);
    }
    let color = if highlighted { -21 } else { -18 };
    let mut left = rect.left + PADDING;
    let right = rect.right - PADDING;
    let text_rect = |left, right| RectL::new(left, rect.bottom, right, rect.top);
    if !bar {
        if item.info.attributes & MIA_CHECKED != 0 {
            draw_label(ps, b"+", text_rect(left, left + CELL), color);
        }
        left += CELL;
        if item.info.style & MIS_SUBMENU != 0 {
            draw_label(ps, b">", text_rect(right - CELL, right), color);
        }
    }
    if let Some(bitmap) = item.bitmap.as_ref().and_then(|bmp| bmp.view()) {
        let info = bitmap.parameters();
        let width = i32::from(info.width).min((right - left - if bar { 0 } else { CELL }).max(0));
        let height = i32::from(info.height);
        let bottom = center - height / 2;
        let points = [
            Point::new(left, bottom), Point::new(left + width, bottom + height),
            Point::new(0, 0), Point::new(width, height),
        ];
        let _ = ps.wc_bit_blt(Some(&bitmap), &points, 0xcc, Compression::Ignore);
        return;
    }
    if item.info.style & MIS_TEXT == 0 {
        return;
    }
    let mut parts = item.text.splitn(2, |&byte| byte == b'\t');
    let title = parts.next().unwrap_or_default();
    let mut label_right = if bar { right } else { right - CELL };
    if !bar {
        if let Some(shortcut) = parts.next() {
            let x = label_right.saturating_sub(text_width(shortcut)).max(left);
            draw_label(ps, shortcut, text_rect(x, label_right), color);
            label_right = x - PADDING;
        }
    }
    draw_label(ps, title, text_rect(left, label_right), color);
}

pub(super) fn row_height() -> i32 {
    super::super::query_sys_value(HWND_DESKTOP, 35).max(MIN_HEIGHT)
}

pub(super) fn actionbar(thread: &Thread<'_>, hwnd: u32) -> bool {
    query_window_ulong(thread, hwnd, -2) & MS_ACTIONBAR != 0
}

pub(super) fn popup_size(items: &[Item], row_height: i32) -> Point {
    let mut width = 4 * CELL;
    for item in items {
        let shortcut = item.text.splitn(2, |&byte| byte == b'\t').nth(1).map_or(0, text_width);
        width = width.max(item_width(item).saturating_add(shortcut).saturating_add(3 * CELL));
    }
    Point::new(width, (items.len().max(1) as i32).saturating_mul(measured_height(items, row_height)))
}

fn measured_height(items: &[Item], default: i32) -> i32 {
    #[cfg(feature = "fontations")]
    let default = SystemText::load().and_then(|system| system.extent(b"").ok())
        .map_or(default, |(bounds, _)| default.max(bounds.height().saturating_add(2)));
    items.iter().fold(default, |height, item| {
        let owner = item.owner_size.map_or(0, |size| size.y);
        let bitmap = item.bitmap.as_ref().map_or(0, |b| i32::from(b.info.height) + 2);
        height.max(owner).max(bitmap)
    })
}

pub(super) fn layout<'a>(
    items: &'a [Item], bounds: RectL, bar: bool, height: i32,
) -> impl Iterator<Item = (&'a Item, RectL)> + 'a {
    let height = measured_height(items, height);
    let mut rows = BarRows::new(bounds.right, height);
    items.iter().enumerate().map(move |(index, item)| {
        let rect = if bar {
            rows.next(item)
        } else {
            let top = -(index as i32).saturating_mul(height);
            RectL::new(0, top.saturating_sub(height), bounds.right, top)
        };
        (item, RectL::new(rect.left, rect.bottom.saturating_add(bounds.top),
            rect.right, rect.top.saturating_add(bounds.top)))
    }).take_while(move |(_, rect)| rect.top > bounds.bottom)
}

pub(super) fn paint(thread: &mut Thread<'_>, hwnd: u32) -> usize {
    let Some(_callback) = owner_draw::Callback::acquire(hwnd) else { return 0; };
    let mut bounds = RectL::EMPTY;
    if query_window_rect(thread, hwnd, Some(&mut bounds)) == 0 {
        return 0;
    }
    let bar = actionbar(thread, hwnd);
    let height = row_height();
    let mut slot = Box::write(Box::new_uninit(), dcpu32_gpi::device::CachedWindowPs::default());
    let mut paint = Paint::cached(&mut slot);
    if begin_paint(thread, hwnd, &mut paint, None) == 0 {
        validate_rect(thread, hwnd, None, 0);
        return 0;
    }
    if let Some(ps) = paint.try_presentation_space() {
        fill(ps, bounds, -21);
        let mut custom = Vec::new();
        WINDOWS.with_table(|table| {
            for (item, rect) in layout(items(table, hwnd).unwrap_or_default(), bounds, bar, height) {
                if item.info.style & owner_draw::MIS_OWNERDRAW != 0 && custom.try_reserve(1).is_ok() {
                    custom.push((item.info, item.painted_attributes.unwrap_or(item.info.attributes), rect));
                } else {
                    draw_item(ps, item, rect, bar);
                }
            }
        });
        if !custom.is_empty() {
            let owner = owner_draw::owner(thread, hwnd);
            let id = query_window_ushort(thread, hwnd, -1);
            for (info, old, rect) in custom {
                let clip = ps.clip();
                if rect.left >= clip.right || rect.right <= clip.left
                    || rect.bottom >= clip.top || rect.top <= clip.bottom { continue; }
                let drawn = owner.is_some_and(|owner| owner_draw::draw(thread, ps, owner, hwnd, id, info, old, rect));
                edit_menu(hwnd, |items| {
                    if let Some(item) = items.get_mut(info.position as usize).filter(|item| item.info == info) {
                        if !drawn { draw_item(ps, item, rect, bar); }
                        item.painted_attributes = Some(info.attributes);
                    }
                });
            }
        }
    }
    end_paint(thread, &mut paint);
    0
}
