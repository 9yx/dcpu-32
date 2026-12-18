//! Physical backing for private EL0 regions. Virtual addresses stay fixed.
pub const BANK: usize = 12 << 20;
pub const FIRST: usize = 0x42800000;
pub const EXTRA: usize = 0x56000000;
pub const BASE_SLOTS: usize = 2 + 3;
pub const SLOTS: usize = BASE_SLOTS + 6;
pub const EXTRA_END: usize = EXTRA + (SLOTS - BASE_SLOTS) * BANK;
pub const EXTENDED: u32 = 1 << 27;

pub fn bank(slot: usize) -> usize {
    if slot < BASE_SLOTS {
        FIRST + (slot - 2) * BANK
    } else {
        EXTRA + (slot - BASE_SLOTS) * BANK
    }
}

pub fn covers(start: u64, end: u64) -> bool {
    start <= EXTRA as u64 && end >= EXTRA_END as u64
}

pub fn overlaps(start: u64, length: u64) -> bool {
    length != 0 && start < EXTRA_END as u64 && start.saturating_add(length) > EXTRA as u64
}

// The header reservation list is separate from the reserved-memory nodes.
// A missing terminator or malformed offset cannot authorize more RAM.
pub fn reservations_clear(data: &[u8], offset: usize, end: usize) -> bool {
    if offset < 40 || offset % 8 != 0 {
        return false;
    }
    let Some(list) = data.get(offset..end) else { return false };
    for entry in list.chunks_exact(16) {
        let start = u64::from_be_bytes(entry[..8].try_into().unwrap());
        let length = u64::from_be_bytes(entry[8..].try_into().unwrap());
        if (start, length) == (0, 0) {
            return true;
        }
        if overlaps(start, length) {
            return false;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_banks_skip_firmware_and_do_not_alias() {
        assert_eq!(bank(BASE_SLOTS - 1) + BANK, 0x44c00000);
        for slot in 2..SLOTS {
            let start = bank(slot);
            assert_eq!(start % (2 << 20), 0);
            assert!(start + BANK <= 0x44c00000 || start >= EXTRA);
            assert!(start + BANK <= 0x5c000000);
            if slot > 2 {
                assert!(bank(slot - 1) + BANK <= start);
            }
        }
    }

    #[test]
    fn require_full_memory_and_exclude_even_one_reserved_byte() {
        let (lo, hi) = (EXTRA as u64, EXTRA_END as u64);
        assert!(covers(lo, hi));
        assert!(!covers(lo + 1, hi));
        assert!(!covers(lo, hi - 1));
        assert!(!overlaps(lo - 1, 1));
        assert!(!overlaps(hi, 1));
        assert!(overlaps(lo - 1, 2));
        assert!(overlaps(hi - 1, u64::MAX));
        let mut data = [0; 72];
        data[40..48].copy_from_slice(&lo.to_be_bytes());
        data[48..56].copy_from_slice(&1u64.to_be_bytes());
        assert!(!reservations_clear(&data, 40, 72));
        data[40..48].copy_from_slice(&hi.to_be_bytes());
        assert!(!reservations_clear(&data, 40, 56));
        assert!(reservations_clear(&data, 40, 72));
        assert!(!reservations_clear(&data, 41, 72));
    }
}
