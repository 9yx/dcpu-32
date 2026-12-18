//! ARM64 boot-image layout and board SVC gate. No register or device access.
use crate::board_call::BoardCall;

pub fn boot_code(pc: u64) -> bool {
    (0x40500000..0x40800000).contains(&pc)
}

pub fn board_call(root: u32, pc: u64, op: u64) -> Option<BoardCall> {
    if !boot_code(pc) {
        return None;
    }
    BoardCall::decode(root, op)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_calls_require_both_role_and_boot_code() {
        for op in 0..=47 {
            for root in [0, 1, 2, u32::MAX] {
                let allowed = (root == 0 && (25..=46).contains(&op))
                    || (root == 1 && (12..=24).contains(&op));
                for pc in [0x40500000, 0x407fffff] {
                    assert_eq!(board_call(root, pc, op).map(|call| call as u64), allowed.then_some(op));
                    assert_eq!(board_call(root, pc, op | (1 << 16)), None);
                }
                for pc in [0x404fffff, 0x40800000, 0x140500000] {
                    assert_eq!(board_call(root, pc, op), None);
                }
            }
        }
    }
}
