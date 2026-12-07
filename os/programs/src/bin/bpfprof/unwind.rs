//! Resolve interrupted PCs and walk the captured DCPU-32 user stack.
//! Use linked DWARF frame rules when present and recognize fixed LLVM frames otherwise.
use crate::elf32::{contents, half, word, Elf};
use alloc::{boxed::Box, vec::Vec, string::String};
use core::cell::Cell;

const SP: u32 = 15;
const LINK: u32 = 14;

#[derive(Clone, Copy)]
struct Layout {
    size: u32,
    saved: Option<(u32, u32)>, // offset from allocated SP and PC of its store
}

struct Function {
    base: u32,
    name: Box<[u8]>,
    code: Box<[u8]>,
    layout: Cell<Option<Option<Layout>>>,
}

#[derive(Default)]
pub struct Image {
    functions: Vec<Function>,
    locations: Vec<(u32, u32, usize)>,
    chains: Vec<Box<str>>,
    unwind: Vec<[u32; 6]>,
}

impl Image {
    pub fn parse(data: &[u8]) -> Result<Self, ()> {
        Self::from_elf(data, 0, (2, 0x4443_0101))
    }

    pub fn add_module(&mut self, data: &[u8], bias: u32) -> Result<(), ()> {
        let module = Self::from_elf(data, bias, (3, 0x4443_0102))?;
        let first = self.chains.len();
        self.chains.extend(module.chains);
        self.locations.extend(module.locations.into_iter().map(|(low, high, index)| (low, high, index + first)));
        self.locations.sort_unstable();
        self.unwind.extend(module.unwind);
        self.unwind.sort_unstable();
        self.functions.extend(module.functions);
        self.functions.sort_unstable_by_key(|f| f.base);
        Ok(())
    }

    fn from_elf(data: &[u8], bias: u32, kind: (u16, u32)) -> Result<Self, ()> {
        let elf = Elf::parse(data)?.ok_or(())?;
        if half(data, 16) != Some(kind.0) || half(data, 18) != Some(0) || word(data, 36) != Some(kind.1) { return Err(()); }
        let base = word(data, 28).ok_or(())? as usize;
        let stride = half(data, 42).ok_or(())? as usize;
        let count = half(data, 44).ok_or(())? as usize;
        if stride < 32 { return Err(()); }
        let mut segments = Vec::new();
        for n in 0..count {
            let at = base.checked_add(n.checked_mul(stride).ok_or(())?).ok_or(())?;
            let hdr = data.get(at..).and_then(|tail| tail.get(..32)).ok_or(())?;
            if word(hdr, 0) != Some(1) || word(hdr, 24).ok_or(())? & 1 == 0 { continue; }
            let start = word(hdr, 4).ok_or(())?;
            let end = start.checked_add(word(hdr, 16).ok_or(())?).ok_or(())?;
            segments.push((word(hdr, 8).ok_or(())?, data.get(start as usize..end as usize).ok_or(())?));
        }
        let mut functions = Vec::new();
        elf.symbols(|sym| {
            if sym.kind != 2 || sym.undefined() || sym.name.is_empty() || sym.size == 0
                || (sym.value | sym.size) & 3 != 0 || sym.value.checked_add(sym.size).is_none() {
                return;
            }
            for &(base, code) in &segments {
                let Some(offset) = sym.value.checked_sub(base) else { continue };
                if let Some(slice) = code.get(offset as usize..).and_then(|s| s.get(..sym.size as usize)) {
                    let Some(runtime) = sym.value.checked_add(bias) else { break; };
                    if runtime.checked_add(sym.size).is_none() { break; }
                    functions.push(Function { base: runtime, name: sym.name.into(), code: slice.into(), layout: Cell::new(None) });
                    break;
                }
            }
        })?;
        functions.sort_unstable_by_key(|f| f.base);
        let mut image = Self { functions, ..Self::default() };
        for index in 1..elf.count {
            let name = elf.section_name(index);
            if name != Some(b".dcpu.source") && name != Some(b".dcpu.unwind") { continue; }
            let bytes = contents(data, elf.section(index).ok_or(())?).ok_or(())?;
            if name == Some(b".dcpu.source") { image.read_source(bytes, bias)?; }
            else {
                if bytes.len() % 24 != 0 { return Err(()); }
                for entry in bytes.chunks_exact(24) {
                    let mut row = core::array::from_fn(|i| word(entry, i * 4).unwrap());
                    row[0] = row[0].checked_add(bias).ok_or(())?;
                    row[1] = row[1].checked_add(bias).ok_or(())?;
                    if row[0] >= row[1] || !matches!(row[2], 10 | 15) { return Err(()); }
                    image.unwind.push(row);
                }
            }
        }
        image.locations.sort_unstable();
        image.unwind.sort_unstable();
        Ok(image)
    }

    fn read_source(&mut self, data: &[u8], bias: u32) -> Result<(), ()> {
        use alloc::collections::BTreeMap;
        let count = word(data, 0).ok_or(())? as usize;
        let bytes = count.checked_mul(12).and_then(|n| n.checked_add(4)).ok_or(())?;
        let pool = data.get(bytes..).ok_or(())?;
        let mut interned = BTreeMap::new();
        for entry in data[4..bytes].chunks_exact(12) {
            let start = word(entry, 0).unwrap().checked_add(bias).ok_or(())?;
            let end = word(entry, 4).unwrap().checked_add(bias).ok_or(())?;
            if start >= end { return Err(()); }
            let offset = word(entry, 8).unwrap() as usize;
            let index = if let Some(&index) = interned.get(&offset) { index } else {
                let tail = pool.get(offset..).ok_or(())?;
                let end = tail.windows(2).position(|s| s == [0, 0]).ok_or(())?;
                let chain = core::str::from_utf8(&tail[..end]).map_err(|_| ())?;
                let index = self.chains.len();
                self.chains.push(chain.into());
                interned.insert(offset, index);
                index
            };
            self.locations.push((start, end, index));
        }
        Ok(())
    }

    /// The physical source location followed by its inlined calls.
    pub fn source_frames(&self, pc: u32) -> Vec<String> {
        let n = self.locations.partition_point(|&(start, _, _)| start <= pc);
        if n != 0 {
            let (_, end, index) = self.locations[n - 1];
            if pc < end {
                return self.chains[index].split('\0').map(String::from).collect();
            }
        }
        Vec::new()
    }

    fn function(&self, pc: u32) -> Option<&Function> {
        let index = self.functions.partition_point(|f| f.base <= pc).checked_sub(1)?;
        let f = &self.functions[index];
        ((pc - f.base) < f.code.len() as u32 && pc & 3 == 0).then_some(f)
    }

    pub fn name(&self, pc: u32) -> Option<&[u8]> { Some(&self.function(pc)?.name) }

    pub fn frames(&self, pc: u32, link: u32, sp: u32, stack: &[u32]) -> Vec<u32> {
        self.walk(pc, link, sp, None, stack)
    }

    pub fn frames_with_fp(&self, pc: u32, link: u32, sp: u32, fp: u32, stack: &[u32]) -> Vec<u32> {
        self.walk(pc, link, sp, Some(fp), stack)
    }

    fn walk(&self, pc: u32, link: u32, sp: u32, mut fp: Option<u32>, stack: &[u32]) -> Vec<u32> {
        let slot = |address: u32| address.checked_sub(sp).filter(|off| off % 4 == 0)
            .and_then(|off| stack.get((off / 4) as usize)).copied();
        let mut frames = alloc::vec![pc];
        let mut pc = pc;
        let mut live_link = Some(link);
        let mut frame_sp = sp;
        // The first step may consume the live link without advancing SP.
        // Every further step consumes a word in a strictly older stack frame.
        while sp & 3 == 0 {
            let Some(f) = self.function(pc) else { break };
            let n = self.unwind.partition_point(|row| row[0] <= pc);
            let rule = n.checked_sub(1).map(|i| &self.unwind[i]).filter(|r| pc < r[1]);
            let (ret, next_sp, next_fp) = if let Some(&[_, _, base, offset, lr, fp_rule]) = rule {
                let Some(cfa) = (if base == SP { Some(frame_sp) } else { fp })
                    .and_then(|v| v.checked_add_signed(offset as i32)) else { break; };
                let saved = |rule: u32, live| if rule == i32::MAX as u32 { live }
                    else { cfa.checked_add_signed(rule as i32)
                        .filter(|&address| frame_sp <= address && address < cfa).and_then(slot) };
                (saved(lr, live_link), cfa, saved(fp_rule, fp))
            } else {
                let layout = f.layout.get().unwrap_or_else(|| {
                    let layout = f.analyze();
                    f.layout.set(Some(layout));
                    layout
                });
                let Some(layout) = layout else { break };
                let offset = pc - f.base;
                // At a return instruction SP may already be restored.
                if f.insn(offset).is_none_or(is_return) { break; }
                let saved = layout.saved.filter(|&(_, store)| offset > store);
                let ret = if let Some((disp, _)) = saved {
                    frame_sp.checked_add(disp).and_then(slot)
                } else {
                    live_link
                };
                let used = if offset == 0 { 0 } else { layout.size };
                let Some(next) = frame_sp.checked_add(used) else { break };
                (ret, next, None)
            };
            let Some(ret) = ret else { break };
            let Some(callsite) = ret.checked_sub(4) else { break };
            let Some(caller) = self.function(callsite) else { break };
            let Some(insn) = caller.insn(callsite - caller.base) else { break };
            if !calls(insn, ret, f.base) { break; }
            if next_sp < frame_sp || next_sp & 3 != 0 || (live_link.is_none() && next_sp == frame_sp) { break; }
            frames.push(callsite);
            pc = callsite;
            live_link = None;
            frame_sp = next_sp;
            fp = next_fp;
        }
        frames
    }
}

fn calls(insn: u32, ret: u32, entry: u32) -> bool {
    match insn >> 26 {
        39 => ret.wrapping_add((((insn << 6) as i32 >> 6) as u32) << 2) == entry,
        40 => (insn >> 22) & 15 == LINK,
        _ => false,
    }
}

fn is_return(insn: u32) -> bool { insn == (40 << 26 | 12 << 22 | LINK << 18) }

impl Function {
    fn insn(&self, offset: u32) -> Option<u32> { word(&self.code, offset as usize) }

    fn analyze(&self) -> Option<Layout> {
        let mut size = 0;
        let mut saved = None;
        let mut prologue = true;
        let mut first_body = self.code.len() as u32;
        let mut earliest_target = u32::MAX;
        let mut uses_link = false;
        for (i, bytes) in self.code.chunks_exact(4).enumerate() {
            let offset = (i * 4) as u32;
            let insn = u32::from_le_bytes(bytes.try_into().ok()?);
            let op = insn >> 26;
            let d = (insn >> 22) & 15;
            let a = (insn >> 18) & 15;
            let disp = (insn << 14) as i32 >> 14;
            if offset == 0 && op == 18 && d == SP && a == SP && disp < 0 && disp % 4 == 0 {
                size = (-disp) as u32;
                continue;
            }
            if prologue && op == 31 && a == SP && disp >= 0 && (disp as u32) < size && disp % 4 == 0 {
                if d == LINK {
                    if saved.is_some() { return None; }
                    saved = Some((disp as u32, offset));
                } else if saved.is_some_and(|(slot, _)| slot == disp as u32) { return None; }
                continue;
            }
            if prologue {
                first_body = offset;
                prologue = false;
            }
            match op {
                32..=38 => {
                    let rel = if op == 38 { (insn << 6) as i32 >> 6 } else { disp };
                    let target = i64::from(offset) + 4 + i64::from(rel) * 4;
                    if target >= 0 && target < self.code.len() as i64 {
                        earliest_target = earliest_target.min(target as u32);
                    }
                }
                39 => uses_link = true,
                40 if is_return(insn) => {}
                40 if d == LINK => uses_link = true,
                40 => return None, // unknown intra-function jump
                29..=31 => {
                    if a == SP && saved.is_some_and(|(slot, _)| {
                        let width = 1 << (op - 29);
                        disp < slot as i32 + 4 && disp + width > slot as i32
                    }) { return None; }
                }
                1..=28 | 41 | 45 if d == SP => {
                    if !(op == 18 && a == SP && disp > 0 && disp as u32 == size
                        && self.insn(offset + 4).is_some_and(is_return)) { return None; }
                }
                1..=28 | 41 | 45 if d == LINK => uses_link = true,
                0..=50 => {}
                _ => return None,
            }
        }
        if earliest_target < first_body || (uses_link && saved.is_none()) { return None; }
        Some(Layout { size, saved })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn i(op: u32, d: u32, a: u32, disp: i32) -> u32 {
        op << 26 | d << 22 | a << 18 | disp as u32 & 0x3ffff
    }
    fn call(pc: u32, target: u32) -> u32 {
        39 << 26 | (target.wrapping_sub(pc + 4) >> 2) & 0x3ffffff
    }
    fn function(base: u32, code: &[u8]) -> Function {
        Function { base, code: code.into(), name: b"frame".as_slice().into(), layout: Cell::new(None) }
    }
    #[test]
    fn register_and_spilled_return_addresses_form_one_chain() {
        let ret = i(40, 12, LINK, 0);
        let top = call(0x100, 0x200).to_le_bytes();
        let middle = [i(18, SP, SP, -16), i(31, LINK, SP, 12), call(0x208, 0x300),
                      i(28, LINK, SP, 12), i(18, SP, SP, 16), ret].map(u32::to_le_bytes);
        let leaf = [i(18, SP, SP, -8), 0, i(18, SP, SP, 8), ret].map(u32::to_le_bytes);
        let image = Image { functions: alloc::vec![function(0x100, &top),
            function(0x200, middle.as_flattened()), function(0x300, leaf.as_flattened())], ..Image::default() };
        let mut stack = [0; 6];
        stack[5] = 0x104;
        assert_eq!(image.frames(0x304, 0x20c, 0x1000, &stack), [0x304, 0x208, 0x100]);
        assert_eq!(image.frames(0x304, 0x20c, 0x1000, &stack[..5]), [0x304, 0x208]);
        assert_eq!(image.frames(0x304, 0x104, 0x1000, &stack), [0x304]);
        assert_eq!(image.frames(0x204, 0x104, 0x1000, &[]), [0x204, 0x100]);
    }
    #[test]
    fn dwarf_uses_the_captured_frame_pointer_after_dynamic_stack_allocation() {
        let caller = call(0x100, 0x200).to_le_bytes();
        let body = i(18, SP, 9, 0).to_le_bytes(); // SP no longer identifies the caller.
        let image = Image { functions: alloc::vec![function(0x100, &caller), function(0x200, &body)],
            unwind: alloc::vec![[0x200, 0x204, 10, 16, (-4i32) as u32, i32::MAX as u32]],
            ..Image::default() };
        let mut stack = [0; 100];
        stack[99] = 0x104;
        let fp = 0x1180;
        assert_eq!(image.frames_with_fp(0x200, 0, 0x1000, fp, &stack), [0x200, 0x100]);
        assert_eq!(image.frames_with_fp(0x200, 0, 0x1000, fp, &stack[..64]), [0x200]);
    }
    #[test]
    fn recursive_unwind_terminates_at_the_snapshot_boundary() {
        let code = [i(18, SP, SP, -4), i(31, LINK, SP, 0), call(0x208, 0x200),
            i(28, LINK, SP, 0), i(18, SP, SP, 4), i(40, 12, LINK, 0)].map(u32::to_le_bytes);
        let image = Image { functions: alloc::vec![function(0x200, code.as_flattened())], ..Image::default() };
        let frames = image.frames(0x208, 0, 0x1000, &[0x20c; 80]);
        assert_eq!(frames, alloc::vec![0x208; 81]);
    }
    #[test]
    fn dynamic_sp_and_backedge_to_frame_setup_stop_unwinding() {
        for body in [i(18, SP, 9, 0), i(32, 1, 2, -2)] {
            let code = [i(18, SP, SP, -16), body, 0].map(u32::to_le_bytes);
            assert!(function(0, code.as_flattened()).analyze().is_none());
        }
    }
}
