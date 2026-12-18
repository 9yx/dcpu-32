//! ARM64 boot-image layout and board SVC gate. No register or device access.
pub fn boot_code(pc: u64) -> bool {
    (0x40500000..0x40800000).contains(&pc)
}

pub fn board_call(root: u32, pc: u64, op: u64) -> bool {
    boot_code(pc) && matches!((root, op), (1, 12..=24) | (0, 25..=33))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn board_calls_require_both_role_and_boot_code() {
        for op in 0..=34 {
            for root in [0, 1, 2, u32::MAX] {
                let allowed = (root == 0 && (25..=33).contains(&op))
                    || (root == 1 && (12..=24).contains(&op));
                for pc in [0x40500000, 0x407fffff] {
                    assert_eq!(board_call(root, pc, op), allowed);
                }
                for pc in [0x404fffff, 0x40800000, 0x140500000] {
                    assert!(!board_call(root, pc, op));
                }
            }
        }
    }
}
