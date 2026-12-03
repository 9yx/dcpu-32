//! Host CSPRNG adapter for the guest's read-only entropy register.

const REFILL: usize = 96;
const VALID: u32 = 1 << 31;

pub(crate) struct Entropy {
    bytes: [u8; REFILL],
    next: usize,
}

impl Default for Entropy {
    fn default() -> Self {
        Self {
            bytes: [0; REFILL],
            next: REFILL,
        }
    }
}

impl Entropy {
    pub(crate) fn read(&mut self) -> u32 {
        self.read_with(|bytes| getrandom::fill(bytes).is_ok())
    }

    fn read_with(&mut self, refill: impl FnOnce(&mut [u8]) -> bool) -> u32 {
        if self.next == REFILL {
            if !refill(&mut self.bytes) {
                return 0;
            }
            self.next = 0;
        }
        let [a, b, c] = self.bytes[self.next..self.next + 3].try_into().unwrap();
        self.next += 3;
        VALID | u32::from_le_bytes([a, b, c, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refill_consumes_each_word_once_and_disallows_partial_fills() {
        let mut entropy = Entropy::default();
        assert_eq!(
            entropy.read_with(|bytes| {
                bytes[0] = 0xff;
                false
            }),
            0
        );

        assert_eq!(
            entropy.read_with(|bytes| {
                for (i, byte) in bytes.iter_mut().enumerate() {
                    *byte = i as u8;
                }
                true
            }),
            0x8002_0100
        );
        for i in (3..REFILL).step_by(3) {
            assert_eq!(
                entropy.read_with(|_| panic!("refilled early")),
                VALID | u32::from_le_bytes([i as u8, (i + 1) as u8, (i + 2) as u8, 0])
            );
        }

        assert_eq!(entropy.read_with(|_| false), 0);
        assert_eq!(
            entropy.read_with(|bytes| {
                bytes.fill(0);
                true
            }),
            VALID
        ); // All-zero data is valid and must be distinguishable from failure.
    }
}
