//! Instruction encoding and side-effect-free integer semantics.

macro_rules! opcodes {
    ($($name:ident),+ $(,)?) => {
        #[repr(u8)]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Op { $($name),+ }

        impl Op {
            const ALL: &'static [Op] = &[$(Op::$name),+];

            pub fn parse(name: &str) -> Option<Self> {
                $(if name.eq_ignore_ascii_case(stringify!($name)) { return Some(Op::$name); })+
                None
            }
        }
    };
}

// The order is the v1 opcode numbering, starting at zero.
opcodes!(
    Nop, Add, Sub, Mul, Mulhu, Mulhs, Divu, Divs, Remu, Rems, And, Bor, Xor, Shl, Shr, Asr, Sltu,
    Slts, Addi, Andi, Ori, Xori, Lui, Auipc, Ldbu, Ldbs, Ldhu, Ldhs, Ldw, Stb, Sth, Stw, Beq, Bne,
    Bltu, Bgeu, Blts, Bges, Jmp, Call, Jalr, Cas, Fence, Fencei, Sys, Csrr, Csrw, Eret, Tlbi, Wfi,
    Halt,
);

#[derive(Clone, Copy)]
pub enum Format {
    R,
    I,
    U,
    J,
    Z,
}

impl Op {
    pub fn format(self) -> Format {
        use Op::*;
        match self {
            Add | Sub | Mul | Mulhu | Mulhs | Divu | Divs | Remu | Rems | And | Bor | Xor | Shl
            | Shr | Asr | Sltu | Slts | Cas => Format::R,
            Lui | Auipc => Format::U,
            Jmp | Call => Format::J,
            Nop | Fence | Fencei | Sys | Eret | Tlbi | Wfi | Halt => Format::Z,
            Addi | Andi | Ori | Xori | Ldbu | Ldbs | Ldhu | Ldhs | Ldw | Stb | Sth | Stw | Beq
            | Bne | Bltu | Bgeu | Blts | Bges | Jalr | Csrr | Csrw => Format::I,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Instruction {
    pub op: Op,
    pub d: u8,
    pub a: u8,
    pub b: u8,
    /// Raw immediate field. Unused fields are zero.
    pub imm: u32,
}

/// Decode the numeric value of a little-endian instruction word.
pub fn decode(word: u32) -> Option<Instruction> {
    let op = *Op::ALL.get((word >> 26) as usize)?;
    let d = ((word >> 22) & 15) as u8;
    let a = ((word >> 18) & 15) as u8;
    let (d, a, b, imm) = match op.format() {
        Format::R if word & 0x3fff == 0 => (d, a, ((word >> 14) & 15) as u8, 0),
        Format::I if a == 0 || !matches!(op, Op::Csrr | Op::Csrw) => (d, a, 0, word & 0x3ffff),
        Format::U => (d, 0, 0, word & 0x3fffff),
        Format::J => (0, 0, 0, word & 0x3ffffff),
        Format::Z if word & 0x3ffffff == 0 => (0, 0, 0, 0),
        _ => return None,
    };
    Some(Instruction { op, d, a, b, imm })
}

impl Instruction {
    /// Evaluate a decoded register/immediate arithmetic instruction.
    #[inline]
    pub fn alu(self, pc: u32, x: u32, y: u32) -> Option<u32> {
        use Op::*;
        Some(match self.op {
            Add => x.wrapping_add(y),
            Sub => x.wrapping_sub(y),
            Mul => x.wrapping_mul(y),
            Mulhu => ((u64::from(x) * u64::from(y)) >> 32) as u32,
            Mulhs => ((i64::from(x as i32) * i64::from(y as i32)) >> 32) as u32,
            Divu => x.checked_div(y).unwrap_or(u32::MAX),
            Divs => {
                if y == 0 {
                    u32::MAX
                } else {
                    (x as i32).wrapping_div(y as i32) as u32
                }
            }
            Remu => x.checked_rem(y).unwrap_or(x),
            Rems => {
                if y == 0 {
                    x
                } else {
                    (x as i32).wrapping_rem(y as i32) as u32
                }
            }
            And => x & y,
            Bor => x | y,
            Xor => x ^ y,
            Shl => x.wrapping_shl(y),
            Shr => x.wrapping_shr(y),
            Asr => (x as i32).wrapping_shr(y) as u32,
            Sltu => u32::from(x < y),
            Slts => u32::from((x as i32) < (y as i32)),
            Addi => x.wrapping_add(sign_extend(self.imm, 18)),
            Andi => x & self.imm,
            Ori => x | self.imm,
            Xori => x ^ self.imm,
            Lui => self.imm << 10,
            Auipc => pc.wrapping_add(self.imm << 10),
            _ => return None,
        })
    }
}

pub(crate) fn sign_extend(value: u32, bits: u32) -> u32 {
    (((value << (32 - bits)) as i32) >> (32 - bits)) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn valid_headers_and_reserved_bits() {
        for op in 0..64 {
            assert_eq!(decode(op << 26).is_some(), op <= 0x32);
        }
        for bit in 0..14 {
            assert!(decode((0x29 << 26) | (1 << bit)).is_none());
        }
        for bit in 0..26 {
            assert!(decode((0x32 << 26) | (1 << bit)).is_none());
        }
        for bit in 18..22 {
            assert!(decode((0x2d << 26) | (1 << bit)).is_none());
            assert!(decode((0x2e << 26) | (1 << bit)).is_none());
        }
        assert_eq!(
            decode(0x4833ffff),
            Some(Instruction {
                op: Op::Addi,
                d: 0,
                a: 12,
                b: 0,
                imm: 0x3ffff
            })
        );
    }

    #[test]
    fn arithmetic_edges() {
        use Op::*;
        let cases = [
            (Add, u32::MAX, 1, 0),
            (Sub, 0, 1, u32::MAX),
            (Mulhs, u32::MAX, 2, u32::MAX),
            (Mulhu, u32::MAX, 2, 1),
            (Divs, 0x80000000, u32::MAX, 0x80000000),
            (Rems, 0x80000000, u32::MAX, 0),
            (Divs, 7, 0, u32::MAX),
            (Divu, 7, 0, u32::MAX),
            (Rems, 7, 0, 7),
            (Remu, 7, 0, 7),
            (Asr, 0x80000000, 63, u32::MAX),
            (Shr, 0x80000000, 63, 1),
            (Shl, 1, 32, 1),
            (Slts, u32::MAX, 0, 1),
            (Sltu, u32::MAX, 0, 0),
            (Addi, 1, 0, 0),
            (Andi, u32::MAX, 0, 0x3ffff),
        ];
        for (op, x, y, expected) in cases {
            let instr = Instruction {
                op,
                d: 0,
                a: 0,
                b: 0,
                imm: 0x3ffff,
            };
            assert_eq!(instr.alu(0, x, y), Some(expected), "{op:?}");
        }
    }
}
