//! File layout of the native static DCPU32-ELF1 executable format.

use core::ops::Range;

pub const HEADER_BYTES: usize = 52;
pub const PROGRAM_HEADER_BYTES: usize = 32;
pub const ENOEXEC: u32 = 8;
const EINVAL: u32 = 22;

fn half(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap())
}

fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

pub struct Header {
    pub entry: u32,
    pub table: Range<u32>,
}

impl Header {
    pub fn read(
        length: u32, mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
    ) -> Result<Self, u32> {
        let mut h = [0; HEADER_BYTES];
        let bytes = h.len().min(length as usize);
        read(0, &mut h[..bytes])?;
        // A foreign or malformed ELF must not enter the execvp script fallback.
        if !h[..bytes].starts_with(b"\x7fELF") {
            return Err(ENOEXEC);
        }
        if bytes != h.len()
            || &h[..9] != b"\x7fELF\x01\x01\x01\x00\x00"
            || half(&h, 16) != 2
            || half(&h, 18) != 0
            || word(&h, 20) != 1
            || word(&h, 36) != 0x4443_0101
            || half(&h, 40) as usize != HEADER_BYTES
            || half(&h, 42) as usize != PROGRAM_HEADER_BYTES
        {
            return Err(EINVAL);
        }
        let count = half(&h, 44);
        let entry = word(&h, 24);
        if count == 0 || count == u16::MAX || entry & 3 != 0 {
            return Err(EINVAL);
        }
        let start = word(&h, 28);
        let end = start.checked_add(u32::from(count) * PROGRAM_HEADER_BYTES as u32)
            .filter(|&end| end <= length).ok_or(EINVAL)?;
        Ok(Self { entry, table: start..end })
    }
}

pub struct Segment {
    pub offset: u32,
    pub address: u32,
    pub file_size: u32,
    pub memory_size: u32,
    pub flags: u32,
    pub alignment: u32,
}

impl Segment {
    pub fn decode(header: &[u8; PROGRAM_HEADER_BYTES]) -> Result<Option<Self>, u32> {
        match word(header, 0) {
            0 => Ok(None), // PT_NULL
            1 => Ok(Some(Self {
                offset: word(header, 4),
                address: word(header, 8),
                file_size: word(header, 16),
                memory_size: word(header, 20),
                flags: word(header, 24),
                alignment: word(header, 28),
            })),
            _ => Err(EINVAL),
        }
    }

    pub fn file_end(&self, length: u32) -> Result<u32, u32> {
        self.offset.checked_add(self.file_size).filter(|&end| end <= length).ok_or(EINVAL)
    }
}

/// Length of the prefix containing the program header table and all loadable file data.
pub fn required_prefix(
    length: u32, mut read: impl FnMut(u32, &mut [u8]) -> Result<(), u32>,
) -> Result<u32, u32> {
    let mut table = Header::read(length, &mut read)?.table;
    let mut end = table.end.max(HEADER_BYTES as u32);
    let mut headers = [0; 512];
    while table.start < table.end {
        let count = ((table.end - table.start) as usize).min(headers.len());
        read(table.start, &mut headers[..count])?;
        for header in headers[..count].chunks_exact(PROGRAM_HEADER_BYTES) {
            if let Some(segment) = Segment::decode(header.try_into().unwrap())? {
                end = end.max(segment.file_end(length)?);
            }
        }
        table.start += count as u32;
    }
    Ok(end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefix_checks_referenced_ranges_without_reading_payload_or_tail() {
        let mut file = [0; HEADER_BYTES + 2 * PROGRAM_HEADER_BYTES];
        file[..9].copy_from_slice(b"\x7fELF\x01\x01\x01\x00\x00");
        file[16] = 2;
        file[20] = 1;
        file[28] = HEADER_BYTES as u8;
        file[36..40].copy_from_slice(&0x4443_0101u32.to_le_bytes());
        file[40] = HEADER_BYTES as u8;
        file[42] = PROGRAM_HEADER_BYTES as u8;
        file[44] = 2;
        file[52] = 1;
        file[56..60].copy_from_slice(&4096u32.to_le_bytes());
        file[68..72].copy_from_slice(&64u32.to_le_bytes());
        file[88..92].copy_from_slice(&u32::MAX.to_le_bytes()); // PT_NULL carries no data.
        let inspect = |length, file: &[u8]| required_prefix(length, |offset, bytes| {
            let offset = offset as usize;
            bytes.copy_from_slice(&file[offset..offset + bytes.len()]);
            Ok(())
        });
        assert_eq!(inspect(8 << 20, &file), Ok(4160));
        assert_eq!(inspect(4159, &file), Err(EINVAL));
        assert_eq!(inspect(HEADER_BYTES as u32, &file), Err(EINVAL));
        assert_eq!(inspect(4, b"text"), Err(ENOEXEC));
    }
}
