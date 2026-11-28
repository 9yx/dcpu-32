//! Pure translation of a statically linked, page-separated RV32IM executable.
use crate::lower::{jump, lower};
use dcpu32::{
    elf::{self, Image, LoadOptions},
    isa::Op,
};

const BODY: u32 = 0x0400_0000;

struct Segment {
    va: u32,
    size: u32,
    flags: u32,
    data: Vec<u8>,
}

#[cfg(test)]
fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

fn cursor(words: &[u32]) -> Result<u32, String> {
    u32::try_from(words.len())
        .ok()
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| BODY.checked_add(n))
        .ok_or_else(|| "translated code exceeds the address space".into())
}

fn bootstrap(entry: u32) -> Result<Vec<u32>, String> {
    // Reserve a per-thread register spill area above the translated Rust stack.
    // r13 is dedicated to this frame and survives supervisor calls.
    let i = |op: Op, d: u32, a: u32, imm: i32| {
        (op as u32) << 26 | d << 22 | a << 18 | (imm as u32 & 0x3ffff)
    };
    let mut words = vec![i(Op::Addi, 15, 15, -128), i(Op::Addi, 13, 15, 0)];
    for x in 0..32 {
        words.push(i(Op::Stw, 12, 13, x * 4));
    }
    words.push(jump(cursor(&words)?, entry)?);
    Ok(words)
}

struct CodeMap {
    original: u32,
    entries: Vec<u32>,
}

fn encode(segments: &[Segment]) -> Result<Vec<u8>, String> {
    let headers = segments
        .iter()
        .map(|s| elf::Segment {
            va: s.va,
            mem_len: s.size,
            file: &s.data,
            elf_flags: s.flags,
        })
        .collect::<Vec<_>>();
    elf::executable(BODY, &headers)
}

pub(crate) fn translate(input: &[u8]) -> Result<Vec<u8>, String> {
    let options = LoadOptions::new(0x8000_0000);
    let layout = Image::parse_static(input, 243, 0)
        .map_err(|e| format!("expected a static little-endian RV32IM executable: {e}"))?
        .validate(&options)
        .map_err(|e| e.to_string())?;
    let mut bodies = bootstrap(layout.entry())?;
    let mut segments = Vec::new();
    let mut maps = Vec::new();
    for seg in layout.segments() {
        let flags = seg.elf_flags;
        let mut data = seg.file.to_vec();
        if flags & 1 != 0 {
            if seg.va & 3 != 0 || data.len() % 4 != 0 || data.len() != seg.mem_len as usize {
                return Err(
                    "executable segment must contain complete four-byte RV32IM instructions".into(),
                );
            }
            let count = data.len() / 4;
            let mut entries = Vec::with_capacity(count);
            for (index, slot) in data.chunks_exact_mut(4).enumerate() {
                let pc = seg.va + 4 * index as u32;
                let addr = cursor(&bodies)?;
                let mut code = lower(u32::from_le_bytes((*slot).try_into().unwrap()), pc, addr)
                    .map_err(|e| format!("at RV32 address {pc:#010x}: {e}"))?;
                entries.push(addr);
                slot.copy_from_slice(&jump(pc, addr)?.to_le_bytes());
                if index + 1 < count && !code.is_empty() {
                    let last = addr
                        .checked_add(4 * (code.len() as u32 - 1))
                        .ok_or("code overflow")?;
                    if jump(last, pc + 4).ok().as_ref() == code.last() {
                        code.pop();
                    }
                }
                bodies.extend(code);
            }
            maps.push(CodeMap {
                original: seg.va,
                entries,
            });
        }
        segments.push(Segment {
            va: seg.va,
            size: seg.mem_len,
            flags,
            data,
        });
    }

    let end = cursor(&bodies)?;
    if segments
        .iter()
        .any(|s| s.size != 0 && s.va < end && u64::from(s.va) + u64::from(s.size) > u64::from(BODY))
    {
        return Err(format!(
            "input overlaps translated code at {BODY:#010x}..{end:#010x}"
        ));
    }
    // Direct edges can bypass the address-preserving trampolines. Indirect calls
    // still reach the same functions through their original pointer values.
    for (index, word) in bodies.iter_mut().enumerate() {
        if *word >> 26 != Op::Jmp as u32 {
            continue;
        }
        let here = BODY + 4 * index as u32;
        let delta = ((*word << 6) as i32 >> 4) as u32;
        let dest = here.wrapping_add(4).wrapping_add(delta);
        let idx = maps.partition_point(|m| m.original <= dest);
        if let Some(map) = idx.checked_sub(1).map(|i| &maps[i]) {
            if let Some(&native) = map.entries.get(((dest - map.original) / 4) as usize) {
                if let Ok(direct) = jump(here, native) {
                    *word = direct;
                }
            }
        }
    }
    segments.push(Segment {
        va: BODY,
        size: end - BODY,
        flags: 5,
        data: bodies.into_iter().flat_map(u32::to_le_bytes).collect(),
    });
    segments.sort_by_key(|s| s.va);
    let out = encode(&segments)?;
    Image::parse(&out)
        .and_then(|i| i.validate(&options))
        .map_err(|e| e.to_string())?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(word: u32) -> Vec<u8> {
        let mut bytes = encode(&[Segment {
            va: 0x00400000,
            size: 4,
            flags: 5,
            data: word.to_le_bytes().to_vec(),
        }])
        .unwrap();
        bytes[18..20].copy_from_slice(&243u16.to_le_bytes());
        put32(&mut bytes, 24, 0x00400000);
        put32(&mut bytes, 36, 0);
        bytes
    }

    #[test]
    fn native_output_and_early_rejections() {
        let opts = LoadOptions::new(0x8000_0000);
        let out = translate(&input(0x0000006f)).unwrap(); // j .
        let layout = Image::parse(&out).unwrap().validate(&opts).unwrap();
        assert_eq!(layout.entry(), BODY);
        assert_eq!(layout.segments().len(), 2);
        assert!(translate(&input(0x0000202f)).is_err()); // RV32A
        let mut compressed = input(0x13);
        put32(&mut compressed, 36, 1);
        assert!(translate(&compressed).is_err());
        let mut overlap = input(0x13);
        for off in [24, 52 + 8] {
            put32(&mut overlap, off, BODY);
        }
        assert!(translate(&overlap).is_err());
        assert!(translate(&compressed[..51]).is_err());
    }
}
