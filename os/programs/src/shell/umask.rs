const PERMISSIONS: u32 = 0o777;

fn octal_mask(input: &[u8]) -> Option<u32> {
    if input.is_empty() {
        return None;
    }
    let mut mask = 0;
    for &byte in input {
        if !(b'0'..=b'7').contains(&byte) {
            return None;
        }
        mask = mask * 8 + u32::from(byte - b'0');
        if mask > PERMISSIONS {
            return None;
        }
    }
    Some(mask)
}

fn symbolic_mask(input: &[u8], mask: u32) -> Option<u32> {
    let original = !mask & PERMISSIONS;
    let mut allowed = original;
    for mut clause in input.split(|&byte| byte == b',') {
        let mut who = 0;
        while let [byte, rest @ ..] = clause {
            who |= match byte {
                b'u' => 0o700,
                b'g' => 0o070,
                b'o' => 0o007,
                b'a' => PERMISSIONS,
                _ => break,
            };
            clause = rest;
        }
        if clause.is_empty() {
            return None;
        }
        if who == 0 {
            who = PERMISSIONS;
        }
        while let [op, rest @ ..] = clause {
            let end = rest.iter().position(|byte| matches!(byte, b'+' | b'-' | b'='))
                .unwrap_or(rest.len());
            let (permissions, next_action) = rest.split_at(end);
            let bits = match permissions {
                b"u" => (allowed >> 6) & 7,
                b"g" => (allowed >> 3) & 7,
                b"o" => allowed & 7,
                _ => {
                    let mut bits = 0;
                    for byte in permissions {
                        bits |= match byte {
                            b'r' => 4,
                            b'w' => 2,
                            b'x' => 1,
                            b'X' => u32::from(original & 0o111 != 0),
                            b's' | b't' => 0,
                            _ => return None,
                        };
                    }
                    bits
                }
            };
            let bits = bits * 0o111 & who;
            allowed = match op {
                b'+' => allowed | bits,
                b'-' => allowed & !bits,
                b'=' => (allowed & !who) | bits,
                _ => return None,
            };
            clause = next_action;
        }
    }
    Some(!allowed & PERMISSIONS)
}

fn display(mask: u32, symbolic: bool, out: &mut [u8; 18]) -> &[u8] {
    if !symbolic {
        out[..5].copy_from_slice(&[
            b'0', b'0' + (mask >> 6) as u8, b'0' + ((mask >> 3) & 7) as u8,
            b'0' + (mask & 7) as u8, b'\n',
        ]);
        return &out[..5];
    }

    let mut used = 0;
    for (who, shift) in [(b'u', 6), (b'g', 3), (b'o', 0)] {
        out[used..used + 2].copy_from_slice(&[who, b'=']);
        used += 2;
        for (permission, bit) in [(b'r', 4), (b'w', 2), (b'x', 1)] {
            if (mask >> shift) & bit == 0 {
                out[used] = permission;
                used += 1;
            }
        }
        out[used] = if shift == 0 { b'\n' } else { b',' };
        used += 1;
    }
    &out[..used]
}

#[cfg(target_arch = "dcpu32")]
fn current_mask() -> Result<u32, u32> {
    let mask = dcpu32_user::umask(0)?;
    dcpu32_user::umask(mask)?;
    Ok(mask)
}

#[cfg(target_arch = "dcpu32")]
pub(super) fn run<'a>(mut args: impl Iterator<Item = &'a [u8]>) -> u8 {
    use crate::io::{diagnostic, write_all};

    let mut symbolic = false;
    let mut operand = args.next();
    while let Some(option) = operand {
        if option == b"--" {
            operand = args.next();
            break;
        }
        let Some(flags) = option.strip_prefix(b"-").filter(|flags| !flags.is_empty()) else {
            break;
        };
        if !flags.iter().all(|&flag| flag == b'S') {
            diagnostic(b"umask", option, b"invalid option");
            return 2;
        }
        symbolic = true;
        operand = args.next();
    }
    if args.next().is_some() {
        diagnostic(b"umask", b"", b"usage: umask [-S] [mask]");
        return 2;
    }

    let result = if let Some(mode) = operand {
        let mask = if mode.first().is_some_and(u8::is_ascii_digit) {
            Ok(octal_mask(mode))
        } else {
            current_mask().map(|mask| symbolic_mask(mode, mask))
        };
        match mask {
            Ok(Some(mask)) => dcpu32_user::umask(mask).map(|_| ()),
            Ok(None) => {
                diagnostic(b"umask", mode, b"invalid mask");
                return 2;
            }
            Err(error) => Err(error),
        }
    } else {
        current_mask().and_then(|mask| write_all(1, display(mask, symbolic, &mut [0; 18])))
    };
    if result.is_err() {
        diagnostic(b"umask", b"", b"operation failed");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbolic_operations_follow_clause_order() {
        assert_eq!(symbolic_mask(b"a=rx,ug+w", 0o777), Some(0o002));
        assert_eq!(symbolic_mask(b"u=rw,g=u,o=g-w", 0o777), Some(0o113));
        assert_eq!(symbolic_mask(b"-w", 0o002), Some(0o222));
        assert_eq!(symbolic_mask(b"+w", 0o222), Some(0o000));
        assert_eq!(symbolic_mask(b"a+X", 0o117), Some(0o117));
        assert_eq!(symbolic_mask(b"a-x+X", 0o116), Some(0o006));
    }

    #[test]
    fn rejects_invalid_masks() {
        for input in [b"".as_slice(), b"888", b"1000", b"012x", b"999999999999"] {
            assert_eq!(octal_mask(input), None);
        }
        for input in [b"".as_slice(), b"o", b"u+r,", b"u+gg", b"u+rwxg", b"a+D"] {
            assert_eq!(symbolic_mask(input, 0o022), None);
        }
    }

    #[test]
    fn both_output_formats_restore_any_permission_mask() {
        let mut out = [0; 18];
        for mask in 0..=PERMISSIONS {
            assert_eq!(octal_mask(&display(mask, false, &mut out)[..4]), Some(mask));
            let mode = display(mask, true, &mut out).strip_suffix(b"\n").unwrap();
            assert_eq!(symbolic_mask(mode, !mask & PERMISSIONS), Some(mask));
        }
    }
}
