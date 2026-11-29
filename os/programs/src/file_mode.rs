//! POSIX file-mode expressions shared by chmod and umask.
use dcpu32_user::stat::{S_ISGID, S_ISUID, S_ISVTX};

pub const PERMISSIONS: u32 = 0o777;
const MODE_BITS: u32 = PERMISSIONS | S_ISUID | S_ISGID | S_ISVTX;

pub fn octal_mode(input: &[u8]) -> Option<u32> {
    if input.is_empty() {
        return None;
    }
    let mut mode = 0;
    for &byte in input {
        if !(b'0'..=b'7').contains(&byte) {
            return None;
        }
        mode = mode * 8 + u32::from(byte - b'0');
        if mode > MODE_BITS {
            return None;
        }
    }
    Some(mode)
}

/// Applies actions in order. `mask` filters changed bits only when a clause omits `who`.
pub fn symbolic_mode(input: &[u8], original: u32, mask: u32, directory: bool) -> Option<u32> {
    let mut mode = original & MODE_BITS;
    let conditional_execute = directory || original & 0o111 != 0;
    for mut clause in input.split(|&byte| byte == b',') {
        let mut who = 0;
        while let [byte, rest @ ..] = clause {
            who |= match byte {
                b'u' => 0o700 | S_ISUID,
                b'g' => 0o070 | S_ISGID,
                b'o' => 0o007 | S_ISVTX,
                b'a' => MODE_BITS,
                _ => break,
            };
            clause = rest;
        }
        if clause.is_empty() {
            return None;
        }
        let affected = if who == 0 { MODE_BITS & !(mask & PERMISSIONS) } else { who };
        let cleared_by_assignment = if who == 0 { MODE_BITS } else { who };
        while let [op, rest @ ..] = clause {
            let end = rest.iter().position(|byte| matches!(byte, b'+' | b'-' | b'='))
                .unwrap_or(rest.len());
            let (permissions, next_action) = rest.split_at(end);
            let bits = match permissions {
                b"u" => ((mode >> 6) & 7) * 0o111,
                b"g" => ((mode >> 3) & 7) * 0o111,
                b"o" => (mode & 7) * 0o111,
                _ => {
                    let mut bits = 0;
                    for byte in permissions {
                        bits |= match byte {
                            b'r' => 0o444,
                            b'w' => 0o222,
                            b'x' => 0o111,
                            b'X' => if conditional_execute { 0o111 } else { 0 },
                            b's' => S_ISUID | S_ISGID,
                            b't' => S_ISVTX,
                            _ => return None,
                        };
                    }
                    bits
                }
            } & affected;
            mode = match op {
                b'+' => mode | bits,
                b'-' => mode & !bits,
                b'=' => (mode & !cleared_by_assignment) | bits,
                _ => return None,
            };
            clause = next_action;
        }
    }
    Some(mode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn omitted_who_filters_requested_bits_using_umask() {
        assert_eq!(symbolic_mode(b"-w", 0o666, 0o027, false), Some(0o466));
        assert_eq!(symbolic_mode(b"=rwx", 0o7777, 0o027, false), Some(0o750));
        assert_eq!(symbolic_mode(b"a=rwx", 0o0, 0o027, false), Some(0o777));
    }

    #[test]
    fn conditional_execute_and_special_bits() {
        assert_eq!(symbolic_mode(b"a+X", 0o600, 0, false), Some(0o600));
        assert_eq!(symbolic_mode(b"a+X", 0o600, 0, true), Some(0o711));
        assert_eq!(symbolic_mode(b"ug+s,a+t", 0o755, 0, true), Some(0o7755));
        assert_eq!(symbolic_mode(b"g=rx", 0o7755, 0, true), Some(0o5755));
        assert_eq!(octal_mode(b"07555"), Some(0o7555));
    }
}
