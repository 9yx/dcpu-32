//! Two-pass assembler for flat DCPU-32 v1 byte images.

use dcpu32_domain::isa::{Format, Op};
use std::collections::HashMap;

type Labels<'a> = HashMap<&'a str, u32>;
type Error = String;

const MAX_IMAGE: usize = 1 << 30; // Maximum RAM of a v1 board.
const REGISTERS: [&str; 16] = [
    "A", "B", "C", "X", "Y", "Z", "I", "J", "R8", "R9", "R10", "EX", "ZERO", "TP", "L", "SP",
];
const CSRS: [&str; 11] = [
    "STATUS", "TVEC", "EPC", "ESTATUS", "CAUSE", "BADADDR", "PTBR", "ASID", "USP", "IP", "KSP",
];

fn reg(name: &str) -> Result<u32, Error> {
    if let Some(i) = REGISTERS.iter().position(|r| name.eq_ignore_ascii_case(r)) {
        return Ok(i as u32);
    }
    if let Some(index) = name
        .strip_prefix(['R', 'r'])
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<u32>().ok())
    {
        if index < 16 {
            return Ok(index);
        }
    }
    Err(format!("unknown register {name:?}"))
}

fn number(s: &str) -> Result<i64, Error> {
    let negative = s.starts_with('-');
    let magnitude = s.strip_prefix(['-', '+']).unwrap_or(s);
    let (radix, digits) = if let Some(t) = magnitude
        .strip_prefix("0x")
        .or_else(|| magnitude.strip_prefix("0X"))
    {
        (16, t)
    } else if let Some(t) = magnitude
        .strip_prefix("0b")
        .or_else(|| magnitude.strip_prefix("0B"))
    {
        (2, t)
    } else {
        (10, magnitude)
    };
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii() && c.is_digit(radix)) {
        return Err(format!("invalid number {s:?}"));
    }
    let n = i64::from_str_radix(digits, radix).map_err(|_| format!("number out of range {s:?}"))?;
    Ok(if negative { -n } else { n })
}

fn identifier(s: &str) -> bool {
    let mut chars = s.bytes();
    matches!(chars.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
        && chars.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

fn value(token: &str, labels: &Labels<'_>) -> Result<i64, Error> {
    if identifier(token) {
        labels
            .get(token)
            .map(|v| *v as i64)
            .ok_or_else(|| format!("undefined label {token:?}"))
    } else {
        number(token)
    }
}

fn field(n: i64, bits: u32, signed: bool) -> Result<u32, Error> {
    let (min, max) = if signed {
        (-(1i64 << (bits - 1)), (1i64 << (bits - 1)) - 1)
    } else {
        (0, (1i64 << bits) - 1)
    };
    if !(min..=max).contains(&n) {
        return Err(format!("{n} outside {min}..{max}"));
    }
    Ok((n as u32) & u32::MAX.wrapping_shr(32 - bits))
}

/// A label with an optional byte addend represents a 32-bit address.
fn symbol_address(token: &str, labels: &Labels<'_>) -> Result<Option<u32>, Error> {
    let split = token.find(['+', '-']).unwrap_or(token.len());
    let name = token[..split].trim_end();
    if !identifier(name) {
        return Ok(None);
    }
    let base = *labels.get(name).ok_or_else(|| format!("undefined label {name:?}"))?;
    let suffix = &token[split..];
    if suffix.is_empty() {
        return Ok(Some(base));
    }
    let magnitude = suffix[1..].trim_start();
    if magnitude.starts_with(['+', '-']) {
        return Err(format!("expected unsigned byte offset in {token:?}"));
    }
    let offset = u32::try_from(number(magnitude)?)
        .map_err(|_| format!("address offset outside 32 bits in {token:?}"))?;
    Ok(Some(if suffix.starts_with('-') {
        base.wrapping_sub(offset)
    } else {
        base.wrapping_add(offset)
    }))
}

fn data_value(token: &str, bits: u32, labels: &Labels<'_>) -> Result<u32, Error> {
    if let Some(address) = symbol_address(token, labels)? {
        return field(i64::from(address), bits, false);
    }
    let n = number(token)?;
    field(n, bits, n < 0)
}

fn displacement(token: &str, pc: u64, bits: u32, labels: &Labels<'_>) -> Result<u32, Error> {
    if let Some(target) = symbol_address(token, labels)? {
        let n = target.wrapping_sub((pc as u32).wrapping_add(4)) as i32;
        if n % 4 != 0 {
            return Err(format!("unaligned branch target {token:?}"));
        }
        return field(i64::from(n / 4), bits, true);
    }
    field(number(token)?, bits, true)
}

fn memory(s: &str, labels: &Labels<'_>) -> Result<(u32, u32), Error> {
    let inner = s
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| format!("expected [register+offset], found {s:?}"))?
        .trim();
    if let Some(i) = inner.find(['+', '-']) {
        let offset_token = inner[i + 1..].trim();
        if offset_token.starts_with(['-', '+']) {
            return Err(format!("use one sign in {s:?}"));
        }
        let offset = value(offset_token, labels)?;
        let signed = if inner.as_bytes()[i] == b'-' {
            -offset
        } else {
            offset
        };
        Ok((reg(inner[..i].trim())?, field(signed, 18, true)?))
    } else {
        Ok((reg(inner)?, 0))
    }
}

fn csr(name: &str) -> Result<u32, Error> {
    if let Some(index) = CSRS.iter().position(|s| name.eq_ignore_ascii_case(s)) {
        return Ok(index as u32);
    }
    // A numeric CSR may intentionally exercise reserved-number traps.
    field(number(name)?, 18, false)
}

struct Line<'a> {
    name: String,
    args: Vec<&'a str>,
    number: usize,
    pc: u64,
    size: usize,
}

impl Line<'_> {
    fn arity(&self, n: usize) -> Result<(), Error> {
        if self.args.len() == n {
            Ok(())
        } else {
            Err(format!(
                "{} requires {n} operands, got {}",
                self.name,
                self.args.len()
            ))
        }
    }

    fn size_at(&self) -> Result<usize, Error> {
        match self.name.as_str() {
            ".BYTE" | ".WORD" => {
                if self.args.is_empty() {
                    return Err(format!("{} requires data", self.name));
                }
                let width = if self.name == ".BYTE" { 1 } else { 4 };
                self.args
                    .len()
                    .checked_mul(width)
                    .ok_or_else(|| "image too large".into())
            }
            ".SPACE" | ".ALIGN" | ".ORG" => {
                self.arity(1)?;
                let n = usize::try_from(number(self.args[0])?)
                    .map_err(|_| "invalid negative or oversized directive argument")?;
                match self.name.as_str() {
                    ".SPACE" => Ok(n),
                    ".ORG" => {
                        let addr = u32::try_from(n).map_err(|_| ".org requires a u32 address")?;
                        u64::from(addr)
                            .checked_sub(self.pc)
                            .map(|gap| gap as usize)
                            .ok_or_else(|| ".org moves backwards".into())
                    }
                    _ if n.is_power_of_two() && n <= MAX_IMAGE => {
                        Ok((n as u64).wrapping_sub(self.pc) as usize & (n - 1))
                    }
                    _ => Err(".align requires a positive power of two within board RAM".into()),
                }
            }
            _ if !self.pc.is_multiple_of(4) => Err("instruction address is unaligned".into()),
            "LI" | "LA" => Ok(8),
            _ => Ok(4),
        }
    }

    fn encode(&self, labels: &Labels<'_>, out: &mut Vec<u8>) -> Result<(), Error> {
        let args = &self.args;
        match self.name.as_str() {
            ".BYTE" => {
                for arg in args {
                    out.push(data_value(arg, 8, labels)? as u8);
                }
            }
            ".WORD" => {
                for arg in args {
                    out.extend(data_value(arg, 32, labels)?.to_le_bytes());
                }
            }
            ".SPACE" | ".ALIGN" | ".ORG" => out.resize(out.len() + self.size, 0),
            "LI" | "LA" => {
                self.arity(2)?;
                let d = reg(args[0])?;
                let n = data_value(args[1], 32, labels)?;
                out.extend(pack(Op::Lui, d, 0, 0, n >> 10).to_le_bytes());
                out.extend(pack(Op::Ori, d, d, 0, n & 1023).to_le_bytes());
            }
            "SET" => {
                self.arity(2)?;
                out.extend(pack(Op::Bor, reg(args[0])?, reg(args[1])?, 12, 0).to_le_bytes());
            }
            "RET" => {
                self.arity(0)?;
                out.extend(pack(Op::Jalr, 12, 14, 0, 0).to_le_bytes());
            }
            _ => {
                let op = if self.name == "JSR" {
                    Op::Call
                } else {
                    Op::parse(&self.name)
                        .ok_or_else(|| format!("unknown mnemonic {:?}", self.name))?
                };
                out.extend(self.instruction(op, labels)?.to_le_bytes());
            }
        }
        Ok(())
    }

    fn instruction(&self, op: Op, labels: &Labels<'_>) -> Result<u32, Error> {
        use Op::*;
        let args = &self.args;
        let fields = match op.format() {
            Format::R => {
                self.arity(3)?;
                (reg(args[0])?, reg(args[1])?, reg(args[2])?, 0)
            }
            Format::I => match op {
                Csrr | Csrw => {
                    self.arity(2)?;
                    let (r, c) = if op == Csrr {
                        (args[0], args[1])
                    } else {
                        (args[1], args[0])
                    };
                    (reg(r)?, 0, 0, csr(c)?)
                }
                Ldbu | Ldbs | Ldhu | Ldhs | Ldw | Stb | Sth | Stw => {
                    self.arity(2)?;
                    let (base, offset) = memory(args[1], labels)?;
                    (reg(args[0])?, base, 0, offset)
                }
                _ => {
                    self.arity(3)?;
                    let imm = match op {
                        Beq | Bne | Bltu | Bgeu | Blts | Bges => {
                            displacement(args[2], self.pc, 18, labels)?
                        }
                        _ => field(value(args[2], labels)?, 18, matches!(op, Addi | Jalr))?,
                    };
                    (reg(args[0])?, reg(args[1])?, 0, imm)
                }
            },
            Format::J => {
                self.arity(1)?;
                (0, 0, 0, displacement(args[0], self.pc, 26, labels)?)
            }
            Format::U => {
                self.arity(2)?;
                (
                    reg(args[0])?,
                    0,
                    0,
                    field(value(args[1], labels)?, 22, false)?,
                )
            }
            Format::Z => {
                self.arity(0)?;
                (0, 0, 0, 0)
            }
        };
        Ok(pack(op, fields.0, fields.1, fields.2, fields.3))
    }
}

fn pack(op: Op, d: u32, a: u32, b: u32, imm: u32) -> u32 {
    (u32::from(op as u8) << 26) | (d << 22) | (a << 18) | (b << 14) | imm
}

/// Assemble source at byte address zero. Returns the complete image or a line-numbered error.
pub fn assemble(source: &str) -> Result<Vec<u8>, Error> {
    assemble_at(source, 0)
}

/// Assemble a compact image whose first byte will be mapped at `base`.
pub fn assemble_at(source: &str, base: u32) -> Result<Vec<u8>, Error> {
    let mut labels = Labels::new();
    let mut lines = Vec::new();
    let mut image_len = 0usize;
    for (index, raw) in source.lines().enumerate() {
        let line_no = index + 1;
        let pc = u64::from(base) + image_len as u64;
        let mut s = raw.split([';', '#']).next().unwrap_or("").trim();
        while let Some((label, rest)) = s.split_once(':') {
            let label = label.trim();
            if !identifier(label) {
                return Err(format!("line {line_no}: invalid label {label:?}"));
            }
            let address = u32::try_from(pc)
                .map_err(|_| format!("line {line_no}: label outside 32-bit address space"))?;
            if labels.insert(label, address).is_some() {
                return Err(format!("line {line_no}: duplicate label {label:?}"));
            }
            s = rest.trim();
        }
        if s.is_empty() {
            continue;
        }
        let (mnemonic, text) = s.split_once(char::is_whitespace).unwrap_or((s, ""));
        let args = if text.trim().is_empty() {
            vec![]
        } else {
            text.split(',').map(str::trim).collect()
        };
        let mut line = Line {
            name: mnemonic.to_ascii_uppercase(),
            args,
            number: line_no,
            pc,
            size: 0,
        };
        line.size = line.size_at().map_err(|e| format!("line {line_no}: {e}"))?;
        image_len = image_len
            .checked_add(line.size)
            .filter(|&n| n <= MAX_IMAGE)
            .ok_or_else(|| format!("line {line_no}: image exceeds board RAM limit"))?;
        if u64::from(base) + image_len as u64 > 1u64 << 32 {
            return Err(format!(
                "line {line_no}: image crosses 32-bit address space"
            ));
        }
        lines.push(line);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(image_len)
        .map_err(|e| format!("cannot allocate image: {e}"))?;
    for line in lines {
        line.encode(&labels, &mut out)
            .map_err(|e| format!("line {}: {e}", line.number))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_domain::isa::decode;

    fn words(text: &str) -> Vec<u32> {
        assemble(text)
            .unwrap()
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes(b.try_into().unwrap()))
            .collect()
    }

    #[test]
    fn normative_roms() {
        assert_eq!(
            words("ADDI A,ZERO,-1\nADDI B,ZERO,1\nADD C,A,B\nSLTU X,C,B\nHALT"),
            [0x4833ffff, 0x48700001, 0x04804000, 0x40c84000, 0xc8000000]
        );
        assert_eq!(words("ADDI Y,ZERO,0x200\nADDI A,ZERO,-1\nSTB A,[Y+1]\nLDBS C,[Y+1]\nLDBU X,[Y+1]\nBEQ C,A,end\nADDI B,ZERO,17\nend: HALT"),
            [0x49300200, 0x4833ffff, 0x74100001, 0x64900001, 0x60d00001, 0x80800001, 0x48700011, 0xc8000000]);
        assert_eq!(
            words("jsr f\nhalt\nf: addi b,zero,17\nret"),
            [0x9c000001, 0xc8000000, 0x48700011, 0xa3380000]
        );
    }

    #[test]
    fn all_instruction_forms_and_backward_branch() {
        let mut source = String::from("start:\n");
        for op in 0..=0x32 {
            let op = decode(op << 26).unwrap().op;
            let args = match op.format() {
                Format::R => "r15, L, TP",
                Format::U => "ex, 0x3fffff",
                Format::J => "start",
                Format::Z => "",
                Format::I => match op {
                    Op::Csrr => "R10, STATUS",
                    Op::Csrw => "KSP, r0",
                    Op::Ldbu
                    | Op::Ldbs
                    | Op::Ldhu
                    | Op::Ldhs
                    | Op::Ldw
                    | Op::Stb
                    | Op::Sth
                    | Op::Stw => "Y, [SP - 131072]",
                    _ => "B, ZERO, 7",
                },
            };
            source.push_str(&format!("{op:?} {args}\n"));
        }
        let image = words(&source);
        assert_eq!(image.len(), 0x33);
        for (index, raw) in image.into_iter().enumerate() {
            let ins = decode(raw).unwrap();
            assert_eq!(ins.op as usize, index);
            if ins.op == Op::Jmp {
                assert_eq!(ins.imm, (-(index as i32 + 1)) as u32 & 0x3ffffff);
            }
        }
    }

    #[test]
    fn labels_are_byte_addresses_and_li_has_fixed_length() {
        let image = assemble(
            ".byte 0xff,-1\n.align 4\nLA a, tail\nset b,a\n.space 2\n.org 20\ntail: .word tail, -1",
        )
        .unwrap();
        assert_eq!(&image[..4], &[255, 255, 0, 0]);
        assert_eq!(&image[4..12], &assemble("LUI A,0\nORI A,A,20").unwrap());
        assert_eq!(&image[12..16], &assemble("BOR B,A,ZERO").unwrap());
        assert_eq!(&image[16..], &[0, 0, 0, 0, 20, 0, 0, 0, 255, 255, 255, 255]);
    }

    #[test]
    fn label_addends_use_byte_addresses_and_wrap_at_word_size() {
        let source = "head: LA B,tail + 4\nJMP tail-4\nBEQ A,B,head+8\ntail: .word head-4";
        assert_eq!(assemble(source).unwrap(), assemble("LI B,20\nJMP 0\nBEQ A,B,-2\n.word -4").unwrap());
        assert_eq!(assemble("start: LI A,start+0xffffffff\n.byte start+1").unwrap(),
                   assemble("LI A,-1\n.byte 1").unwrap());
        assert_eq!(assemble_at("top: JMP top+4", 0xffff_fffc).unwrap(), assemble("JMP 0").unwrap());
        for invalid in ["JMP target+1", "LA A,target+-2", ".word target+0x100000000",
                        ".byte target-1", "JMP missing+4"] {
            assert!(assemble(&format!("target: {invalid}")).is_err());
        }
    }

    #[test]
    fn relocation_preserves_compact_layout_and_absolute_symbols() {
        let image = assemble_at(
            "LA A,next\nJMP next\n.org 0x400010\nnext: .word next",
            0x400000,
        )
        .unwrap();
        let expected = assemble("LUI A,0x1000\nORI A,A,16\nJMP 1\n.word 0,0x400010").unwrap();
        assert_eq!(image, expected);
        assert_eq!(assemble_at(".align 4\nHALT", 0xfffffffb).unwrap().len(), 5);
        assert!(assemble_at("HALT\nend:", 0xfffffffc).is_err());
        assert!(assemble_at("HALT\n.byte 0", 0xfffffffc).is_err());
        assert!(assemble_at(".org 4", 0x400000).is_err());
    }

    #[test]
    fn rejects_bad_or_truncated_operands() {
        for text in [
            "NOPE",
            "a: nop\na: halt",
            "beq a,b,no_label",
            "bgeu a,b,131072",
            "jmp -33554433",
            "li r16,0",
            "csrr a,",
            "mov a,b",
            "call 1,2",
            ".align 3",
            ".space -1",
            ".org 0x40000001",
            ".byte 256",
            ".word 0x100000000",
            ".byte 1\nnop",
            "jmp data\n.byte 0\ndata:",
            "x: nop\n.org 0",
            "ldw A,[B+x+1]",
            "ldw A,B",
            "ldw A,[B++1]",
            "ori A,B,-1",
            "ret x",
            "halt ,",
        ] {
            assert!(assemble(text).is_err(), "accepted {text:?}");
        }
    }
}
