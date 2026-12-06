//! Select a compact temporary ELF representation when it saves staging memory.

use core::ops::Range;
use super::{Header, Segment, EINVAL, HEADER_BYTES, PROGRAM_HEADER_BYTES};

const ENOMEM: u32 = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Staging {
    size: u32,
    packed: bool,
}

impl Staging {
    pub const fn prefix(size: u32) -> Self {
        Self { size, packed: false }
    }

    pub const fn size(self) -> usize {
        self.size as usize
    }

    pub fn plan(
        length: u32, mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<Self, u32> {
        let mut table = Header::read(length, &mut read)?.table;
        let mut prefix = table.end.max(HEADER_BYTES as u32);
        let mut packed = Some(HEADER_BYTES as u32 + (table.end - table.start));
        let mut headers = [0; 512];
        while table.start < table.end {
            let count = ((table.end - table.start) as usize).min(headers.len());
            read(table.start, &mut headers[..count])?;
            for header in headers[..count].chunks_exact(PROGRAM_HEADER_BYTES) {
                if let Some(segment) = Segment::decode(header.try_into().unwrap())? {
                    prefix = prefix.max(segment.file_end(length)?);
                    let alignment = segment.file_alignment()?;
                    packed = packed.and_then(|next| place(next, &segment, alignment)).map(|range| range.end);
                }
            }
            table.start += count as u32;
        }
        Ok(match packed {
            Some(size) if size.div_ceil(crate::vm::PAGE_SIZE) < prefix.div_ceil(crate::vm::PAGE_SIZE) => {
                Self { size, packed: true }
            }
            _ => Self::prefix(prefix),
        })
    }

    pub fn fill(
        self, file_length: u32, buffer: &mut [u8],
        mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<&[u8], u32> {
        let buffer = buffer.get_mut(..self.size()).ok_or(ENOMEM)?;
        if !self.packed {
            read(0, buffer)?;
            return Ok(buffer);
        }

        let header = Header::read(file_length, |offset, header| {
            read(offset, header)?;
            buffer[..header.len()].copy_from_slice(header);
            Ok(())
        })?;
        let metadata_end = HEADER_BYTES + (header.table.end - header.table.start) as usize;
        let metadata = buffer.get_mut(HEADER_BYTES..metadata_end).ok_or(EINVAL)?;
        read(header.table.start, metadata)?;
        buffer[28..32].copy_from_slice(&(HEADER_BYTES as u32).to_le_bytes());

        // The metadata copy can be rewritten. Every segment is read from the
        // original file, including those that contain the original headers.
        let mut next = metadata_end as u32;
        for at in (HEADER_BYTES..metadata_end).step_by(PROGRAM_HEADER_BYTES) {
            let Some(segment) = Segment::decode(buffer[at..][..PROGRAM_HEADER_BYTES].try_into().unwrap())?
                else { continue; };
            segment.file_end(file_length)?;
            let range = place(next, &segment, segment.file_alignment()?).ok_or(EINVAL)?;
            let payload = buffer.get_mut(range.start as usize..range.end as usize).ok_or(EINVAL)?;
            if !payload.is_empty() {
                read(segment.offset, payload)?;
            }
            buffer[at + 4..at + 8].copy_from_slice(&range.start.to_le_bytes());
            next = range.end;
        }
        Ok(&buffer[..next as usize])
    }
}

fn place(next: u32, segment: &Segment, alignment: u32) -> Option<Range<u32>> {
    let padding = segment.address.wrapping_sub(next) & (alignment - 1);
    let start = next.checked_add(padding)?;
    Some(start..start.checked_add(segment.file_size)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packing_keeps_original_headers_when_they_are_part_of_a_segment() {
        const HOLE_END: u32 = 36 * 1024 * 1024;
        const LENGTH: u32 = HOLE_END + 4;
        const TABLE: usize = 128;
        const METADATA: usize = TABLE + 2 * PROGRAM_HEADER_BYTES;
        let mut original = [0; METADATA];
        original[..9].copy_from_slice(b"\x7fELF\x01\x01\x01\x00\x00");
        original[16] = 2;
        original[20] = 1;
        original[28] = TABLE as u8;
        original[36..40].copy_from_slice(&0x4443_0101u32.to_le_bytes());
        original[40] = HEADER_BYTES as u8;
        original[42] = PROGRAM_HEADER_BYTES as u8;
        original[44] = 2;
        original[TABLE] = 1;
        original[TABLE + 16] = METADATA as u8;
        let second = TABLE + PROGRAM_HEADER_BYTES;
        original[second] = 1;
        original[second + 4..second + 8].copy_from_slice(&HOLE_END.to_le_bytes());
        original[second + 16] = 4;
        let read = |offset, bytes: &mut [u8]| {
            if offset == HOLE_END {
                bytes.copy_from_slice(b"data");
            } else {
                let offset = offset as usize;
                bytes.copy_from_slice(&original[offset..offset + bytes.len()]);
            }
            Ok(())
        };
        let layout = Staging::plan(LENGTH, read).unwrap();
        let mut output = [0; 12288];
        let packed = layout.fill(LENGTH, &mut output, read).unwrap();
        let first = Segment::decode(packed[52..84].try_into().unwrap()).unwrap().unwrap();
        let second = Segment::decode(packed[84..116].try_into().unwrap()).unwrap().unwrap();
        assert_eq!(packed.len(), 8196);
        assert_eq!(packed[28], HEADER_BYTES as u8);
        assert_eq!(first.file_alignment(), Ok(4096));
        assert_eq!(second.file_alignment(), Ok(4096));
        assert_eq!(&packed[first.offset as usize..first.file_end(packed.len() as u32).unwrap() as usize],
            &original);
        assert_eq!(&packed[second.offset as usize..], b"data");
    }
}
