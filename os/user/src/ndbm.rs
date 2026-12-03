//! Native little-endian records for the ndbm append-only file.

use crate::{EFBIG, EILSEQ};

pub(crate) const MAGIC: &[u8; 4] = b"DDB1";
pub(crate) const HEADER: usize = 8;
pub(crate) const MAX_PAIR: usize = 4096;
const DELETE: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Record {
    pub key: usize,
    pub value: Option<usize>,
}

impl Record {
    pub(crate) fn new(key: usize, value: Option<usize>) -> Result<Self, u32> {
        if key > MAX_PAIR || value.unwrap_or(0) > MAX_PAIR - key {
            return Err(EFBIG);
        }
        Ok(Self { key, value })
    }

    pub(crate) fn len(self) -> usize {
        HEADER + self.key + self.value.unwrap_or(0)
    }

    pub(crate) fn encode(self) -> [u8; HEADER] {
        let mut bytes = [0; HEADER];
        bytes[..4].copy_from_slice(MAGIC);
        bytes[4..6].copy_from_slice(&(self.key as u16).to_le_bytes());
        bytes[6..8].copy_from_slice(&self.value.map_or(DELETE, |size| size as u16).to_le_bytes());
        bytes
    }

    pub(crate) fn decode(bytes: [u8; HEADER]) -> Result<Self, u32> {
        if &bytes[..4] != MAGIC {
            return Err(EILSEQ);
        }
        let key = usize::from(u16::from_le_bytes([bytes[4], bytes[5]]));
        let value = u16::from_le_bytes([bytes[6], bytes[7]]);
        Self::new(key, (value != DELETE).then_some(usize::from(value))).map_err(|_| EILSEQ)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_empty_values_and_deletions() {
        for value in [Some(0), Some(4095), None] {
            let record = Record::new(1, value).unwrap();
            assert_eq!(Record::decode(record.encode()), Ok(record));
            assert_eq!(record.len(), HEADER + 1 + value.unwrap_or(0));
        }
    }

    #[test]
    fn rejects_foreign_and_oversized_records() {
        assert_eq!(Record::new(usize::MAX, Some(1)), Err(EFBIG));
        assert_eq!(Record::new(4096, Some(1)), Err(EFBIG));
        assert_eq!(Record::decode(*b"other!!!"), Err(EILSEQ));
        assert_eq!(Record::decode(*b"DDB1\x00\x10\x01\x00"), Err(EILSEQ));
    }
}
