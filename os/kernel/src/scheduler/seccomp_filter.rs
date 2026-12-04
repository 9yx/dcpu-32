//! Classic BPF over a seccomp_data record. Validation is performed at installation.
#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct Instruction {
    pub code: u16,
    pub jt: u8,
    pub jf: u8,
    pub k: u32,
}

impl Instruction {
    pub const EMPTY: Self = Self {
        code: 0,
        jt: 0,
        jf: 0,
        k: 0,
    };
    pub fn from_wire(bytes: &[u8]) -> Self {
        Self {
            code: u16::from_le_bytes([bytes[0], bytes[1]]),
            jt: bytes[2],
            jf: bytes[3],
            k: u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
        }
    }
}

pub(super) const MAX_INSNS: usize = 256;
const SCRATCH: usize = 16;
const UNREACHED: u32 = 1 << SCRATCH;

/// For each reachable PC, intersect the initialized scratch slots of every
/// predecessor. All successors have greater indices so one pass suffices.
pub(super) fn valid(program: &[Instruction]) -> bool {
    if program.is_empty()
        || program.len() > MAX_INSNS
        || !matches!(program.last().unwrap().code, 0x06 | 0x16)
    {
        return false;
    }
    let mut initialized = [UNREACHED; MAX_INSNS];
    initialized[0] = 0;
    for (pc, insn) in program.iter().enumerate() {
        let mut state = initialized[pc];
        let k = insn.k;
        let mut successors = [0u32; 2];
        let mut count = 1;
        match insn.code {
            0x06 | 0x16 => count = 0, // RET K / RET A
            0x00 | 0x01 | 0x80 | 0x81 | 0x07 | 0x87 | 0x84 => (),
            0x20 if k.is_multiple_of(4) && k < 64 => (),
            0x60 | 0x61 if k < SCRATCH as u32 && (state == UNREACHED || state & (1 << k) != 0) => {
                ()
            }
            0x02 | 0x03 if k < SCRATCH as u32 => {
                if state != UNREACHED {
                    state |= 1 << k;
                }
            }
            0x05 => successors[0] = k,
            0x15 | 0x1d | 0x25 | 0x2d | 0x35 | 0x3d | 0x45 | 0x4d => {
                successors = [u32::from(insn.jt), u32::from(insn.jf)];
                count = 2;
            }
            0x34 | 0x94 if k != 0 => (),
            0x64 | 0x74 if k < 32 => (),
            0x04 | 0x0c | 0x14 | 0x1c | 0x24 | 0x2c | 0x3c | 0x44 | 0x4c | 0x54 | 0x5c | 0x6c
            | 0x7c | 0x9c | 0xa4 | 0xac => (),
            _ => return false,
        }
        for &offset in &successors[..count] {
            if offset as usize >= program.len() - pc - 1 {
                return false;
            }
            if state != UNREACHED {
                let target = &mut initialized[pc + 1 + offset as usize];
                *target = if *target == UNREACHED {
                    state
                } else {
                    *target & state
                };
            }
        }
    }
    true
}

pub(super) fn evaluate(program: &[Instruction], data: &[u32; 16]) -> u32 {
    let (mut a, mut x) = (0u32, 0u32);
    let mut mem = [0; SCRATCH];
    let mut pc = 0;
    while let Some(insn) = program.get(pc) {
        pc += 1;
        let k = insn.k;
        let source = if insn.code & 8 == 0 { k } else { x };
        match insn.code {
            0x06 => return k,
            0x16 => return a,
            0x00 => a = k,
            0x01 => x = k,
            0x20 => a = data[(k / 4) as usize],
            0x60 => a = mem[k as usize],
            0x61 => x = mem[k as usize],
            0x80 => a = 64,
            0x81 => x = 64,
            0x02 => mem[k as usize] = a,
            0x03 => mem[k as usize] = x,
            0x07 => x = a,
            0x87 => a = x,
            0x84 => a = a.wrapping_neg(),
            0x04 | 0x0c => a = a.wrapping_add(source),
            0x14 | 0x1c => a = a.wrapping_sub(source),
            0x24 | 0x2c => a = a.wrapping_mul(source),
            0x34 | 0x3c => {
                if source == 0 {
                    return 0;
                }
                a /= source;
            }
            0x94 | 0x9c => {
                if source == 0 {
                    return 0;
                }
                a %= source;
            }
            0x44 | 0x4c => a |= source,
            0x54 | 0x5c => a &= source,
            0x64 | 0x6c => a = a.wrapping_shl(source),
            0x74 | 0x7c => a = a.wrapping_shr(source),
            0xa4 | 0xac => a ^= source,
            0x05 => pc += k as usize,
            code => {
                let yes = match code & 0xf0 {
                    0x10 => a == source,
                    0x20 => a > source,
                    0x30 => a >= source,
                    0x40 => a & source != 0,
                    _ => return 0,
                };
                pc += usize::from(if yes { insn.jt } else { insn.jf });
            }
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    fn op(code: u16, k: u32) -> Instruction {
        Instruction {
            code,
            k,
            ..Instruction::EMPTY
        }
    }
    #[test]
    fn only_initialized_scratch_can_be_read_after_a_join() {
        let mut p = [
            op(0x20, 0),
            Instruction {
                jf: 1,
                ..op(0x15, 17)
            },
            op(0x02, 0),
            op(0x60, 0),
            op(0x16, 0),
        ];
        assert!(!valid(&p));
        p[1].jf = 0;
        assert!(valid(&p));
        assert_eq!(evaluate(&p, &[17; 16]), 17);
    }
    #[test]
    fn validates_alignment_targets_and_constant_divisors_at_install_time() {
        for invalid in [
            op(0x20, 1),
            op(0x20, 64),
            op(0x05, u32::MAX),
            op(0x34, 0),
            op(0x02, 16),
        ] {
            assert!(!valid(&[invalid, op(0x06, 0)]));
        }
    }
}
