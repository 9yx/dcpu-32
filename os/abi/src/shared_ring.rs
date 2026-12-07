//! Byte geometry for fixed-size records in shared memory.

#[derive(Clone, Copy)]
pub struct Layout {
    slots: u32,
    stride: usize,
    bytes: usize,
}

impl Layout {
    pub const fn new(slots: u32, stride: usize) -> Option<Self> {
        if !slots.is_power_of_two() || stride == 0 {
            return None;
        }
        match (slots as usize).checked_mul(stride) {
            Some(bytes) => Some(Self { slots, stride, bytes }),
            None => None,
        }
    }

    pub const fn slots(self) -> u32 { self.slots }
    pub const fn bytes(self) -> usize { self.bytes }

    pub const fn offset(self, sequence: u32) -> usize {
        (sequence & (self.slots - 1)) as usize * self.stride
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_checks_size_and_wraps_sequence() {
        assert!(Layout::new(0, 4).is_none());
        assert!(Layout::new(3, 4).is_none());
        assert!(Layout::new(2, usize::MAX).is_none());
        let layout = Layout::new(8, 24).unwrap();
        assert_eq!(layout.bytes(), 192);
        assert_eq!(layout.offset(u32::MAX), 168);
        assert_eq!(layout.offset(8), 0);
    }
}
