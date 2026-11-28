//! Static lowering of one linked RV32IM instruction. Original code addresses
//! remain jump slots; pc-relative values and links always use those addresses.
use dcpu32::isa::Op;

const ZERO: u32 = 12;
const TP: u32 = 13;
const S1: u32 = 8;
const S2: u32 = 9;
const RESULT: u32 = 10;

fn resident(rv: u32) -> Option<u32> {
    match rv {
        0 => Some(ZERO),
        1 => Some(14),
        2 => Some(15),
        5 => Some(6),
        6 => Some(7),
        10..=15 => Some(rv - 10),
        17 => Some(11),
        _ => None,
    }
}

fn reg(op: Op, d: u32, a: u32, b: u32) -> u32 {
    ((op as u32) << 26) | (d << 22) | (a << 18) | (b << 14)
}

fn imm(op: Op, d: u32, a: u32, value: u32) -> u32 {
    reg(op, d, a, 0) | (value & 0x3ffff)
}

fn sx(value: u32, bits: u32) -> u32 {
    (((value << (32 - bits)) as i32) >> (32 - bits)) as u32
}

/// Encode one fixed-size jump slot. Displacement is relative to the next
/// native instruction and may wrap around the 32-bit address-space boundary.
pub(crate) fn jump(from: u32, to: u32) -> Result<u32, String> {
    let delta = to.wrapping_sub(from.wrapping_add(4)) as i32;
    if (from | to) & 3 != 0 || !(-(1 << 27)..(1 << 27)).contains(&delta) {
        return Err(format!(
            "DCPU jump from {from:#010x} to {to:#010x} is unaligned or out of range"
        ));
    }
    Ok(((Op::Jmp as u32) << 26) | ((delta as u32 >> 2) & 0x3ff_ffff))
}

struct Body {
    words: Vec<u32>,
    address: u32,
}

impl Body {
    fn emit(&mut self, word: u32) {
        self.words.push(word);
        self.address = self.address.wrapping_add(4);
    }

    fn constant(&mut self, d: u32, value: u32) {
        if d == ZERO {
            return;
        }
        if sx(value, 18) == value {
            self.emit(imm(Op::Addi, d, ZERO, value));
        } else {
            self.emit(((Op::Lui as u32) << 26) | (d << 22) | (value >> 10));
            if value & 1023 != 0 {
                self.emit(imm(Op::Ori, d, d, value & 1023));
            }
        }
    }

    fn read(&mut self, rv: u32, scratch: u32) -> u32 {
        if let Some(r) = resident(rv) {
            r
        } else {
            self.emit(imm(Op::Ldw, scratch, TP, 4 * rv));
            scratch
        }
    }

    fn store_result(&mut self, rd: u32, result: u32) {
        if resident(rd).is_none() {
            self.emit(imm(Op::Stw, result, TP, 4 * rd));
        }
    }

    fn transfer(&mut self, to: u32) {
        if let Ok(word) = jump(self.address, to) {
            self.emit(word);
        } else {
            // Also lets hardware raise AlignFetch on a taken misaligned target.
            self.constant(S1, to);
            self.emit(imm(Op::Jalr, ZERO, S1, 0));
        }
    }
}

pub(crate) fn lower(word: u32, pc: u32, body_pc: u32) -> Result<Vec<u32>, String> {
    if (pc | body_pc) & 3 != 0 {
        return Err("RV32IM instruction and native body require 4-byte alignment".into());
    }
    let mut body = Body {
        words: Vec::new(),
        address: body_pc,
    };
    let rd = (word >> 7) & 31;
    let rs1 = (word >> 15) & 31;
    let rs2 = (word >> 20) & 31;
    let f3 = (word >> 12) & 7;
    let f7 = word >> 25;
    let i = sx(word >> 20, 12);
    let d = resident(rd).unwrap_or(RESULT);
    let next = pc.wrapping_add(4);
    let unsupported = || format!("unsupported RV32IM encoding {word:#010x} at {pc:#010x}");

    match word & 0x7f {
        0x37 | 0x17 => {
            let base: u32 = if word & 0x7f == 0x17 { pc } else { 0 };
            body.constant(d, base.wrapping_add(word & 0xfffff000));
            body.store_result(rd, d);
        }
        0x03 => {
            let op = match f3 {
                0 => Op::Ldbs,
                1 => Op::Ldhs,
                2 => Op::Ldw,
                4 => Op::Ldbu,
                5 => Op::Ldhu,
                _ => return Err(unsupported()),
            };
            let a = body.read(rs1, S1);
            body.emit(imm(op, d, a, i));
            body.store_result(rd, d);
        }
        0x23 => {
            let op = match f3 {
                0 => Op::Stb,
                1 => Op::Sth,
                2 => Op::Stw,
                _ => return Err(unsupported()),
            };
            let a = body.read(rs1, S1);
            let b = body.read(rs2, S2);
            let offset = sx((f7 << 5) | rd, 12);
            body.emit(imm(op, b, a, offset));
        }
        0x13 => {
            let a = body.read(rs1, S1);
            let immediate_op = match f3 {
                0 => Some(Op::Addi),
                4 if i <= 0x7ff => Some(Op::Xori),
                6 if i <= 0x7ff => Some(Op::Ori),
                7 if i <= 0x7ff => Some(Op::Andi),
                _ => None,
            };
            if let Some(op) = immediate_op {
                body.emit(imm(op, d, a, i));
            } else {
                let (op, value) = match f3 {
                    1 if f7 == 0 => (Op::Shl, rs2),
                    2 => (Op::Slts, i),
                    3 => (Op::Sltu, i),
                    4 => (Op::Xor, i),
                    5 if f7 == 0 => (Op::Shr, rs2),
                    5 if f7 == 0x20 => (Op::Asr, rs2),
                    6 => (Op::Bor, i),
                    7 => (Op::And, i),
                    _ => return Err(unsupported()),
                };
                body.constant(S2, value);
                body.emit(reg(op, d, a, S2));
            }
            body.store_result(rd, d);
        }
        0x33 => {
            let a = body.read(rs1, S1);
            let b = body.read(rs2, S2);
            if (f7, f3) == (1, 2) {
                // high(signed(a)*unsigned(b)) = high(unsigned(a)*b) - (a<0 ? b : 0).
                body.emit(reg(Op::Mulhu, RESULT, a, b));
                body.emit(reg(Op::Slts, S1, a, ZERO));
                body.emit(reg(Op::Sub, S1, ZERO, S1));
                body.emit(reg(Op::And, S1, S1, b));
                body.emit(reg(Op::Sub, d, RESULT, S1));
            } else {
                let op = match (f7, f3) {
                    (0, 0) => Op::Add,
                    (0x20, 0) => Op::Sub,
                    (0, 1) => Op::Shl,
                    (0, 2) => Op::Slts,
                    (0, 3) => Op::Sltu,
                    (0, 4) => Op::Xor,
                    (0, 5) => Op::Shr,
                    (0x20, 5) => Op::Asr,
                    (0, 6) => Op::Bor,
                    (0, 7) => Op::And,
                    (1, 0) => Op::Mul,
                    (1, 1) => Op::Mulhs,
                    (1, 3) => Op::Mulhu,
                    (1, 4) => Op::Divs,
                    (1, 5) => Op::Divu,
                    (1, 6) => Op::Rems,
                    (1, 7) => Op::Remu,
                    _ => return Err(unsupported()),
                };
                body.emit(reg(op, d, a, b));
            }
            body.store_result(rd, d);
        }
        0x63 => {
            let inverse = match f3 {
                0 => Op::Bne,
                1 => Op::Beq,
                4 => Op::Bges,
                5 => Op::Blts,
                6 => Op::Bgeu,
                7 => Op::Bltu,
                _ => return Err(unsupported()),
            };
            let a = body.read(rs1, S1);
            let b = body.read(rs2, S2);
            let offset = sx(
                ((word >> 31) << 12) | ((rd & 1) << 11) | ((f7 & 63) << 5) | (rd & 30),
                13,
            );
            // Keep the sequential transfer last so adjacent blocks can fall through.
            let branch = body.words.len();
            body.emit(0);
            body.transfer(pc.wrapping_add(offset));
            let taken_size = body.words.len() - branch - 1;
            body.words[branch] = imm(inverse, a, b, taken_size as u32);
        }
        0x6f => {
            let offset = sx(
                ((word >> 31) << 20)
                    | (word & 0xff000)
                    | ((rs2 & 1) << 11)
                    | ((word >> 20) & 0x7fe),
                21,
            );
            let target = pc.wrapping_add(offset);
            if target & 3 == 0 {
                body.constant(d, next);
                body.store_result(rd, d);
            }
            body.transfer(target);
            return Ok(body.words);
        }
        0x67 if f3 == 0 => {
            let a = body.read(rs1, S1);
            body.emit(imm(Op::Addi, S1, a, i));
            body.emit(imm(Op::Andi, S2, S1, 1));
            body.emit(reg(Op::Sub, S1, S1, S2));
            if rd != 0 {
                // Misaligned targets must fault before changing even a spilled link register.
                body.emit(imm(Op::Andi, S2, S1, 2));
                body.emit(imm(Op::Beq, S2, ZERO, 1));
                body.emit(imm(Op::Jalr, ZERO, S1, 0));
                body.constant(d, next);
                body.store_result(rd, d);
            }
            body.emit(imm(Op::Jalr, ZERO, S1, 0));
            return Ok(body.words);
        }
        0x0f if f3 == 0 => body.emit(reg(Op::Fence, 0, 0, 0)),
        0x73 if word == 0x00000073 => body.emit(reg(Op::Sys, 0, 0, 0)),
        // EBREAK and assembler UNIMP encodings stop at a DCPU illegal-instruction trap.
        _ if matches!(word, 0 | 0xc0001073 | 0x00100073) => {
            body.emit(u32::MAX);
            return Ok(body.words);
        }
        _ => return Err(unsupported()),
    }
    body.transfer(next);
    Ok(body.words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32::board::Board;
    use dcpu32::cpu::RunState;
    use dcpu32::ports::{Bus, Mode, Width};
    use dcpu32::runtime::Machine;

    const RV_PC: u32 = 0x800;
    const NATIVE_PC: u32 = 0x200;
    const SPILLS: u32 = 0x2000;

    fn rv_r(f7: u32, f3: u32, rd: u32, a: u32, b: u32) -> u32 {
        (f7 << 25) | (b << 20) | (a << 15) | (f3 << 12) | (rd << 7) | 0x33
    }

    fn execute(word: u32, initial: &[(u32, u32)]) -> Machine<Board> {
        let code = lower(word, RV_PC, NATIVE_PC).unwrap();
        let mut m = Machine::new(Board::new(16 << 20, &[]).unwrap(), true);
        m.cpu.state.pc = NATIVE_PC;
        m.cpu.state.set_reg(TP as u8, SPILLS);
        for (i, instr) in code.iter().enumerate() {
            m.bus
                .write(NATIVE_PC + 4 * i as u32, Width::Word, *instr, Mode::Kernel)
                .unwrap();
        }
        for &(r, value) in initial {
            if let Some(native) = resident(r) {
                m.cpu.state.set_reg(native as u8, value);
            } else {
                m.bus
                    .write(SPILLS + 4 * r, Width::Word, value, Mode::Kernel)
                    .unwrap();
            }
        }
        for _ in 0..code.len() {
            if m.cpu.state.run != RunState::Running
                || !(NATIVE_PC..NATIVE_PC + 4 * code.len() as u32).contains(&m.cpu.state.pc)
            {
                break;
            }
            m.step();
        }
        m
    }

    fn read_reg(m: &Machine<Board>, r: u32) -> u32 {
        resident(r).map_or_else(
            || m.bus.ram_word(SPILLS + 4 * r).unwrap(),
            |i| m.cpu.state.reg(i as u8),
        )
    }

    #[test]
    fn arithmetic_aliases_and_spills() {
        for (f7, f3, a, b, expected) in [
            (0, 0, u32::MAX, 2, 1),
            (0x20, 0, 0, 1, u32::MAX),
            (1, 1, u32::MAX, u32::MAX, 0),
            (1, 2, u32::MAX, u32::MAX, u32::MAX),
            (1, 2, 0x80000000, u32::MAX, 0x80000000),
            (1, 2, 0x7fffffff, u32::MAX, 0x7ffffffe),
            (1, 3, u32::MAX, u32::MAX, u32::MAX - 1),
            (1, 4, 0x80000000, u32::MAX, 0x80000000),
            (1, 6, 0x80000000, u32::MAX, 0),
            (1, 7, 19, 0, 19),
            (1, 5, 19, 0, u32::MAX),
            (0x20, 5, 0x80000000, 63, u32::MAX),
        ] {
            for (rd, a_reg, b_reg) in [(10, 10, 11), (11, 10, 11), (7, 7, 31), (31, 7, 31)] {
                let m = execute(rv_r(f7, f3, rd, a_reg, b_reg), &[(a_reg, a), (b_reg, b)]);
                assert_eq!(read_reg(&m, rd), expected);
                assert_eq!(m.cpu.state.pc, RV_PC + 4);
            }
        }
    }

    #[test]
    fn jalr_snapshots_base_masks_bit_zero_and_validates_before_link() {
        let jalr = (7 << 15) | (7 << 7) | 0x67;
        let ok = execute(jalr, &[(7, 0x1041)]);
        assert_eq!(ok.cpu.state.pc, 0x1040);
        assert_eq!(read_reg(&ok, 7), RV_PC + 4);
        let fault = execute(jalr, &[(7, 0x1043)]);
        assert_eq!(fault.cpu.state.cause, 4);
        assert_eq!(fault.cpu.state.badaddr, 0x1042);
        assert_eq!(read_reg(&fault, 7), 0x1043);
    }

    #[test]
    fn original_pc_and_conditional_target_faults() {
        let auipc = execute(0xfffff097, &[]);
        assert_eq!(read_reg(&auipc, 1), RV_PC.wrapping_sub(0x1000));
        // JAL x1,-4, BEQ x1,x2,+2, and JAL x1,+2.
        let jal = execute(0xffdff0ef, &[]);
        assert_eq!(
            (jal.cpu.state.pc, read_reg(&jal, 1)),
            (RV_PC - 4, RV_PC + 4)
        );
        let fall = execute(0x00208163, &[(1, 3), (2, 4)]);
        assert_eq!(fall.cpu.state.pc, RV_PC + 4);
        assert_eq!(execute(0x00208163, &[]).cpu.state.badaddr, RV_PC + 2);
        let bad_jal = execute(0x002000ef, &[(1, 19)]);
        assert_eq!(
            (bad_jal.cpu.state.badaddr, read_reg(&bad_jal, 1)),
            (RV_PC + 2, 19)
        );
    }

    #[test]
    fn logic_immediates_preserve_sign_extension() {
        for (f3, op, pos, neg) in [
            (4, Op::Xori, 0xffff_fff1, 0x11),
            (6, Op::Ori, 0xffff_fff1, 0xffff_fff1),
            (7, Op::Andi, 0, 0xffff_ffe0),
        ] {
            // xori/ori/andi a0,a0,{1,-31}
            let base = (10 << 15) | (f3 << 12) | (10 << 7) | 0x13;
            let short = lower((1 << 20) | base, RV_PC, NATIVE_PC).unwrap();
            assert_eq!(short.len(), 2);
            assert_eq!(dcpu32::isa::decode(short[0]).unwrap().op, op);
            assert_eq!(
                read_reg(&execute((1 << 20) | base, &[(10, 0xffff_fff0)]), 10),
                pos
            );
            assert_eq!(
                read_reg(&execute((0xfe1 << 20) | base, &[(10, 0xffff_fff0)]), 10),
                neg
            );
        }
    }

    #[test]
    fn encoding_boundaries_and_extensions() {
        assert!(jump(0xffff_fffc, 0).is_ok());
        assert!(jump(0, 1 << 27).is_ok());
        assert!(jump(0, (1 << 27) + 4).is_err());
        assert!(jump(2, 4).is_err());
        for word in [0x0000002f, 0x0000100f, 0x00001073, 0x02001013, 0x00000001] {
            assert!(lower(word, 0, 0).is_err());
        }
        assert_eq!(lower(0, 0, 4).unwrap(), [u32::MAX]);
        // The inverse branch must skip the entire long taken-target transfer.
        let far = lower(0x00000463, 0, 0x40000000).unwrap();
        assert_eq!(dcpu32::isa::decode(far[0]).unwrap().imm, 2);
    }
}
