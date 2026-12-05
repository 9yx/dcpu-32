//! Single-page decoded blocks. The physical key is used only after checking fetch rights.
extern crate alloc;

use super::{Access, Cpu, Decoded, Fault, Step, Width, IRQ};
use crate::isa::{decode, Instruction, Op};
use crate::ports::Bus;
use alloc::{boxed::Box, vec};

const BLOCK_WORDS: usize = 32;
const CACHE_SLOTS: usize = 1024;
// Valid instruction addresses are word-aligned.
const EMPTY_TAG: u32 = 1;

/// Opcodes that terminate a straight-line block, including changes to execution context.
pub fn ends_block(op: Op) -> bool {
    use Op::*;
    matches!(
        op,
        Beq | Bne | Bltu | Bgeu | Blts | Bges | Jmp | Call | Jalr | Sys | Csrw | Eret | Tlbi
            | Fencei | Wfi | Halt
    )
}

#[derive(Clone, Copy)]
struct Block {
    physical: u32,
    len: usize,
    ops: [Decoded; BLOCK_WORDS],
}

impl Block {
    const EMPTY: Self = Self {
        physical: EMPTY_TAG,
        len: 0,
        ops: [Decoded {
            word: 0,
            instruction: Instruction {
                op: Op::Nop,
                a: 0,
                b: 0,
                d: 0,
                imm: 0,
            },
        }; BLOCK_WORDS],
    };

    fn fill(&mut self, bus: &impl Bus, pc: u32, physical: u32) -> Result<(), Fault> {
        self.physical = EMPTY_TAG;
        self.len = 0;
        let page_words = ((4096 - (physical & 4095)) / 4) as usize;
        for i in 0..BLOCK_WORDS.min(page_words) {
            let addr = physical + 4 * i as u32;
            let Some(word) = bus.ram_word(addr) else {
                if i == 0 {
                    return Err(Fault::new(10, pc));
                }
                break;
            };
            let Some(instruction) = decode(word) else {
                if i == 0 {
                    return Err(Fault::illegal(word));
                }
                break;
            };
            self.ops[i] = Decoded { word, instruction };
            self.len += 1;
            if ends_block(instruction.op) {
                break;
            }
        }
        self.physical = physical;
        Ok(())
    }
}

pub(super) struct BlockCache {
    slots: Box<[Block]>,
}

impl BlockCache {
    fn new() -> Self {
        Self {
            slots: vec![Block::EMPTY; CACHE_SLOTS].into_boxed_slice(),
        }
    }

    fn invalidate(&mut self) {
        for slot in &mut self.slots {
            slot.physical = EMPTY_TAG;
        }
    }

    fn lookup(&mut self, bus: &impl Bus, pc: u32, physical: u32) -> Result<&[Decoded], Fault> {
        let index = ((physical >> 2) ^ (physical >> 12)) as usize % CACHE_SLOTS;
        let block = &mut self.slots[index];
        if block.physical != physical {
            block.fill(bus, pc, physical)?;
        }
        // A caller may resume this CPU on a board with a smaller RAM window.
        let available = bus.ram_size().saturating_sub(physical as usize) / 4;
        if available == 0 {
            return Err(Fault::new(10, pc));
        }
        Ok(&block.ops[..block.len.min(available)])
    }
}

impl Cpu {
    /// Enable single-page decoded blocks for bulk execution on a cached CPU.
    pub fn set_block_cache(&mut self, enabled: bool) {
        if enabled && self.cached {
            self.blocks.get_or_insert_with(BlockCache::new);
        } else {
            self.blocks = None;
        }
    }

    pub(super) fn run_blocks(
        &mut self,
        bus: &mut impl Bus,
        budget: u64,
        cache: &mut BlockCache,
    ) -> (u64, u64) {
        let mut steps = 0;
        let mut exceptions = 0;
        while steps < budget {
            if let Some(step) = self.boundary(bus) {
                if step == Step::Idle {
                    break;
                }
                steps += 1;
                exceptions += 1;
                continue;
            }
            let pc = self.state.pc;
            if core::mem::take(&mut self.code_dirty) {
                cache.invalidate();
            }
            let block = self
                .translate(bus, pc, Width::Word, Access::Fetch)
                .and_then(|pa| cache.lookup(bus, pc, pa));
            let ops = match block {
                Ok(ops) => ops,
                Err(fault) => {
                    self.state.enter(fault, pc);
                    steps += 1;
                    exceptions += 1;
                    continue;
                }
            };
            let count = (budget - steps).min(ops.len() as u64) as usize;
            for (i, op) in ops[..count].iter().enumerate() {
                let pc = self.state.pc;
                steps += 1;
                if i != 0 && self.state.ie && bus.pending() != 0 {
                    self.state.enter(Fault::new(IRQ, 0), pc);
                    exceptions += 1;
                    break;
                }
                if let Err(fault) = self.execute(bus, pc, op.word, op.instruction) {
                    self.state.enter(fault, pc);
                    exceptions += 1;
                    break;
                }
            }
        }
        (steps, steps - exceptions)
    }
}
