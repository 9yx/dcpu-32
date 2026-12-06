use super::{range, word, KeyboardCharacterTable, KeyboardLayout, ScanTable, ScanTableKind};
use crate::pmwin::Message;

const KC_CHAR: u16 = 0x0001;
const KC_VIRTUALKEY: u16 = 0x0002;
const KC_KEYUP: u16 = 0x0040;
const KC_DEADKEY: u16 = 0x0200;
const KC_COMPOSITE: u16 = 0x0400;
const KC_INVALIDCOMP: u16 = 0x0800;
const KC_TOGGLE: u16 = 0x1000;
const KC_INVALIDCHAR: u16 = 0x2000;

#[repr(C)]
pub struct KeyComposition {
    pub glyph: u16,
    pub combined: u16,
}

#[repr(C)]
pub struct KeyboardDeadKey<'a> {
    pub glyph: u16,
    pub accent: u16,
    pub combinations: &'a [KeyComposition],
}

/// Scan state and pending composition for one stream of keyboard messages.
#[repr(C)]
pub struct KeyboardTranslation {
    keys: [u8; 256],
    pending_dead: Option<u16>,
}

impl Default for KeyboardTranslation {
    fn default() -> Self {
        Self { keys: [0; 256], pending_dead: None }
    }
}

impl KeyboardTranslation {
    pub fn translate(
        &mut self, layout: &KeyboardLayout<'_>, characters: &KeyboardCharacterTable,
        dead_keys: &[KeyboardDeadKey<'_>], message: &mut Message,
    ) -> bool {
        let scan = (message.param1 >> 24) as u8;
        let mut flags = message.param1 as u16;
        let mut virtual_key = (message.param2 >> 16) as u16;
        let mut character = message.param2 as u16;
        self.keys[usize::from(scan)] = u8::from(flags & KC_KEYUP == 0) << 7 | u8::from(flags & KC_TOGGLE != 0);

        if flags & KC_VIRTUALKEY == 0 {
            let key = self.value(layout, ScanTableKind::VirtualKey, scan);
            if key != 0 {
                virtual_key = key;
                flags |= KC_VIRTUALKEY;
            }
        }
        if flags & (KC_KEYUP | KC_CHAR) == 0 && layout.query(ScanTableKind::Glyph).is_some() {
            let glyph = self.value(layout, ScanTableKind::Glyph, scan);
            if glyph != 0 {
                let (glyph, composition) = self.compose(glyph, dead_keys);
                flags |= composition;
                character = characters.character(glyph).unwrap_or_default();
                flags |= if character == 0 { KC_INVALIDCHAR } else { KC_CHAR };
            } else if (flags & KC_VIRTUALKEY == 0 || virtual_key != 9) && self.pending_dead.take().is_some() {
                flags |= KC_INVALIDCOMP;
            }
        }

        message.param1 = (message.param1 & 0xffff_0000) | u32::from(flags);
        message.param2 = u32::from(virtual_key) << 16 | u32::from(character);
        flags & (KC_CHAR | KC_VIRTUALKEY) != 0
    }

    fn compose(&mut self, glyph: u16, dead_keys: &[KeyboardDeadKey<'_>]) -> (u16, u16) {
        if let Some(dead) = dead_keys.iter().find(|dead| dead.glyph == glyph) {
            self.pending_dead = Some(glyph);
            return (dead.accent, KC_DEADKEY);
        }
        let Some(pending) = self.pending_dead.take() else { return (glyph, 0); };
        let combined = dead_keys.iter().find(|dead| dead.glyph == pending).and_then(|dead| {
            dead.combinations.iter().find(|entry| entry.glyph == glyph)
        });
        combined.map_or((glyph, KC_INVALIDCOMP), |entry| (entry.combined, KC_COMPOSITE))
    }

    fn value(&self, layout: &KeyboardLayout<'_>, kind: ScanTableKind, scan: u8) -> u16 {
        let Some(table) = layout.query(kind) else { return 0; };
        if let Some(table) = table.view() {
            return table.forward(scan, &self.keys).unwrap_or_default();
        }
        let shifted = self.held(0x2a) || self.held(0x36);
        match kind {
            ScanTableKind::VirtualKey => system_virtual_key(scan, shifted, self.held(0x1d)),
            ScanTableKind::Glyph => {
                let caps = self.toggled(0x3a) && matches!(scan, 0x10..=0x19 | 0x1e..=0x26 | 0x2c..=0x32);
                let num = self.toggled(0x45) && matches!(scan, 0x47..=0x49 | 0x4b..=0x4d | 0x4f..=0x53);
                u16::from(system_glyph(scan, shifted ^ (caps || num)))
            }
        }
    }

    fn held(&self, scan: u8) -> bool {
        self.keys[usize::from(scan)] & 0x80 != 0
    }

    fn toggled(&self, scan: u8) -> bool {
        self.keys[usize::from(scan)] & 1 != 0
    }
}

impl<'a> ScanTable<'a> {
    pub(super) fn validate_modifiers(self) -> Option<()> {
        let (_, bits) = self.modifiers()?;
        if bits.iter().any(|bit| !(1..=8).contains(bit)) { return None; }
        let (keys, offsets) = self.locks()?;
        for index in 0..keys.len() {
            let (bit, first, held) = self.toggle_ranges(offsets, index)?;
            if !(1..=8).contains(&(bit & 0x7f)) || [first, held].into_iter().any(|ranges| {
                ranges.chunks_exact(2).any(|range| range[0] > range[1])
            }) {
                return None;
            }
        }
        Some(())
    }

    fn modifiers(self) -> Option<(&'a [u8], &'a [u8])> {
        self.modifier_records(10, 1)
    }

    fn locks(self) -> Option<(&'a [u8], &'a [u8])> {
        self.modifier_records(14, 2)
    }

    fn modifier_records(self, field: usize, width: usize) -> Option<(&'a [u8], &'a [u8])> {
        let count = usize::from(word(self.data, field)?);
        if count == 0 { return Some((&[], &[])); }
        let offset = usize::from(word(self.data, field + 2)?);
        if offset < super::HEADER_BYTES { return None; }
        let records = self.data.get(offset..offset + count * (width + 1))?;
        Some(records.split_at(count))
    }

    fn toggle_ranges(self, offsets: &[u8], index: usize) -> Option<(u8, &'a [u8], &'a [u8])> {
        let offset = usize::from(word(offsets, index * 2)?);
        if offset < super::HEADER_BYTES { return None; }
        let (fields, data) = self.data.get(offset..)?.split_first_chunk::<2>()?;
        let (normal, extra) = data.split_at_checked(usize::from(fields[1] & 0x7f) * 2)?;
        let held = if fields[1] & 0x80 == 0 {
            &[]
        } else {
            let (&count, ranges) = extra.split_first()?;
            ranges.get(..usize::from(count) * 2)?
        };
        Some((fields[0], normal, held))
    }

    fn forward(self, scan: u8, keys: &[u8; 256]) -> Option<u16> {
        let (pressed_scans, pressed_bits) = self.modifiers()?;
        let bit = |number: u8| 1u8.checked_shl(u32::from(number.checked_sub(1)?));
        let mut layer = 0;
        for (&modifier, &number) in pressed_scans.iter().zip(pressed_bits) {
            if keys[usize::from(modifier & 0x7f)] & 0x80 != 0 {
                layer |= bit(number)?;
            }
        }
        let (toggle_scans, toggle_offsets) = self.locks()?;
        let mut toggled = 0;
        for (index, &modifier) in toggle_scans.iter().enumerate() {
            let (number, normal, held) = self.toggle_ranges(toggle_offsets, index)?;
            if keys[usize::from(modifier)] & 1 == 0 { continue; }
            if in_ranges(normal, scan) {
                toggled |= bit(number & 0x7f)?;
            } else if in_ranges(held, scan) {
                if let Some(index) = pressed_scans.iter().position(|&scan| scan & 0x7f == modifier) {
                    layer |= bit(pressed_bits[index])?;
                }
            }
        }
        layer ^= toggled;
        loop {
            let value = self.layer_value(layer, scan).unwrap_or_default();
            if value != 0 || layer == 0 { return Some(value & 0x7fff); }
            layer &= layer - 1;
        }
    }

    fn layer_value(self, layer: u8, scan: u8) -> Option<u16> {
        let (count, mut rows) = self.rows(usize::from(layer))?;
        for _ in 0..count {
            let (low, high, values, rest) = range(rows)?;
            if scan < low { break; }
            if scan <= high { return word(values, usize::from(scan - low) * 2); }
            rows = rest;
        }
        Some(0)
    }
}

fn in_ranges(ranges: &[u8], scan: u8) -> bool {
    ranges.chunks_exact(2).any(|range| (range[0]..=range[1]).contains(&scan))
}

fn system_virtual_key(scan: u8, shifted: bool, controlled: bool) -> u16 {
    match scan {
        0x01 => 15,
        0x0e => 5,
        0x0f => if shifted { 7 } else { 6 },
        0x1c => if shifted { 30 } else { 8 },
        0x1d => 10,
        0x2a | 0x36 => 9,
        0x37 if shifted => 25,
        0x38 => 11,
        0x39 => 16,
        0x3a => if controlled { 0 } else { 14 },
        0x3b..=0x44 => u16::from(scan - 0x3b) + 32,
        0x45..=0x54 =>
            u16::from([29u8, 28, 20, 22, 17, 0, 21, 0, 23, 0, 19, 24, 18, 26, 27, 31][usize::from(scan - 0x45)]),
        0x57 => 42,
        0x58 => 43,
        0x5a => 30,
        0x5b => 10,
        0x5d..=0x69 =>
            u16::from([25u8, 11, 13, 20, 22, 17, 21, 23, 19, 24, 18, 26, 27][usize::from(scan - 0x5d)]),
        _ => 0,
    }
}

fn system_glyph(scan: u8, shifted: bool) -> u8 {
    match scan {
        0x02..=0x0d => (if shifted { b"!@#$%^&*()_+" } else { b"1234567890-=" })[usize::from(scan - 0x02)],
        0x10..=0x1b => (if shifted { b"QWERTYUIOP{}" } else { b"qwertyuiop[]" })[usize::from(scan - 0x10)],
        0x1e..=0x29 => (if shifted { b"ASDFGHJKL:\"~" } else { b"asdfghjkl;'\x60" })[usize::from(scan - 0x1e)],
        0x2b..=0x35 => (if shifted { b"|ZXCVBNM<>?" } else { b"\\zxcvbnm,./" })[usize::from(scan - 0x2b)],
        0x0e => 8,
        0x0f => 9,
        0x1c | 0x5a => 13,
        0x37 if !shifted => b'*',
        0x39 => b' ',
        0x47..=0x53 if shifted => b"789-456+1230."[usize::from(scan - 0x47)],
        0x4a => b'-',
        0x4e => b'+',
        0x5c => b'/',
        _ => 0,
    }
}
