//! ARM64 boot policies and shared layouts, independent of trap and MMIO code.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod batch;
pub mod board_call;
pub mod entry_policy;
pub mod exec_layout;
pub mod paired;
pub mod topology;

/// Before the scheduler owns the timer, a live deadline belongs to the
/// previous owner. ISTATUS is unspecified when ENABLE is clear.
pub fn boot_timer_available(control: u64) -> bool {
    control & 1 == 0 || control & 7 == 5
}

#[test]
fn boot_timer_preserves_live_and_masked_deadlines() {
    for ctl in 0..8 {
        assert_eq!(boot_timer_available(ctl), matches!(ctl, 0 | 2 | 4 | 5 | 6));
    }
}

/// First counter tick at or after the requested instant. Split whole seconds
/// so long uptimes do not overflow the fractional conversion.
pub fn compare_ticks(micros: u64, hz: u32) -> u64 {
    let hz = u64::from(hz);
    (micros / 1_000_000).wrapping_mul(hz)
        .wrapping_add(((micros % 1_000_000) * hz).div_ceil(1_000_000))
}

#[test]
fn timer_compare_never_rounds_down() {
    for hz in [32_768, 19_200_000, 62_500_000, u32::MAX] {
        for us in [0, 1, 5_000, 999_999, 1_000_000, 1_000_001, 1 << 47, u64::MAX] {
            let expected = (u128::from(us) * u128::from(hz)).div_ceil(1_000_000);
            assert_eq!(compare_ticks(us, hz), expected as u64);
        }
    }
}
