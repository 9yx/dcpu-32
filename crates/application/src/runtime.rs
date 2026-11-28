//! Application entry points for execution and observation.
use dcpu32_domain::cpu::{Cpu, RunState, Step};
use dcpu32_domain::ports::{Bus, BusError, Mode, Width};
use core::fmt::{self, Write};

pub struct Machine<B> {
    pub cpu: Cpu,
    pub bus: B,
}

impl<B: Bus> Machine<B> {
    pub fn new(bus: B, cached: bool) -> Self {
        Self {
            cpu: Cpu::new(cached),
            bus,
        }
    }
    pub fn step(&mut self) -> Step {
        self.cpu.step(&mut self.bus)
    }

    /// Counts retired instructions and processed exceptions. An idle probe costs no steps.
    pub fn run(&mut self, budget: u64) -> (u64, u64) {
        let mut steps = 0;
        let mut retired = 0;
        while steps < budget {
            match self.step() {
                Step::Idle => break,
                Step::Retired => retired += 1,
                Step::Exception => {}
            }
            steps += 1;
        }
        (steps, retired)
    }

    /// Decimal conformance trace, emitted only if an architectural step occurred.
    pub fn trace_step(&mut self, output: &mut impl Write) -> Result<Step, fmt::Error> {
        let mut bus = ObservedBus {
            inner: &mut self.bus,
            effect: [0; 4],
        };
        let step = self.cpu.step(&mut bus);
        if step == Step::Idle {
            return Ok(step);
        }
        let s = &self.cpu.state;
        let run = match s.run {
            RunState::Running => 0,
            RunState::Waiting => 1,
            RunState::Halted => 2,
            RunState::Fatal => 3,
        };
        write!(
            output,
            "{} {} {} {}",
            s.pc,
            (s.mode == Mode::Kernel) as u8,
            s.ie as u8,
            run
        )?;
        for i in 0..16 {
            write!(output, " {}", s.reg(i))?;
        }
        for field in [
            s.tvec,
            s.epc,
            s.estatus,
            s.cause,
            s.badaddr,
            s.ptbr,
            s.asid.into(),
            s.usp,
            bus.pending(),
            s.ksp,
        ] {
            write!(output, " {field}")?;
        }
        for field in bus.effect {
            write!(output, " {field}")?;
        }
        writeln!(output)?;
        Ok(step)
    }
}

struct ObservedBus<'a, B> {
    inner: &'a mut B,
    effect: [u32; 4],
}

impl<B: Bus> Bus for ObservedBus<'_, B> {
    fn ram_size(&self) -> usize {
        self.inner.ram_size()
    }
    fn ram_word(&self, addr: u32) -> Option<u32> {
        self.inner.ram_word(addr)
    }
    fn pending(&self) -> u32 {
        self.inner.pending()
    }
    fn read(&mut self, pa: u32, width: Width, mode: Mode) -> Result<u32, BusError> {
        let value = self.inner.read(pa, width, mode)?;
        if pa as usize >= self.inner.ram_size() {
            self.effect = [2, pa, width.bytes() as u32, value];
        }
        Ok(value)
    }
    fn write(&mut self, pa: u32, width: Width, value: u32, mode: Mode) -> Result<(), BusError> {
        self.inner.write(pa, width, value, mode)?;
        let tag = if (pa as usize) < self.inner.ram_size() {
            1
        } else {
            3
        };
        let data = match width {
            Width::Byte => value & 255,
            Width::Half => value & 65535,
            Width::Word => value,
        };
        self.effect = [tag, pa, width.bytes() as u32, data];
        Ok(())
    }
}
