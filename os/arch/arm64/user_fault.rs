//! Lower-EL synchronous exceptions. The scheduler owns signal delivery.
use dcpu32_microkernel::scheduler::{FaultKind, UserFault};

pub fn decode(esr: u64, pc: u64, sp: u64, far: u64) -> UserFault {
    use FaultKind::*;
    let class = esr >> 26;
    let (kind, address) = match class {
        0x22 => (Misaligned, far), // PC alignment
        0x26 => (Misaligned, sp),  // SP alignment does not set FAR
        0x20 | 0x24 => {
            // Instruction and data aborts share the low six status bits.
            let status = esr & 0x3f;
            let kind = match status {
                0x00..=0x07 => Unmapped,
                0x08..=0x0f => Protection,
                0x10 | 0x14..=0x18 | 0x1c..=0x1f => BusAccess,
                0x21 if class == 0x24 => Misaligned,
                _ => Other,
            };
            // FnV on a synchronous external abort leaves FAR unknown.
            let invalid = status == 0x10 && esr & (1 << 10) != 0;
            (kind, if invalid { 0 } else { far })
        }
        0x18 => (Privileged, pc),
        _ => (Illegal, pc),
    };
    UserFault { kind, address: address as u32 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use FaultKind::*;

    fn fault(class: u64, iss: u64) -> UserFault {
        decode((class << 26) | (1 << 25) | iss, 0x1000, 0x2001, 0x3003)
    }

    #[test]
    fn alignment_uses_the_register_defined_by_the_exception_class() {
        for (class, iss, address) in [(0x22, 0, 0x3003), (0x26, 0, 0x2001), (0x24, 0x61, 0x3003)] {
            let f = fault(class, iss);
            assert!(matches!(f.kind, Misaligned));
            assert_eq!(f.address, address);
        }
        assert!(!matches!(fault(0x21, 0).kind, Misaligned));
        assert!(!matches!(fault(0x20, 0x21).kind, Misaligned));
    }

    #[test]
    fn abort_status_distinguishes_mapping_permissions_and_bus_failures() {
        for class in [0x20, 0x24] {
            assert!(matches!(fault(class, 7).kind, Unmapped));
            assert!(matches!(fault(class, 0x4f).kind, Protection));
            assert!(matches!(fault(class, 0x16).kind, BusAccess));
            assert_eq!(fault(class, 0x10).address, 0x3003);
            assert_eq!(fault(class, 0x410).address, 0);
        }
        assert!(matches!(fault(0x18, 0).kind, Privileged));
        assert!(matches!(fault(0x3c, 0).kind, Illegal));
        assert_eq!(fault(0, 0).address, 0x1000);
    }
}
