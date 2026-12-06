//! OS/2 keyboard layout resources. Resources contain little-endian range
//! records. The native interface borrows the validated table bytes.

extern crate alloc;

use alloc::vec::Vec;

mod characters;
pub use characters::KeyboardCharacterTable;
mod translate;
pub use translate::{KeyComposition, KeyboardDeadKey, KeyboardTranslation};

const HEADER_BYTES: usize = 22;
const RANGE_HEADER_BYTES: usize = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScanTableKind {
    Glyph,
    VirtualKey,
}

impl ScanTableKind {
    pub fn from_selector(selector: u16) -> Option<Self> {
        match selector {
            0 => Some(Self::Glyph),
            1 => Some(Self::VirtualKey),
            _ => None,
        }
    }

    fn resource_type(self) -> u16 {
        match self {
            Self::VirtualKey => 12,
            Self::Glyph => 13,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct ScanTable<'a> {
    kind: ScanTableKind,
    data: &'a [u8],
    layer_offsets: &'a [u8],
}

impl<'a> ScanTable<'a> {
    fn from_resource(module: &'a [u8], kind: ScanTableKind, id: u16) -> Option<Self> {
        let data = dcpu32_ne_resources::os2::resource(module, kind.resource_type(), id).ok()??;
        Self::parse(data).filter(|table| table.kind == kind)
    }

    fn parse(data: &'a [u8]) -> Option<Self> {
        if data.len() < HEADER_BYTES || word(data, 0)? as usize != HEADER_BYTES
            || data.get(2..4)? != b"XG" || word(data, 4)? != 1
        {
            return None;
        }
        let kind = ScanTableKind::from_selector(word(data, 8)?)?;
        let layer_count = usize::from(word(data, 18)?);
        if !(1..=256).contains(&layer_count) { return None; }
        let offset = usize::from(word(data, 20)?);
        if offset < HEADER_BYTES { return None; }
        let layer_offsets = data.get(offset..offset + layer_count * 2)?;
        let table = Self { kind, data, layer_offsets };
        let first_row = offset + layer_offsets.len();
        for index in 0..layer_count {
            if usize::from(word(layer_offsets, index * 2)?) < first_row { return None; }
            let (count, mut rows) = table.rows(index)?;
            let mut last = None;
            for _ in 0..count {
                let (low, high, _, rest) = range(rows)?;
                if last.is_some_and(|last| low <= last) { return None; }
                last = Some(high);
                rows = rest;
            }
        }
        table.validate_modifiers()?;
        Some(table)
    }

    fn rows(self, layer: usize) -> Option<(u16, &'a [u8])> {
        let offset = usize::from(word(self.layer_offsets, layer.checked_mul(2)?)?);
        if offset < HEADER_BYTES { return None; }
        let rows = self.data.get(offset..)?;
        Some((word(rows, 0)?, rows.get(2..)?))
    }

    fn query_scan_id(self, virtual_key: u16) -> Option<u8> {
        if self.kind != ScanTableKind::VirtualKey { return None; }
        let (count, mut rows) = self.rows(0)?;
        let mut fallback = 0;
        for _ in 0..count {
            let (low, _, values, rest) = range(rows)?;
            if let Some(position) = values.chunks_exact(2)
                .position(|value| u16::from_le_bytes([value[0], value[1]]) == virtual_key)
            {
                return low.checked_add(u8::try_from(position).ok()?);
            }
            fallback = low;
            rows = rest;
        }
        Some(fallback)
    }
}

fn word(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn range(row: &[u8]) -> Option<(u8, u8, &[u8], &[u8])> {
    let &[low, high] = row.first_chunk()?;
    let count = usize::from(high.checked_sub(low)?) + 1;
    let (values, rest) = row.get(RANGE_HEADER_BYTES..)?.split_at_checked(count * 2)?;
    Some((low, high, values, rest))
}

const fn default_scan_id(virtual_key: u16) -> u8 {
    // Default PC AT virtual key layout. Missing keys retain the start
    // of the final range, as in the OS/2 4.99 reverse lookup.
    const SCANS: [u8; 44] = [
        53, 53, 53, 53, 53, 14, 15, 53, 28, 42, 29, 56, 53, 95, 58, 1, 57, 73, 81, 79, 71, 75,
        72, 77, 80, 93, 82, 83, 70, 69, 90, 84, 59, 60, 61, 62, 63, 64, 65, 66, 67, 68, 87, 88,
    ];
    if (virtual_key as usize) < SCANS.len() { SCANS[virtual_key as usize] } else { 53 }
}

/// A system or resource-supplied keyboard table owned by the application.
pub struct KeyboardScanTable {
    kind: ScanTableKind,
    bytes: Vec<u8>,
}

impl KeyboardScanTable {
    pub const fn system(kind: ScanTableKind) -> Self {
        Self { kind, bytes: Vec::new() }
    }

    pub fn from_resource(module: &[u8], kind: ScanTableKind, id: u16) -> Option<Self> {
        let table = ScanTable::from_resource(module, kind, id)?;
        if table.data.len() > u16::MAX as usize + 1 { return None; }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(table.data.len()).ok()?;
        bytes.extend_from_slice(table.data);
        Some(Self { kind, bytes })
    }

    fn view(&self) -> Option<ScanTable<'_>> {
        // The resource parser validated the immutable bytes when loading.
        let layers = usize::from(word(&self.bytes, 18)?);
        let offset = usize::from(word(&self.bytes, 20)?);
        Some(ScanTable { kind: self.kind, data: &self.bytes, layer_offsets: &self.bytes[offset..offset + 2 * layers] })
    }

    fn query_scan_id(&self, virtual_key: u16) -> u8 {
        self.view().map_or_else(|| default_scan_id(virtual_key), |table| table.query_scan_id(virtual_key).unwrap_or_default())
    }
}

static SYSTEM_GLYPHS: KeyboardScanTable = KeyboardScanTable::system(ScanTableKind::Glyph);
static SYSTEM_KEYS: KeyboardScanTable = KeyboardScanTable::system(ScanTableKind::VirtualKey);

/// Selected tables. References remain local to the caller's presentation state.
#[repr(C)]
pub struct KeyboardLayout<'a> {
    glyph: Option<&'a KeyboardScanTable>,
    virtual_keys: Option<&'a KeyboardScanTable>,
}

impl Default for KeyboardLayout<'_> {
    fn default() -> Self {
        Self { glyph: Some(&SYSTEM_GLYPHS), virtual_keys: Some(&SYSTEM_KEYS) }
    }
}

impl<'a> KeyboardLayout<'a> {
    pub fn exchange(
        &mut self, kind: ScanTableKind, table: Option<&'a KeyboardScanTable>,
    ) -> Result<Option<&'a KeyboardScanTable>, ScanTableKind> {
        if let Some(table) = table.filter(|table| table.kind != kind) { return Err(table.kind); }
        let selected = match kind {
            ScanTableKind::Glyph => &mut self.glyph,
            ScanTableKind::VirtualKey => &mut self.virtual_keys,
        };
        Ok(core::mem::replace(selected, table))
    }

    pub fn query(&self, kind: ScanTableKind) -> Option<&'a KeyboardScanTable> {
        match kind {
            ScanTableKind::Glyph => self.glyph,
            ScanTableKind::VirtualKey => self.virtual_keys,
        }
    }

    pub fn scan_id(&self, virtual_key: u16) -> u16 {
        u16::from(self.virtual_keys.map_or(0, |table| table.query_scan_id(virtual_key)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layout() -> [u8; 36] {
        let mut data = [0; 36];
        data[..6].copy_from_slice(&[22, 0, b'X', b'G', 1, 0]);
        data[8] = 1;
        data[18..24].copy_from_slice(&[1, 0, 22, 0, 24, 0]);
        data[24..].copy_from_slice(&[2, 0, 10, 11, 77, 0, 78, 0, 20, 20, 79, 0]);
        data
    }

    #[test]
    fn reverse_looks_up_each_range_and_preserves_the_original_miss() {
        let bytes = layout();
        let table = ScanTable::parse(&bytes).unwrap();
        assert_eq!(table.query_scan_id(77), Some(10));
        assert_eq!(table.query_scan_id(78), Some(11));
        assert_eq!(table.query_scan_id(79), Some(20));
        assert_eq!(table.query_scan_id(u16::MAX), Some(20));
        assert_eq!(default_scan_id(32), 59);
        assert_eq!(default_scan_id(43), 88);
        assert_eq!(default_scan_id(u16::MAX), 53);
    }

    #[test]
    fn rejects_invalid_offsets_reversed_ranges_and_truncated_values() {
        let mut bytes = layout();
        assert!(ScanTable::parse(&bytes[..35]).is_none());
        bytes[30] = 9;
        assert!(ScanTable::parse(&bytes).is_some());
        bytes[29] = 1;
        bytes[26] = 12;
        assert!(ScanTable::parse(&bytes).is_none());
        bytes = layout();
        bytes[22] = 255;
        assert!(ScanTable::parse(&bytes).is_none());
    }
}
