use dcpu32::assembler::assemble;
use dcpu32::board::{Board, UART};
use dcpu32::cpu::{RunState, Step};
use dcpu32::ports::{Bus, Mode, Width};
use dcpu32::runtime::Machine;

type Vm = Machine<Board>;

struct Pair {
    fast: Vm,
    reference: Vm,
}

impl Pair {
    fn new() -> Self {
        let vm = || Machine::new(Board::new(16 << 20, &[]).unwrap(), true);
        let mut fast = vm();
        fast.cpu.set_block_cache(true);
        Self { fast, reference: vm() }
    }

    fn both(&mut self, configure: impl Fn(&mut Vm)) {
        configure(&mut self.fast);
        configure(&mut self.reference);
    }

    fn write(&mut self, address: u32, word: u32) {
        self.both(|vm| vm.bus.write(address, Width::Word, word, Mode::Kernel).unwrap());
    }

    fn code(&mut self, address: u32, source: &str) {
        let bytes = assemble(source).unwrap();
        for (i, word) in bytes.chunks_exact(4).enumerate() {
            self.write(address + 4 * i as u32, u32::from_le_bytes(word.try_into().unwrap()));
        }
    }

    fn run(&mut self, budget: u64) -> (u64, u64) {
        let mut expected = (0, 0);
        for _ in 0..budget {
            match self.reference.step() {
                Step::Idle => break,
                Step::Retired => expected.1 += 1,
                Step::Exception => {}
            }
            expected.0 += 1;
        }
        let actual = self.fast.run(budget);
        assert_eq!(actual, expected);
        assert_eq!(self.fast.cpu.state, self.reference.cpu.state);
        assert_eq!(self.fast.bus.pending(), self.reference.bus.pending());
        actual
    }
}

#[test]
fn budget_cuts_inside_loop_and_wait_restarts() {
    let mut pair = Pair::new();
    pair.code(0, "ADDI B,ZERO,70\nloop: ADDI A,A,1\nADD C,C,A\nSTW C,[I]\nBNE A,B,loop\nWFI\nHALT");
    pair.both(|vm| vm.cpu.state.set_reg(6, 0x3000));
    for n in [0, 1, 2, 4, 17, 127, 256] {
        pair.run(n);
        assert_eq!(pair.fast.bus.ram_word(0x3000), pair.reference.bus.ram_word(0x3000));
    }
    assert_eq!(pair.fast.bus.ram_word(0x3000), Some(2485));
    assert_eq!(pair.fast.cpu.state.run, RunState::Waiting);
    assert_eq!(pair.run(10), (0, 0));
    pair.write(0xffff000c, 1);
    pair.write(0xffff1010, 1);
    assert_eq!(pair.run(10), (1, 1));
    assert_eq!(pair.fast.cpu.state.run, RunState::Halted);
    assert_eq!(pair.run(1), (0, 0));
}

#[test]
fn mmio_write_delivers_irq_before_next_instruction() {
    let mut pair = Pair::new();
    pair.code(0, "ADDI A,ZERO,2\nSTW A,[B]\nADDI C,C,1\nHALT");
    pair.code(0x100, "HALT");
    pair.write(UART + 12, 1);
    pair.both(|vm| {
        vm.bus.receive(65);
        vm.cpu.state.ie = true;
        vm.cpu.state.tvec = 0x100;
        vm.cpu.state.set_reg(1, 0xffff000c);
    });
    assert_eq!(pair.run(4), (4, 3));
    let state = &pair.fast.cpu.state;
    assert_eq!((state.epc, state.cause, state.reg(2)), (8, 0x80000000, 0));
}

const USER: u32 = 0x400000;

fn user(vm: &mut Vm, asid: u16, root: u32, pc: u32) {
    vm.cpu.state.mode = Mode::User;
    vm.cpu.state.ie = true;
    vm.cpu.state.asid = asid;
    vm.cpu.state.ptbr = root;
    vm.cpu.state.pc = pc;
    vm.cpu.state.tvec = 0x100;
}

#[test]
fn user_fetch_fault_at_next_page_is_precise() {
    let mut pair = Pair::new();
    pair.write(0x1004, 0x2001);
    pair.write(0x2000, 0x301b);
    pair.code(0x3ff8, "ADDI A,A,3\nADDI A,A,4");
    pair.both(|vm| user(vm, 7, 0x1000, USER + 4088));
    assert_eq!(pair.run(2), (2, 2));
    assert_eq!(pair.fast.cpu.state.reg(0), 7);
    assert_eq!(pair.run(1), (1, 0));
    let s = &pair.fast.cpu.state;
    assert_eq!((s.cause, s.epc, s.badaddr), (7, USER + 4096, USER + 4096));
}

#[test]
fn code_identity_survives_asid_switch_remap_and_trace_fence() {
    let mut pair = Pair::new();
    for (addr, word) in [
        (0x1004, 0x2001), (0x2000, 0x301b),
        (0x5004, 0x6001), (0x6000, 0x701b),
        (0x6004, 0x7017), // Writable alias of the second program.
    ] {
        pair.write(addr, word);
    }
    pair.code(0x3000, "again: ADDI A,A,1\nJMP again");
    pair.code(0x7000, "again: ADDI A,A,2\nJMP again");
    pair.code(0x7100, "STW C,[B]\nFENCEI\nJALR ZERO,A,0");
    pair.code(0x100, "TLBI");
    for (asid, root, value) in [(7, 0x1000, 1), (8, 0x5000, 2), (7, 0x1000, 1)] {
        pair.both(|vm| {
            user(vm, asid, root, USER);
            vm.cpu.state.set_reg(0, 0);
        });
        pair.run(64);
        assert_eq!(pair.fast.cpu.state.reg(0), 32 * value);
    }

    // Write via the U-mode alias, execute FENCEI through the trace adapter,
    // then resume at the already cached entry through the executable alias.
    let replacement = assemble("ADDI A,A,3").unwrap();
    let word = u32::from_le_bytes(replacement.try_into().unwrap());
    pair.both(|vm| {
        user(vm, 8, 0x5000, USER + 0x100);
        vm.cpu.state.set_reg(0, USER);
        vm.cpu.state.set_reg(1, USER + 4096);
        vm.cpu.state.set_reg(2, word);
    });
    pair.run(1);
    let mut fast_trace = String::new();
    let mut reference_trace = String::new();
    assert_eq!(pair.fast.trace_step(&mut fast_trace).unwrap(), Step::Retired);
    assert_eq!(pair.reference.trace_step(&mut reference_trace).unwrap(), Step::Retired);
    assert_eq!(fast_trace, reference_trace);
    assert_eq!(pair.run(2), (2, 2));
    assert_eq!(pair.fast.cpu.state.reg(0), USER + 3);

    // Reuse ASID 7 after changing its executable frame, then revoke execute.
    for (pte, retired) in [(0x701b, 1), (0x7013, 0)] {
        pair.write(0x2000, pte);
        pair.both(|vm| {
            vm.cpu.state.pc = 0x100;
            vm.cpu.state.asid = 7;
            vm.cpu.state.mode = Mode::Kernel;
        });
        pair.run(1);
        pair.both(|vm| {
            user(vm, 7, 0x1000, USER);
            vm.cpu.state.set_reg(0, 0);
        });
        assert_eq!(pair.run(1), (1, retired));
        if retired == 1 {
            assert_eq!(pair.fast.cpu.state.reg(0), 3);
        } else {
            assert_eq!((pair.fast.cpu.state.cause, pair.fast.cpu.state.epc), (7, USER));
        }
    }
}

#[test]
fn memory_fault_in_a_warm_block_preserves_prior_effects() {
    let mut pair = Pair::new();
    pair.write(0x1004, 0x2001);
    pair.write(0x2000, 0x301b);
    pair.write(0x2004, 0x4017);
    pair.code(0x3000, "loop: ADDI A,A,1\nSTW A,[B]\nLDW C,[X]\nADDI I,I,1\nJMP loop");
    pair.both(|vm| {
        user(vm, 7, 0x1000, USER);
        vm.cpu.state.set_reg(1, USER + 4096);
        vm.cpu.state.set_reg(3, USER + 4096);
    });
    pair.run(100);
    pair.both(|vm| vm.cpu.state.set_reg(3, USER + 8192));
    assert_eq!(pair.run(3), (3, 2));
    let s = &pair.fast.cpu.state;
    assert_eq!((s.cause, s.epc, s.badaddr), (8, USER + 8, USER + 8192));
    assert_eq!((s.reg(0), s.reg(2), s.reg(6)), (21, 20, 20));
    assert_eq!(pair.fast.bus.ram_word(0x4000), Some(21));
}

#[test]
fn warm_loop_reuses_fetches_and_respects_the_current_ram_extent() {
    // The small ROM counts actual word fetches, including speculative block fills.
    struct Rom {
        bytes: Vec<u8>,
        fetches: std::cell::Cell<u64>,
    }

    impl Bus for Rom {
        fn ram_size(&self) -> usize {
            self.bytes.len()
        }
        fn ram_word(&self, addr: u32) -> Option<u32> {
            self.fetches.set(self.fetches.get() + 1);
            let start = addr as usize;
            Some(u32::from_le_bytes(self.bytes.get(start..start + 4)?.try_into().ok()?))
        }
        fn read(&mut self, _: u32, _: Width, _: Mode) -> Result<u32, dcpu32::ports::BusError> {
            Err(dcpu32::ports::BusError)
        }
        fn write(&mut self, _: u32, _: Width, _: u32, _: Mode) -> Result<(), dcpu32::ports::BusError> {
            Err(dcpu32::ports::BusError)
        }
        fn pending(&self) -> u32 {
            0
        }
    }

    let rom = Rom {
        bytes: assemble("loop: ADDI A,A,1\nADD B,B,A\nJMP loop").unwrap(),
        fetches: Default::default(),
    };
    let mut vm = Machine::new(rom, true);
    vm.cpu.set_block_cache(true);
    assert_eq!(vm.run(3), (3, 3));
    let warm = vm.bus.fetches.get();
    assert!(warm >= 3);
    assert_eq!(vm.run(300), (300, 300));
    assert_eq!(vm.bus.fetches.get(), warm);
    vm.bus.bytes.truncate(4);
    assert_eq!(vm.run(3), (2, 1));
    assert_eq!(vm.cpu.state.run, RunState::Fatal);
    assert_eq!((vm.cpu.state.cause, vm.cpu.state.epc), (10, 4));
}
