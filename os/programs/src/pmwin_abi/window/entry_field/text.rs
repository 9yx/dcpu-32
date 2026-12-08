use core::ops::Range;

use dcpu32_gpi::Gpi;
use dcpu32_win_user::{pmwin::RectL, Point};

use super::{EntryField, ES_ALIGN, ES_MARGIN};

#[cfg(feature = "fontations")]
extern crate alloc;
#[cfg(feature = "fontations")]
use alloc::vec::Vec;
#[cfg(feature = "fontations")]
use crate::opentype::SystemText;
#[cfg(feature = "fontations")]
use super::{ES_AUTOSCROLL, ES_UNREADABLE};

pub(super) struct Layout {
    cell: dcpu32_gpi::Point,
    origin: i32,
    pub(super) clip: RectL,
    first: usize,
    end: usize,
    #[cfg(feature = "fontations")]
    system: Option<Outline>,
}

#[cfg(feature = "fontations")]
struct Outline {
    font: SystemText,
    positions: Vec<(usize, i32)>,
    first_index: usize,
    ascent: i32,
    descent: i32,
}

impl Layout {
    pub(super) fn new(bounds: RectL, style: u32, first: usize, bytes: &[u8]) -> Self {
        let cell = crate::gpi_window_dc::system_font_cell();
        let side = if style & ES_MARGIN != 0 { 2 } else { 0 };
        let clip = RectL::new(side, side, bounds.right - side, bounds.top - side);
        let width = clip.right.saturating_sub(clip.left);
        let origin = |advance: i32| {
            let spare = width.saturating_sub(advance).max(0);
            side + match style & ES_ALIGN { 1 => spare / 2, 2 => spare, _ => 0 }
        };
        let first = first.min(bytes.len());
        #[cfg(feature = "fontations")]
        if let Some((system, first)) = Outline::new(bytes, first, style & ES_UNREADABLE != 0) {
            return Self {
                cell,
                origin: origin(system.positions.last().unwrap().1),
                clip,
                first,
                end: bytes.len(),
                system: Some(system),
            };
        }
        Self {
            cell, origin: origin(bytes.len() as i32 * cell.x), clip, first, end: bytes.len(),
            #[cfg(feature = "fontations")]
            system: None,
        }
    }

    pub(super) fn scroll(&self, field: &mut EntryField, style: u32) -> bool {
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            let previous = field.first;
            let index = system.index(field.cursor);
            let (byte, x) = system.positions[index];
            let width = self.clip.right - self.clip.left;
            field.first = if style & (ES_ALIGN | ES_AUTOSCROLL) != ES_AUTOSCROLL {
                0
            } else if byte < self.first {
                byte
            } else if x >= width {
                let min = x.saturating_sub(width.saturating_sub(2).max(0));
                system.positions[system.first_index..=index]
                    .iter().find(|(_, x)| *x >= min).map_or(byte, |(byte, _)| *byte)
            } else {
                self.first
            };
            return previous != field.first;
        }
        let columns = ((self.clip.right - self.clip.left).max(0) / self.cell.x).max(1) as usize;
        field.visible_first(columns, style)
    }

    pub(super) fn hit(&self, x: i32) -> usize {
        let offset = x.saturating_sub(self.origin);
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            if offset <= 0 { return self.first; }
            let stops = &system.positions[system.first_index..];
            return stops.windows(2).find(|pair| {
                let middle = pair[0].1 + (pair[1].1 - pair[0].1).saturating_add(1) / 2;
                offset < middle
            }).map_or(self.end, |pair| pair[0].0);
        }
        let index = (offset + self.cell.x / 2).div_euclid(self.cell.x).max(0) as usize;
        self.first.saturating_add(index).min(self.end)
    }

    pub(super) fn boundary(&self, byte: usize) -> usize {
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            return system.positions[system.index(byte)].0;
        }
        byte.min(self.end)
    }

    pub(super) fn previous(&self, byte: usize) -> usize {
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            let index = system.positions.partition_point(|(at, _)| *at < byte);
            return system.positions[index.saturating_sub(1)].0;
        }
        byte.min(self.end).saturating_sub(1)
    }

    pub(super) fn advance(&self, byte: usize, count: usize) -> usize {
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            let index = system.index(byte).saturating_add(count).min(system.positions.len() - 1);
            return system.positions[index].0;
        }
        byte.saturating_add(count).min(self.end)
    }

    pub(super) fn character_count(&self) -> usize {
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            return system.positions.len() - 1;
        }
        self.end
    }

    pub(super) fn caret(&self, bounds: RectL, cursor: usize, insert: bool) -> Option<(Point, Point)> {
        if cursor < self.first || self.clip.right <= self.clip.left || self.clip.top <= self.clip.bottom {
            return None;
        }
        #[cfg(feature = "fontations")]
        if let Some(system) = &self.system {
            let index = system.index(cursor);
            let x = self.origin + system.positions[index].1;
            if x >= self.clip.right { return None; }
            let baseline = system.baseline(bounds);
            let y = (baseline + system.descent).max(self.clip.bottom);
            let top = (baseline + system.ascent).min(self.clip.top);
            let width = if insert { 1 } else {
                system.positions.get(index + 1).map_or(self.cell.x, |(_, next)| *next - system.positions[index].1).max(1)
            };
            return (top > y).then(|| (Point::new(x, y), Point::new(width.min(self.clip.right - x), top - y)));
        }
        let x = self.origin + (cursor - self.first) as i32 * self.cell.x;
        if x >= self.clip.right { return None; }
        let y = ((bounds.top - self.cell.y) / 2).max(self.clip.bottom);
        let width = if insert { 1 } else { self.cell.x };
        Some((Point::new(x, y), Point::new(width, self.cell.y.min(self.clip.top - y))))
    }

    pub(super) fn paint(
        &self, ps: &mut Gpi<'_>, bounds: RectL, style: u32, bytes: &[u8],
        selection: Range<usize>, colors: (i32, i32),
    ) -> bool {
        #[cfg(feature = "fontations")]
        if let Some(system) = self.system.as_ref().filter(|_| ps.uses_device_system_text()) {
            self.paint_outline(system, ps, bounds, style, bytes, selection, colors);
            return true;
        }
        let _ = (ps, bounds, style, bytes, selection, colors);
        false
    }

    #[cfg(feature = "fontations")]
    fn paint_outline(
        &self, system: &Outline, ps: &mut Gpi<'_>, bounds: RectL, style: u32, bytes: &[u8],
        selection: Range<usize>, (ink, paper): (i32, i32),
    ) {
        use dcpu32_gpi::{font::FormattedText, Point, Rect};

        if self.clip.right <= self.origin || self.clip.top <= self.clip.bottom { return; }
        let stops = &system.positions[system.first_index..];
        let visible = stops.partition_point(|(_, x)| *x < self.clip.right - self.origin);
        let end = stops.get(visible).map_or(self.end, |(byte, _)| *byte);
        let mut mask = Vec::new();
        let shown = if style & ES_UNREADABLE != 0 {
            let count = visible.min(stops.len() - 1);
            if mask.try_reserve_exact(count).is_err() { return; }
            mask.resize(count, b'*');
            &mask
        } else {
            &bytes[self.first..end]
        };
        let clip = Rect::new(self.origin, self.clip.bottom, self.clip.right, self.clip.top);
        let line = FormattedText {
            text: shown,
            start: Point::new(self.origin, system.baseline(bounds)),
            clip,
            colors: Some((ink, paper)),
            erase: None,
            halftone: false,
            underline: None,
            strikeout: false,
        };
        if system.font.paint(ps, &line).is_err() || selection.is_empty() { return; }
        let (start, end) = (system.index(selection.start).max(system.first_index),
            system.index(selection.end).max(system.first_index));
        let selected = self.clip.intersection(RectL::new(
            self.origin + system.positions[start].1, clip.bottom,
            self.origin + system.positions[end].1, clip.top,
        ));
        if selected.right > selected.left && selected.top > selected.bottom {
            super::fill_rect(Some(ps), Some(&selected), ink);
            let _ = system.font.paint(ps, &FormattedText {
                clip: Rect::new(selected.left, selected.bottom, selected.right, selected.top),
                colors: Some((paper, ink)), ..line
            });
        }
    }
}

#[cfg(feature = "fontations")]
impl Outline {
    fn new(bytes: &[u8], first: usize, masked: bool) -> Option<(Self, usize)> {
        let font = SystemText::load()?;
        let mut positions = font.positions(bytes, masked)?;
        let first_index = positions.partition_point(|(byte, _)| *byte <= first) - 1;
        let first = positions[first_index].0;
        if first != 0 {
            // Restart the fractional pen at the first displayed character.
            for (position, (_, x)) in positions[first_index..].iter_mut().zip(font.positions(&bytes[first..], masked)?) {
                position.1 = x;
            }
        }
        let (line, _) = font.extent(b"").ok()?;
        Some((Self { font, positions, first_index, ascent: line.top, descent: line.bottom }, first))
    }

    fn index(&self, byte: usize) -> usize {
        self.positions.partition_point(|(at, _)| *at <= byte) - 1
    }

    fn baseline(&self, bounds: RectL) -> i32 {
        (bounds.top - self.ascent - self.descent).div_euclid(2)
    }
}
