//! Populate a private cold-start bus and construct the initial user CPU state.
use crate::runtime::Machine;
use alloc::string::String;
use dcpu32_domain::ports::{Bus, Mode, Width};

const PAGE: u32 = 4096;
const FRAME: u32 = !(PAGE - 1);

/// RAM allocated for boot is page aligned, zeroed, and disjoint from devices.
/// A failed bulk initialization must not issue any device transactions.
pub trait BootMemory: Bus {
    fn load_ram(&mut self, address: u32, bytes: &[u8]) -> Result<(), String>;
}

/// A region of an already validated process layout. The file-backed prefix
/// may be shorter than the mapping, whose remaining bytes start at zero.
pub struct Region<'a> {
    pub address: u32,
    pub size: u32,
    pub data: &'a [u8],
    pub rights: u32,
}

pub struct Entry {
    pub pc: u32,
    pub sp: u32,
    pub start_block: u32,
}

struct Frames<'a, B> {
    bus: &'a mut B,
    next: u64,
    root: u32,
}
impl<B: BootMemory> Frames<'_, B> {
    fn alloc(&mut self) -> Result<u32, String> {
        let address = u32::try_from(self.next).map_err(|_| "physical address overflow")?;
        if self.bus.ram_size().saturating_sub(address as usize) < PAGE as usize {
            return Err("insufficient guest RAM for ELF".into());
        }
        self.next += u64::from(PAGE);
        Ok(address)
    }

    fn word(&mut self, address: u32, value: u32) -> Result<(), String> {
        self.bus
            .write(address, Width::Word, value, Mode::Kernel)
            .map_err(|_| "invalid loader frame".into())
    }

    fn map(&mut self, va: u32, rights: u32) -> Result<u32, String> {
        let dir = self.root + 4 * (va >> 22);
        let pde = self.bus.ram_word(dir).ok_or("directory outside RAM")?;
        let table = if pde == 0 {
            let frame = self.alloc()?;
            self.word(dir, frame | 1)?;
            frame
        } else {
            pde & FRAME
        };
        let addr = table + 4 * ((va >> 12) & 1023);
        let pte = self.bus.ram_word(addr).ok_or("page table outside RAM")?;
        let bits = 0x11 | rights;
        if pte != 0 {
            if pte & !FRAME != bits {
                return Err("conflicting virtual page permissions".into());
            }
            return Ok(pte & FRAME);
        }
        let frame = self.alloc()?;
        self.word(addr, frame | bits)?;
        Ok(frame)
    }

    /// RAM was zeroed at reset; allocate BSS pages without copying zero bytes.
    fn region(&mut self, va: u32, len: u32, data: &[u8], rights: u32) -> Result<(), String> {
        let end = u64::from(va) + u64::from(len);
        if end > (1u64 << 32) || data.len() > len as usize {
            return Err("invalid process region".into());
        }
        let mut at = u64::from(va);
        let mut copied = 0;
        while at < end {
            let offset = at as u32 & !FRAME;
            let pa = self.map(at as u32, rights)? + offset;
            let chunk = (end - at).min((PAGE - offset).into()) as usize;
            let count = chunk.min(data.len() - copied);
            // These fresh, validated RAM frames are private to this loader.
            self.bus.load_ram(pa, &data[copied..copied + count])?;
            copied += count;
            at += chunk as u64;
        }
        Ok(())
    }
}

/// Takes ownership of a fresh bus, already initialized with a supervisor
/// at physical zero. Partial frame allocation cannot escape on failure.
pub fn start<'a, B: BootMemory>(
    mut bus: B,
    supervisor_bytes: usize,
    entry: Entry,
    regions: impl IntoIterator<Item = Region<'a>>,
    cached: bool,
) -> Result<Machine<B>, String> {
    let kernel_end = u32::try_from(supervisor_bytes)
        .map_err(|_| "handler too large")?
        .checked_next_multiple_of(PAGE)
        .ok_or("handler too large")?;
    let ksp = kernel_end.checked_add(PAGE).ok_or("handler too large")?;
    let next = ksp.checked_add(PAGE).ok_or("handler too large")?;
    if next as usize > bus.ram_size() {
        return Err("insufficient RAM for kernel stack and page tables".into());
    }
    let mut frames = Frames {
        bus: &mut bus,
        next: u64::from(next),
        root: ksp,
    };
    for region in regions {
        frames.region(region.address, region.size, region.data, region.rights)?;
    }
    let mut machine = Machine::new(bus, cached);
    let state = &mut machine.cpu.state;
    state.ksp = ksp;
    state.usp = entry.sp;
    state.ptbr = ksp;
    state.asid = 1;
    state.mode = Mode::User;
    state.ie = true;
    state.pc = entry.pc;
    state.set_reg(0, entry.start_block);
    Ok(machine)
}
