//! Build-time masks for an optional, bounded seed of the system font cache.

use super::{MonoCache, MonoMask, OpenTypeFace, CACHE_SLOTS, MASK_SIDE};
#[cfg(not(target_arch = "dcpu32"))]
use super::Error;
#[cfg(not(target_arch = "dcpu32"))]
use alloc::vec::Vec;
use core::sync::atomic::Ordering;
use skrifa::MetadataProvider;

const MAGIC: u32 = u32::from_le_bytes(*b"PMM1");
const HEADER_BYTES: usize = 6 * 4;
const RECORD_BYTES: usize = 4 * 4;
pub const SYSTEM_FONT_PPEM: u16 = 12;
pub const MAX_PREPARED_MASK_BYTES: usize = HEADER_BYTES + CACHE_SLOTS * (RECORD_BYTES + MASK_SIDE * 4);

impl OpenTypeFace<'_> {
    /// Validate the complete seed before publishing any masks to this face's cache.
    pub fn seed_mono_cache(&self, bytes: &[u8]) -> bool {
        let Some(cache) = &self.1 else { return false };
        let Some((header, records)) = bytes.split_first_chunk::<HEADER_BYTES>() else { return false };
        if bytes.len() > MAX_PREPARED_MASK_BYTES || records.is_empty() {
            return false;
        }
        let count = u32::from(self.0.metrics(
            super::Size::unscaled(), super::LocationRef::default(),
        ).glyph_count);
        if decode(records, count, |_, _| {}).is_none()
            || !header.chunks_exact(4).map(word).eq(self.mask_header(cache))
        {
            return false;
        }
        decode(records, count, |glyph, mask| {
            cache.slots[glyph as usize % CACHE_SLOTS].save(glyph, mask);
        }).is_some()
    }

    fn mask_header(&self, cache: &MonoCache) -> [u32; 6] {
        let data = self.0.data().as_bytes();
        let words = data.chunks_exact(4);
        let mut last = [0; 4];
        last[..words.remainder().len()].copy_from_slice(words.remainder());
        // The fingerprint ties an optional asset to its exact source font.
        // Visibility and file permissions are enforced by the normal POSIX path.
        let mut a = 0x811c_9dc5u32;
        let mut b = 5381u32;
        for value in words.map(word).chain(core::iter::once(u32::from_le_bytes(last))) {
            a = (a ^ value).wrapping_mul(0x0100_0193);
            b = b.rotate_left(5).wrapping_add(value);
        }
        [MAGIC, data.len() as u32, self.0.ttc_index().unwrap_or(0), u32::from(cache.pixels_per_em), a, b]
    }

    /// Serialize cacheable glyphs using the same rasterizer as the guest.
    #[cfg(not(target_arch = "dcpu32"))]
    pub fn prepare_mono_cache(self, pixels_per_em: u16) -> Result<Vec<u8>, Error> {
        super::checked_size(pixels_per_em)?;
        let face = self.with_mono_cache(pixels_per_em);
        let cache = face.1.as_ref().ok_or(Error::Memory)?;
        let cmap = face.0.charmap();
        // Give the printable ASCII range first use of slots shared by glyph IDs.
        let chars = (' '..='~').chain(cmap.mappings().filter_map(|(code, _)| char::from_u32(code)));
        for ch in chars {
            let glyph = cmap.map(ch).unwrap_or_default().to_u32();
            if cache.slots[glyph as usize % CACHE_SLOTS].glyph.load(Ordering::Acquire) == super::EMPTY {
                let _ = face.rasterize::<Error>(ch.encode_utf8(&mut [0; 4]), pixels_per_em, |_| Ok(()));
            }
        }
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(MAX_PREPARED_MASK_BYTES).map_err(|_| Error::Memory)?;
        let mut append = |value: u32| bytes.extend_from_slice(&value.to_le_bytes());
        face.mask_header(cache).into_iter().for_each(&mut append);
        for slot in &cache.slots {
            let glyph = slot.glyph.load(Ordering::Acquire);
            if glyph == super::EMPTY { continue; }
            let dimensions = slot.dimensions.load(Ordering::Relaxed);
            [glyph, slot.x.load(Ordering::Relaxed) as u32, slot.y.load(Ordering::Relaxed) as u32, dimensions]
                .into_iter().for_each(&mut append);
            for row in &slot.rows[..(dimensions >> 16) as usize] {
                append(row.load(Ordering::Relaxed));
            }
        }
        Ok(bytes)
    }
}

fn decode(mut records: &[u8], glyph_count: u32, mut visit: impl FnMut(u32, MonoMask)) -> Option<()> {
    let mut seen = [false; CACHE_SLOTS];
    while !records.is_empty() {
        let (header, tail) = records.split_first_chunk::<RECORD_BYTES>()?;
        let mut fields = header.chunks_exact(4).map(word);
        let glyph = fields.next()?;
        let x = fields.next()? as i32;
        let y = fields.next()? as i32;
        let dimensions = fields.next()?;
        let width = dimensions & 0xffff;
        let height = (dimensions >> 16) as usize;
        if glyph >= glyph_count || core::mem::replace(&mut seen[glyph as usize % CACHE_SLOTS], true)
            || !(-32768..=32768).contains(&x) || !(-32768..=32768).contains(&y)
            || width > MASK_SIDE as u32 || height > MASK_SIDE || (width == 0) != (height == 0)
        {
            return None;
        }
        let (rows, rest) = tail.split_at_checked(height * 4)?;
        let mut mask = MonoMask { x, y, width: width as i32, height, ..MonoMask::default() };
        for (dst, bits) in mask.rows.iter_mut().zip(rows.chunks_exact(4).map(word)) {
            if width < 32 && bits >> width != 0 { return None; }
            *dst = bits;
        }
        visit(glyph, mask);
        records = rest;
    }
    Some(())
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().unwrap())
}
