//! Parse increments for nice and renice.
use dcpu32_user::resource::NZERO;

pub fn parse_increment(argument: &[u8]) -> Option<i32> {
    let (sign, digits) = match argument.split_first()? {
        (b'-', rest) => (-1, rest),
        (b'+', rest) => (1, rest),
        _ => (1, argument),
    };
    if digits.is_empty() {
        return None;
    }
    // An increment of this magnitude already spans the entire nice range.
    let magnitude = digits.iter().try_fold(0, |value, &digit| {
        digit.is_ascii_digit().then(|| (value * 10 + i32::from(digit - b'0')).min(2 * NZERO))
    })?;
    Some(sign * magnitude)
}
