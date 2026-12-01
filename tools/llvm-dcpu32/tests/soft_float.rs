use core::hint::black_box;

fn power32(exponent: u32) -> f32 {
    f32::from_bits((127 + exponent) << 23)
}

fn power64(exponent: u64) -> f64 {
    f64::from_bits((1023 + exponent) << 52)
}

fn integer_to_float() -> bool {
    let tie32 = -((1i128 << 90) + (1i128 << 66));
    let tie64 = -((1i128 << 100) + (1i128 << 47));
    (black_box(tie32) as f32).to_bits() == (-power32(90)).to_bits()
        && (black_box(tie32 - 1) as f32).to_bits() == (-power32(90)).to_bits() + 1
        && (black_box(tie64) as f64).to_bits() == (-power64(100)).to_bits()
        && (black_box(tie64 - 1) as f64).to_bits() == (-power64(100)).to_bits() + 1
        && (black_box(i128::MIN) as f64).to_bits() == (-power64(127)).to_bits()
        && (black_box(u128::MAX) as f32).is_infinite()
        && (black_box(u128::MAX) as f64).to_bits() == power64(128).to_bits()
}

fn float_to_integer() -> bool {
    let double = f64::from_bits(power64(126).to_bits() + 1);
    black_box(-3.75f32) as i128 == -3
        && black_box(-power32(93)) as i128 == -(1i128 << 93)
        && black_box(double) as i128 == (1i128 << 126) + (1i128 << 74)
        && black_box(f32::MAX) as u128 == u128::MAX << 104
        && black_box(power64(127)) as u128 == 1u128 << 127
        && black_box(-7.75f64) as u128 == 0
        && black_box(f32::NAN) as i128 == 0
        && black_box(f64::NAN) as u128 == 0
        && black_box(f32::INFINITY) as u128 == u128::MAX
        && black_box(f64::INFINITY) as i128 == i128::MAX
        && black_box(f64::NEG_INFINITY) as i128 == i128::MIN
}

fn remainder() -> bool {
    (black_box(-7.5f32) % black_box(-2.0)).to_bits() == (-1.5f32).to_bits()
        && (black_box(-6.0f32) % black_box(3.0)).to_bits() == (-0.0f32).to_bits()
        && (black_box(f32::from_bits(5)) % black_box(f32::from_bits(3))).to_bits() == 2
        && (black_box(-7.5f64) % black_box(2.0)).to_bits() == (-1.5f64).to_bits()
        && (black_box(-6.0f64) % black_box(3.0)).to_bits() == (-0.0f64).to_bits()
        && (black_box(f64::INFINITY) % black_box(2.0)).is_nan()
        && (black_box(2.0f64) % black_box(f64::INFINITY)).to_bits() == 2.0f64.to_bits()
}

#[no_mangle]
pub extern "C" fn rust_soft_float() -> u32 {
    if !integer_to_float() {
        u32::from(b'I')
    } else if !float_to_integer() {
        u32::from(b'F')
    } else if !remainder() {
        u32::from(b'R')
    } else {
        u32::from(b'Y')
    }
}
