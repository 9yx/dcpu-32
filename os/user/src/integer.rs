//! Integer subject sequences with caller-supplied whitespace classification.

#[cfg_attr(test, derive(Debug, PartialEq, Eq))]
pub(crate) struct Conversion {
    pub value: u64,
    pub consumed: usize,
    pub overflow: bool,
}

fn digit(byte: u8) -> u8 {
    match byte {
        b'0'..=b'9' => byte - b'0',
        b'a'..=b'z' => byte - b'a' + 10,
        b'A'..=b'Z' => byte - b'A' + 10,
        _ => u8::MAX,
    }
}

/// `unit_at` supplies bytes or wide characters up to and including the first NUL.
pub(crate) fn scan(
    mut unit_at: impl FnMut(usize) -> i32,
    whitespace: fn(i32) -> bool,
    base: i32,
    maximum: u64,
    signed: bool,
) -> Option<Conversion> {
    if !matches!(base, 0 | 2..=36) {
        return None;
    }
    let mut end = 0;
    let mut unit = unit_at(end);
    while unit != 0 && whitespace(unit) {
        end += 1;
        unit = unit_at(end);
    }
    let ascii = |value| u8::try_from(value).unwrap_or(u8::MAX);
    let mut byte = ascii(unit);
    let mut byte_at = |index| ascii(unit_at(index));
    let negative = byte == b'-';
    if matches!(byte, b'+' | b'-') {
        end += 1;
        byte = byte_at(end);
    }

    let mut radix = base as u8;
    if byte == b'0' && matches!(radix, 0 | 16) && matches!(byte_at(end + 1), b'x' | b'X') {
        let after_prefix = byte_at(end + 2);
        if digit(after_prefix) < 16 {
            end += 2;
            byte = after_prefix;
            radix = 16;
        }
    }
    if radix == 0 {
        radix = if byte == b'0' { 8 } else { 10 };
    }

    let first_digit = end;
    let limit = maximum + u64::from(signed && negative);
    let mut value = 0u64;
    let mut overflow = false;
    loop {
        let digit = digit(byte);
        if digit >= radix {
            break;
        }
        if !overflow {
            let next = value.checked_mul(u64::from(radix))
                .and_then(|scaled| scaled.checked_add(u64::from(digit)));
            match next {
                Some(next) if next <= limit => value = next,
                _ => {
                    value = limit;
                    overflow = true;
                }
            }
        }
        end += 1;
        byte = byte_at(end);
    }
    if negative && (signed || !overflow) {
        value = value.wrapping_neg();
    }
    let consumed = if end == first_digit { 0 } else { end };
    Some(Conversion { value, consumed, overflow })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whitespace(value: i32) -> bool {
        matches!(value, 9..=13 | 32)
    }

    fn check(input: &[u8], base: i32, max: u64, signed: bool, value: u64, consumed: usize, overflow: bool) {
        assert_eq!(scan(|index| i32::from(input[index]), whitespace, base, max, signed), Some(Conversion { value, consumed, overflow }));
    }

    #[test]
    fn recognizes_longest_posix_subject_sequence_without_reading_past_nul() {
        for (input, base, value, end) in [
            (b"\x0b\x0c\t -0Xf!\0".as_slice(), 0, (-15i64) as u64, 8),
            (b"+0779\0", 0, 63, 4),
            (b"0x\0", 16, 0, 1),
            (b"0xg\0", 0, 0, 1),
            (b"0\0", 0, 0, 1),
            (b"0b11\0", 0, 0, 1),
            (b"1002\0", 2, 4, 3),
            (b"Zz/\0", 36, 1295, 2),
            (b"  -\0", 10, 0, 0),
            (b"\0", 16, 0, 0),
        ] {
            check(input, base, i64::MAX as u64, true, value, end, false);
        }
        for base in [-1, 1, 37] {
            assert_eq!(scan(|_| panic!("invalid base must not read input"), whitespace, base, u32::MAX.into(), false), None);
        }
    }

    #[test]
    fn signed_limits_are_asymmetric_and_overflow_consumes_all_digits() {
        let max32 = i32::MAX as u64;
        check(b"-2147483648\0", 10, max32, true, i32::MIN as i64 as u64, 11, false);
        check(b"21474836480x\0", 10, max32, true, max32, 11, true);
        check(b"-2147483649z\0", 10, max32, true, i32::MIN as i64 as u64, 11, true);
        let max64 = i64::MAX as u64;
        check(b"-9223372036854775808\0", 10, max64, true, i64::MIN as u64, 20, false);
        check(b"9223372036854775808!\0", 10, max64, true, max64, 19, true);
        check(b"-9223372036854775809!\0", 10, max64, true, i64::MIN as u64, 20, true);
    }

    #[test]
    fn unsigned_negative_values_wrap_only_after_a_representable_magnitude() {
        let max32 = u32::MAX as u64;
        check(b"-4294967295\0", 10, max32, false, 1u64.wrapping_sub(1 << 32), 11, false);
        check(b"4294967295\0", 10, max32, false, max32, 10, false);
        check(b"-4294967296!\0", 10, max32, false, max32, 11, true);
        check(b"-1\0", 10, u64::MAX, false, u64::MAX, 2, false);
        check(b"-18446744073709551615\0", 10, u64::MAX, false, 1, 21, false);
        check(b"-1844674407370955161600!\0", 10, u64::MAX, false, u64::MAX, 23, true);
    }
}
