//! Single-core, precise-exception DCPU-32 CPU. Physical devices live behind Bus.
#[cfg(feature = "block-cache")]
mod blocks;
#[cfg(feature = "block-cache")]
pub use blocks::ends_block;

use crate::isa::{decode, sign_extend, Instruction, Op};
use crate::ports::{Bus, Mode, Width};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunState {
    #[default]
    Running,
    Waiting,
    Halted,
    Fatal,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct State {
    registers: [u32; 15],
    pub pc: u32,
    pub mode: Mode,
    pub ie: bool,
    pub run: RunState,
    pub tvec: u32,
    pub epc: u32,
    pub estatus: u32,
    pub cause: u32,
    pub badaddr: u32,
    pub ptbr: u32,
    pub asid: u16,
    pub usp: u32,
    pub ksp: u32,
}

impl State {
    pub fn reg(&self, index: u8) -> u32 {
        match index {
            12 => 0,
            15 if self.mode == Mode::User => self.usp,
            15 => self.ksp,
            _ => self.registers[index as usize],
        }
    }

    pub fn set_reg(&mut self, index: u8, value: u32) {
        match index {
            12 => {}
            15 if self.mode == Mode::User => self.usp = value,
            15 => self.ksp = value,
            _ => self.registers[index as usize] = value,
        }
    }

    fn status(&self) -> u32 {
        (self.ie as u32) | (((self.mode == Mode::Kernel) as u32) << 1)
    }

    fn enter(&mut self, fault: Fault, epc: u32) {
        self.epc = epc;
        self.estatus = self.status();
        self.cause = fault.cause;
        self.badaddr = fault.address;
        self.ie = false;
        if self.mode == Mode::Kernel && fault.cause != IRQ {
            self.run = RunState::Fatal;
        } else {
            self.mode = Mode::Kernel;
            self.pc = self.tvec;
            self.run = RunState::Running;
        }
    }
}

const IRQ: u32 = 0x8000_0000;
const PAGE_MASK: u32 = 0xffff_f000;
const CACHE_SIZE: usize = 256;

#[derive(Copy, Clone)]
struct Translation {
    asid: u16,
    vpn: u32,
    pte: u32,
}
#[derive(Copy, Clone)]
struct Decoded {
    word: u32,
    instruction: Instruction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Includes SYS, WFI and HALT.
    Retired,
    /// IRQ or precise synchronous fault. State contains the cause and return address.
    Exception,
    /// CPU is stopped or waiting with no pending interrupt.
    Idle,
}

#[derive(Debug, Copy, Clone)]
struct Fault {
    cause: u32,
    address: u32,
}
impl Fault {
    fn new(cause: u32, address: u32) -> Self {
        Self { cause, address }
    }
    fn illegal(word: u32) -> Self {
        Self::new(2, word)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Access {
    Fetch,
    Read,
    Write,
    Atomic,
}
impl Access {
    fn number(self) -> u32 {
        match self {
            Self::Fetch => 0,
            Self::Read => 1,
            Self::Write | Self::Atomic => 2,
        }
    }
    fn rights(self) -> u32 {
        match self {
            Self::Fetch => 8,
            Self::Read => 2,
            Self::Write => 4,
            Self::Atomic => 6,
        }
    }
}

pub struct Cpu {
    pub state: State,
    cached: bool,
    #[cfg(feature = "block-cache")]
    blocks: Option<blocks::BlockCache>,
    #[cfg(feature = "block-cache")]
    code_dirty: bool,
    tlb: [Option<Translation>; CACHE_SIZE],
    decoded: [Option<Decoded>; CACHE_SIZE],
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new(true)
    }
}

impl Cpu {
    pub fn new(cached: bool) -> Self {
        Self {
            state: State::default(),
            cached,
            #[cfg(feature = "block-cache")]
            blocks: None,
            #[cfg(feature = "block-cache")]
            code_dirty: false,
            tlb: [None; CACHE_SIZE],
            decoded: [None; CACHE_SIZE],
        }
    }

    fn invalidate(&mut self) {
        let asid = self.state.asid;
        for slot in &mut self.tlb {
            if slot.is_some_and(|entry| entry.asid == asid) {
                *slot = None;
            }
        }
    }

    fn pte(&mut self, bus: &impl Bus, va: u32) -> Option<u32> {
        let vpn = va >> 12;
        let asid = self.state.asid;
        let index = ((vpn ^ u32::from(asid)) as usize) % CACHE_SIZE;
        if self.cached {
            if let Some(entry) = self.tlb[index] {
                if entry.vpn == vpn && entry.asid == asid {
                    return Some(entry.pte);
                }
            }
        }
        let pde = bus.ram_word(self.state.ptbr | ((va >> 22) << 2))?;
        if pde & 0xfff != 1 {
            return None;
        }
        let pte = bus.ram_word((pde & PAGE_MASK) | ((vpn & 1023) << 2))?;
        // Only [V,R,W,X,U] may be set in the low twelve bits. Writable
        // leaves require R and may not be executable.
        let valid_user = pte & 0x11 == 0x11;
        let reserved = pte & 0xfe0;
        let invalid_write = pte & 4 != 0 && (pte & 2 == 0 || pte & 8 != 0);
        if !valid_user || reserved != 0 || invalid_write {
            return None;
        }
        if self.cached {
            self.tlb[index] = Some(Translation { vpn, asid, pte });
        }
        Some(pte)
    }

    fn translate(
        &mut self,
        bus: &impl Bus,
        va: u32,
        width: Width,
        access: Access,
    ) -> Result<u32, Fault> {
        let offset = access.number();
        if va & (width.bytes() as u32 - 1) != 0 {
            return Err(Fault::new(4 + offset, va));
        }
        let rights = access.rights();
        let (pa, executable) = match self.state.mode {
            Mode::Kernel => (va, false),
            Mode::User => {
                let pte = self
                    .pte(bus, va)
                    .filter(|pte| pte & rights == rights)
                    .ok_or(Fault::new(7 + offset, va))?;
                ((pte & PAGE_MASK) | (va & !PAGE_MASK), pte & 8 != 0)
            }
        };
        if pa as usize >= bus.ram_size()
            && (executable || access == Access::Atomic || access == Access::Fetch)
        {
            return Err(Fault::new(10 + offset, va));
        }
        Ok(pa)
    }

    /// Run until the budget (retired instructions plus exceptions) or an idle CPU.
    pub fn run(&mut self, bus: &mut impl Bus, budget: u64) -> (u64, u64) {
        #[cfg(feature = "block-cache")]
        if let Some(mut cache) = self.blocks.take() {
            let result = self.run_blocks(bus, budget, &mut cache);
            self.blocks = Some(cache);
            return result;
        }
        let mut steps = 0;
        let mut retired = 0;
        while steps < budget {
            match self.step(bus) {
                Step::Idle => break,
                Step::Retired => retired += 1,
                Step::Exception => {}
            }
            steps += 1;
        }
        (steps, retired)
    }

    pub fn step(&mut self, bus: &mut impl Bus) -> Step {
        self.step_observed(bus, |_, _, _, _| {})
    }

    /// Observe the original mode, PC, fetched word and opcode of each retired instruction.
    pub fn step_observed(
        &mut self,
        bus: &mut impl Bus,
        retired: impl FnOnce(Mode, u32, u32, Op),
    ) -> Step {
        if let Some(step) = self.boundary(bus) {
            return step;
        }
        let pc = self.state.pc;
        let mode = self.state.mode;
        match self.instruction(bus) {
            Ok((word, op)) => {
                retired(mode, pc, word, op);
                Step::Retired
            }
            Err(fault) => {
                self.state.enter(fault, pc);
                Step::Exception
            }
        }
    }

    #[inline]
    fn boundary(&mut self, bus: &impl Bus) -> Option<Step> {
        let s = &mut self.state;
        if matches!(s.run, RunState::Halted | RunState::Fatal) {
            return Some(Step::Idle);
        }
        if s.run == RunState::Waiting {
            if bus.pending() == 0 {
                return Some(Step::Idle);
            }
            s.run = RunState::Running;
        }
        if s.ie && bus.pending() != 0 {
            s.enter(Fault::new(IRQ, 0), s.pc);
            return Some(Step::Exception);
        }
        None
    }

    fn instruction(&mut self, bus: &mut impl Bus) -> Result<(u32, Op), Fault> {
        let pc = self.state.pc;
        let pa = self.translate(bus, pc, Width::Word, Access::Fetch)?;
        let word = bus.ram_word(pa).ok_or(Fault::new(10, pc))?;
        let cache_slot = (pa as usize >> 2) % CACHE_SIZE;
        let hit = if self.cached {
            self.decoded[cache_slot].filter(|entry| entry.word == word)
        } else {
            None
        };
        let ins = if let Some(entry) = hit {
            entry.instruction
        } else {
            let instruction = decode(word).ok_or(Fault::illegal(word))?;
            if self.cached {
                self.decoded[cache_slot] = Some(Decoded { word, instruction });
            }
            instruction
        };
        self.execute(bus, pc, word, ins)?;
        Ok((word, ins.op))
    }

    #[inline]
    fn execute(
        &mut self,
        bus: &mut impl Bus,
        pc: u32,
        word: u32,
        ins: Instruction,
    ) -> Result<(), Fault> {
        let x = self.state.reg(ins.a);
        let y = self.state.reg(ins.b);
        let v = self.state.reg(ins.d);
        let next = pc.wrapping_add(4);
        let mut target = next;
        if let Some(value) = ins.alu(pc, x, y) {
            self.state.set_reg(ins.d, value);
        } else {
            use Op::*;
            let signed18 = sign_extend(ins.imm, 18);
            let ea = x.wrapping_add(signed18);
            match ins.op {
                Nop | Fence => {}
                Fencei => {
                    self.decoded.fill(None);
                    #[cfg(feature = "block-cache")]
                    {
                        self.code_dirty = true;
                    }
                }
                Ldbu | Ldbs | Ldhu | Ldhs | Ldw => {
                    let width = match ins.op {
                        Ldbu | Ldbs => Width::Byte,
                        Ldhu | Ldhs => Width::Half,
                        _ => Width::Word,
                    };
                    let pa = self.translate(bus, ea, width, Access::Read)?;
                    let value = bus
                        .read(pa, width, self.state.mode)
                        .map_err(|_| Fault::new(11, ea))?;
                    let result = match ins.op {
                        Ldbs => value as i8 as u32,
                        Ldhs => value as i16 as u32,
                        _ => value,
                    };
                    self.state.set_reg(ins.d, result);
                }
                Stb | Sth | Stw => {
                    let width = match ins.op {
                        Stb => Width::Byte,
                        Sth => Width::Half,
                        _ => Width::Word,
                    };
                    let pa = self.translate(bus, ea, width, Access::Write)?;
                    bus.write(pa, width, v, self.state.mode)
                        .map_err(|_| Fault::new(12, ea))?;
                }
                Beq | Bne | Bltu | Bgeu | Blts | Bges => {
                    let taken = match ins.op {
                        Beq => v == x,
                        Bne => v != x,
                        Bltu => v < x,
                        Bgeu => v >= x,
                        Blts => (v as i32) < (x as i32),
                        _ => (v as i32) >= (x as i32),
                    };
                    if taken {
                        target = next.wrapping_add(signed18 << 2);
                    }
                }
                Jmp | Call => {
                    let disp = sign_extend(ins.imm, 26);
                    target = next.wrapping_add(disp << 2);
                    if ins.op == Call {
                        self.state.set_reg(14, next);
                    }
                }
                Jalr => {
                    if ea & 3 != 0 {
                        return Err(Fault::new(4, ea));
                    }
                    target = ea;
                    self.state.set_reg(ins.d, next);
                }
                Cas => {
                    let pa = self.translate(bus, x, Width::Word, Access::Atomic)?;
                    let old = bus.ram_word(pa).ok_or(Fault::new(12, x))?;
                    if old == v {
                        bus.write(pa, Width::Word, y, self.state.mode)
                            .map_err(|_| Fault::new(12, x))?;
                    }
                    self.state.set_reg(ins.d, old);
                }
                Sys => {
                    if self.state.mode == Mode::Kernel {
                        return Err(Fault::illegal(word));
                    }
                    self.state.enter(Fault::new(1, 0), next);
                    return Ok(());
                }
                Csrr | Csrw | Eret | Tlbi | Wfi | Halt => {
                    if self.state.mode == Mode::User {
                        return Err(Fault::new(3, word));
                    }
                    match ins.op {
                        Csrr => {
                            let value = self.read_csr(ins.imm, bus).ok_or(Fault::illegal(word))?;
                            self.state.set_reg(ins.d, value);
                        }
                        Csrw => self.write_csr(ins.imm, v).ok_or(Fault::illegal(word))?,
                        Eret => {
                            let s = &mut self.state;
                            if s.epc & 3 != 0 {
                                return Err(Fault::new(4, s.epc));
                            }
                            target = s.epc;
                            s.mode = if s.estatus & 2 == 0 {
                                Mode::User
                            } else {
                                Mode::Kernel
                            };
                            s.ie = s.mode == Mode::User || s.estatus & 1 != 0;
                        }
                        Tlbi => self.invalidate(),
                        Wfi if bus.pending() == 0 => self.state.run = RunState::Waiting,
                        Halt => self.state.run = RunState::Halted,
                        _ => {}
                    }
                }
                _ => return Err(Fault::illegal(word)),
            }
        }
        self.state.pc = target;
        Ok(())
    }

    fn read_csr(&self, csr: u32, bus: &impl Bus) -> Option<u32> {
        let s = &self.state;
        Some(match csr {
            0 => s.status(),
            1 => s.tvec,
            2 => s.epc,
            3 => s.estatus,
            4 => s.cause,
            5 => s.badaddr,
            6 => s.ptbr,
            7 => u32::from(s.asid),
            8 => s.usp,
            9 => bus.pending(),
            10 => s.ksp,
            _ => return None,
        })
    }

    fn write_csr(&mut self, csr: u32, v: u32) -> Option<()> {
        let s = &mut self.state;
        match csr {
            0 if v <= 3 => s.ie = v & 1 != 0,
            1 if v & 3 == 0 => s.tvec = v,
            2 => s.epc = v,
            3 if v <= 3 => s.estatus = v,
            6 if v & 4095 == 0 => s.ptbr = v,
            7 => s.asid = u16::try_from(v).ok()?,
            8 => s.usp = v,
            10 => s.ksp = v,
            _ => return None,
        }
        Some(())
    }
}
