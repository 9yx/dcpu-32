//! Native sizing for the PMGRE segment allocator.

pub const SEGMENT_BYTES: u32 = 65_536;
pub const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;
pub const ERROR_INVALID_PARAMETER: u32 = 87;

/// PMGRE uses the ordinary segment path when there are no full huge blocks.
#[inline]
pub fn allocation_size(full: u16, partial: u16, maximum: u16, flags: u16) -> Option<u32> {
    // The original PMGRE adds sharing and resizing flags to every request.
    // The discardable flag is incompatible with a shared allocation.
    if flags & !0x0b != 0 || full > 255 || (maximum != 0 && maximum < full) {
        return None;
    }
    if full == 0 && partial == 0 {
        return Some(SEGMENT_BYTES);
    }
    Some(u32::from(full) * SEGMENT_BYTES + u32::from(partial))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_and_huge_uses_the_os2_block_geometry() {
        assert_eq!(allocation_size(0, 0, 0, 0), Some(SEGMENT_BYTES));
        assert_eq!(allocation_size(0, 17, 0, 0), Some(17));
        assert_eq!(allocation_size(2, 17, 2, 3), Some(2 * SEGMENT_BYTES + 17));
        assert_eq!(allocation_size(255, u16::MAX, 0, 0), Some(16 * 1024 * 1024 - 1));
        assert_eq!(allocation_size(256, 0, 0, 0), None);
        assert_eq!(allocation_size(2, 0, 1, 0), None);
        assert_eq!(allocation_size(0, 1, 0, 4), None);
    }
}
