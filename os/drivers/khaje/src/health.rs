//! Read-only TSENS v2 and CPUfreq HW telemetry. The port exposes no writes.
//! See Linux drivers/thermal/qcom/tsens-v2.c and drivers/cpufreq/qcom-cpufreq-hw.c.

/// Hottest valid enabled channel in tenths of a degree Celsius.
pub fn hottest(control: u32, mut tm: impl FnMut(usize) -> u32) -> Option<i32> {
    // TSENS v2 validates each sample individually. TRDY bit 0 is not a
    // prerequisite on Khaje. Reject raw ADC codes and controllers in reset.
    if control & ((1 << 21) | 3) != (1 << 21) | 1 { return None; }
    (0..16).filter_map(|i| {
        if control & (8 << i) == 0 { return None; }
        let status = tm(0xa0 + i * 4);
        if status & (1 << 21) == 0 { return None; }
        Some(((status << 20) as i32) >> 20)
    }).max()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MissingRate { Invalid, Disabled, Alternate }

/// Requested frequency, not an instantaneous measurement. Only the XO-derived
/// LUT entries have a known parent rate on this board.
pub fn requested_khz(mut read: impl FnMut(usize) -> u32) -> Result<u32, MissingRate> {
    if read(0) & 1 == 0 { return Err(MissingRate::Disabled); }
    let index = read(0x920);
    if index >= 12 { return Err(MissingRate::Invalid); }
    let entry = read(0x110 + index as usize * 32);
    let multiplier = entry & 0xff;
    if multiplier == 0 { return Err(MissingRate::Invalid); }
    if entry >> 30 == 0 { return Err(MissingRate::Alternate); }
    Ok(multiplier * 19_200)
}

#[test]
fn temperature_checks_format_valid_enable_and_sign() {
    const TEMP: u32 = 1 << 21;
    for control in [0, 9, TEMP | 11] {
        assert_eq!(hottest(control, |_| panic!()), None);
    }
    assert_eq!(hottest(TEMP | 1 | 8 | 16 | (8 << 15), |reg| match reg {
        0xa0 => (1 << 21) | 0xff0,
        0xa4 => 500,
        0xdc => (1 << 21) | 0xfff,
        _ => panic!(),
    }), Some(-1));
    assert_eq!(hottest(TEMP | 9, |_| 1), None);
    assert_eq!(hottest(0x0de7fff9, |reg| match reg {
        0xe4 => 8,
        0xa0 => (1 << 21) | 305,
        _ => 0,
    }), Some(305));
}

#[test]
fn performance_index_is_bounded_before_lut_access() {
    use MissingRate::*;
    assert_eq!(requested_khz(|reg| { assert_eq!(reg, 0); 2 }), Err(Disabled));
    assert_eq!(requested_khz(|reg| match reg {
        0 => 3, 0x920 => 0, 0x110 => 0x0007000f, _ => panic!()
    }), Err(Alternate));
    for index in [12, u32::MAX] {
        assert_eq!(requested_khz(|reg| match reg { 0 => 1, 0x920 => index, _ => panic!() }), Err(Invalid));
    }
    for (entry, expected) in [(0, Err(Invalid)), (64, Err(Alternate)), (0x40000064, Ok(1_920_000))] {
        assert_eq!(requested_khz(|reg| match reg {
            0 => 1, 0x920 => 11, 0x270 => entry, _ => panic!()
        }), expected);
    }
}
