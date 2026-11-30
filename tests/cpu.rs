use std::cell::Cell;

use dcpu32::board::Board;
use dcpu32::cpu::{Cpu, RunState, Step};
use dcpu32::ports::{Bus, BusError, Mode, Width};
use dcpu32::runtime::Machine;

const USER_PC: u32 = 0x0040_0000;
const DATA: u32 = USER_PC + 4096;
type Computer = Machine<Board>;

fn put(m: &mut Computer, pa: u32, word: u32) {
    m.bus.write(pa, Width::Word, word, Mode::Kernel).unwrap();
}

fn user(cached: bool, word: u32) -> Computer {
    let mut m = Machine::new(Board::new(16 << 20, &[]).unwrap(), cached);
    for (a, v) in [
        (0x100, 0xbc000000),
        (0x1004, 0x2001),
        (0x2000, 0x301b),
        (0x2004, 0x4013),
        (0x3000, word),
    ] {
        put(&mut m, a, v);
    }
    let s = &mut m.cpu.state;
    s.mode = Mode::User;
    s.ie = true;
    s.pc = USER_PC;
    s.tvec = 0x100;
    s.usp = 0xfffffff1;
    s.ksp = 0x9000;
    s.asid = 7;
    s.ptbr = 0x1000;
    m
}

fn fault(m: &mut Computer, cause: u32, badaddr: u32, epc: u32) {
    assert_eq!(m.step(), Step::Exception);
    let s = &m.cpu.state;
    assert_eq!(
        (s.mode, s.cause, s.badaddr, s.epc),
        (Mode::Kernel, cause, badaddr, epc)
    );
    assert_eq!(
        (s.pc, s.estatus, s.ie, s.reg(15)),
        (0x100, 1, false, 0x9000)
    );
}

fn invalidate_and_return(m: &mut Computer) {
    put(m, 0x100, 0xc0000000);
    put(m, 0x104, 0xbc000000);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.cpu.state.mode, Mode::User);
}

#[test]
fn sys_and_precise_copy_on_write() {
    for cache in [false, true] {
        let mut m = user(cache, 0xb0000000);
        assert_eq!(m.step(), Step::Retired);
        let s = &m.cpu.state;
        assert_eq!(
            (s.epc, s.cause, s.estatus, s.ksp, s.usp),
            (USER_PC + 4, 1, 1, 0x9000, 0xfffffff1)
        );
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(
            (m.cpu.state.pc, m.cpu.state.reg(15), m.cpu.state.ie),
            (USER_PC + 4, 0xfffffff1, true)
        );
        put(&mut m, 0x3004, 0x7c040000);
        m.cpu.state.set_reg(0, 0xfeedface);
        m.cpu.state.set_reg(1, DATA);
        fault(&mut m, 9, DATA, USER_PC + 4);
        assert_eq!(m.bus.ram_word(0x4000), Some(0));
        put(&mut m, 0x2004, 0x5017);
        invalidate_and_return(&mut m);
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(m.bus.ram_word(0x5000), Some(0xfeedface));
        assert_eq!(m.bus.ram_word(0x4000), Some(0));
    }
}

#[test]
fn cas_requires_write_permission_before_comparing() {
    for cache in [true, false] {
        let word = 0xa4048000;
        let mut m = user(cache, word);
        put(&mut m, 0x3004, word);
        m.cpu.state.set_reg(0, 1);
        m.cpu.state.set_reg(1, DATA);
        m.cpu.state.set_reg(2, 2);
        fault(&mut m, 9, DATA, USER_PC);
        assert_eq!(m.cpu.state.reg(0), 1);
        put(&mut m, 0x2004, 0x4017);
        invalidate_and_return(&mut m);
        assert_eq!(m.step(), Step::Retired);
        assert_eq!((m.cpu.state.reg(0), m.bus.ram_word(0x4000)), (0, Some(0)));
        assert_eq!(m.step(), Step::Retired);
        assert_eq!((m.cpu.state.reg(0), m.bus.ram_word(0x4000)), (0, Some(2)));
    }
}

#[test]
fn asid_reuse_and_revocation() {
    // Same load at the same virtual PC in all three processes.
    for cached in [false, true] {
        let mut m = user(cached, 0x70040000); // LDW A,[B]
        m.cpu.state.set_reg(1, DATA);
        put(&mut m, 0x4000, 0x11111111);
        put(&mut m, 0x6000, 0x22222222);
        put(&mut m, 0x7004, 0x8001);
        put(&mut m, 0x8000, 0x301b);
        put(&mut m, 0x8004, 0x6013);
        for (asid, root, value) in [(7, 0x1000, 0x11111111), (8, 0x7000, 0x22222222)] {
            let s = &mut m.cpu.state;
            s.asid = asid;
            s.ptbr = root;
            s.pc = USER_PC;
            assert_eq!(m.step(), Step::Retired);
            assert_eq!(m.cpu.state.reg(0), value);
        }
        let s = &mut m.cpu.state;
        s.asid = 7;
        s.mode = Mode::Kernel;
        s.pc = 0x100;
        s.epc = USER_PC;
        s.estatus = 1;
        invalidate_and_return(&mut m);
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(m.cpu.state.reg(0), 0x22222222);
        put(&mut m, 0x8004, 0);
        let s = &mut m.cpu.state;
        s.mode = Mode::Kernel;
        s.pc = 0x100;
        invalidate_and_return(&mut m);
        fault(&mut m, 8, DATA, USER_PC);
    }
}

#[test]
fn tlbi_preserves_cached_entries_of_other_asids() {
    struct TracedBoard {
        board: Board,
        leaf_reads: Cell<usize>,
    }

    impl Bus for TracedBoard {
        fn ram_size(&self) -> usize {
            self.board.ram_size()
        }

        fn ram_word(&self, addr: u32) -> Option<u32> {
            if addr == 0x2004 || addr == 0x6004 {
                self.leaf_reads.set(self.leaf_reads.get() + 1);
            }
            self.board.ram_word(addr)
        }

        fn read(&mut self, pa: u32, width: Width, mode: Mode) -> Result<u32, BusError> {
            self.board.read(pa, width, mode)
        }

        fn write(&mut self, pa: u32, width: Width, value: u32, mode: Mode) -> Result<(), BusError> {
            self.board.write(pa, width, value, mode)
        }

        fn pending(&self) -> u32 {
            self.board.pending()
        }
    }

    let mut m = user(true, 0x70040000); // LDW A,[B]
    for (addr, word) in [
        (0x100, 0xc0000000), // TLBI
        (0x4000, 11),
        (0x5004, 0x6001),
        (0x6000, 0x301b),
        (0x6004, 0x7013),
        (0x7000, 22),
    ] {
        put(&mut m, addr, word);
    }
    let Machine { mut cpu, bus, .. } = m;
    let mut bus = TracedBoard {
        board: bus,
        leaf_reads: Cell::new(0),
    };
    cpu.state.set_reg(1, DATA);

    let load = |cpu: &mut Cpu, bus: &mut TracedBoard, asid, ptbr| {
        cpu.state.asid = asid;
        cpu.state.ptbr = ptbr;
        cpu.state.pc = USER_PC;
        cpu.state.mode = Mode::User;
        assert_eq!(cpu.step(bus), Step::Retired);
        cpu.state.reg(0)
    };
    assert_eq!(load(&mut cpu, &mut bus, 7, 0x1000), 11);
    assert_eq!(load(&mut cpu, &mut bus, 8, 0x5000), 22);
    assert_eq!(bus.leaf_reads.get(), 2);

    bus.write(0x2004, Width::Word, 0x7013, Mode::Kernel).unwrap();
    cpu.state.asid = 7;
    cpu.state.pc = 0x100;
    cpu.state.mode = Mode::Kernel;
    assert_eq!(cpu.step(&mut bus), Step::Retired);

    assert_eq!(load(&mut cpu, &mut bus, 8, 0x5000), 22);
    assert_eq!(bus.leaf_reads.get(), 2);
    assert_eq!(load(&mut cpu, &mut bus, 7, 0x1000), 22);
    assert_eq!(bus.leaf_reads.get(), 3);
}

#[test]
fn exception_order_and_fatal() {
    for cache in [true, false] {
        for (word, cause) in [(0xb4000009, 3), (0xb0000001, 2)] {
            let mut m = user(cache, word);
            fault(&mut m, cause, word, USER_PC);
        }
        let mut m = user(cache, 0xa3800000);
        m.cpu.state.set_reg(0, 3);
        m.cpu.state.set_reg(14, 0x44);
        fault(&mut m, 4, 3, USER_PC);
        assert_eq!(m.cpu.state.reg(14), 0x44);
        assert_eq!(m.step(), Step::Retired);
        m.cpu.state.set_reg(0, 0x80000000);
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(m.cpu.state.reg(14), USER_PC + 4);
        fault(&mut m, 7, 0x80000000, 0x80000000);
        let mut m = user(cache, 0x7c040000);
        m.cpu.state.set_reg(1, 0x80000001);
        fault(&mut m, 6, 0x80000001, USER_PC);
        let mut m = user(cache, 0xb0000000);
        m.cpu.state.tvec = 0x80000000;
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(m.step(), Step::Exception);
        assert_eq!(
            (
                m.cpu.state.run,
                m.cpu.state.cause,
                m.cpu.state.epc,
                m.cpu.state.badaddr
            ),
            (RunState::Fatal, 10, 0x80000000, 0x80000000)
        );
        assert_eq!(m.step(), Step::Idle);
    }
}

#[test]
fn every_user_pte_encoding_matches_the_access_matrix() {
    const OLD: u32 = 0x1234_5678;
    const NEW: u32 = 0xfeed_face;
    for cached in [false, true] {
        for (name, instruction, allowed, new_data, fault_code) in [
            ("fetch", 0, &[0x19, 0x1b][..], OLD, 7),
            ("read", 0x70040000, &[0x13, 0x17, 0x1b][..], OLD, 8),
            ("write", 0x7c040000, &[0x17][..], NEW, 9),
            ("cas", 0xa4048000, &[0x17][..], NEW, 9),
        ] {
            let mut m = user(cached, instruction);
            let mut initial = m.cpu.state.clone();
            initial.set_reg(0, if name == "cas" { OLD } else { NEW });
            initial.set_reg(1, DATA);
            initial.set_reg(2, NEW);
            let (slot, frame, address) = if name == "fetch" {
                (0x2000, 0x3000, USER_PC)
            } else {
                (0x2004, 0x4000, DATA)
            };

            for flags in 0..0x1000 {
                let permitted = allowed.contains(&flags);
                put(&mut m, slot, frame | flags);
                m.cpu = Cpu::new(cached);
                for attempt in 0..2 {
                    // Replay the second access with the same PTE and any TLB entry
                    // filled by the first access. Only reset architected state and data.
                    m.cpu.state = initial.clone();
                    put(&mut m, 0x4000, OLD);
                    let expected = if permitted { Step::Retired } else { Step::Exception };
                    assert_eq!(m.step(), expected, "{name}: PTE {flags:#05x}, cached={cached}, attempt={attempt}");
                    let state = &m.cpu.state;
                    if permitted {
                        assert_eq!((state.mode, state.pc), (Mode::User, USER_PC + 4));
                        if matches!(name, "read" | "cas") {
                            assert_eq!(state.reg(0), OLD);
                        }
                    } else {
                        assert_eq!(
                            (state.mode, state.cause, state.epc, state.badaddr, state.reg(0)),
                            (Mode::Kernel, fault_code, USER_PC, address, initial.reg(0)),
                        );
                    }
                    assert_eq!(m.bus.ram_word(0x4000), Some(if permitted { new_data } else { OLD }));
                    assert_eq!(m.bus.ram_word(slot), Some(frame | flags));
                }
            }
        }
    }
}

#[test]
fn page_walk_and_mmio_never_consume_input_on_fault() {
    for cache in [true, false] {
        for (pte, word, cause) in [
            (0xffff0017, 0x70040000, 11),
            (0xffff2017, 0x60040000, 11),
            (0xffff201b, 0x70040000, 11),
            (0xffff2017, 0xa4048000, 12),
        ] {
            let mut m = user(cache, word);
            put(&mut m, 0x2004, pte);
            m.cpu.state.set_reg(1, DATA);
            m.bus.receive(42);
            fault(&mut m, cause, DATA, USER_PC);
            assert_eq!(m.bus.read(0xffff2000, Width::Word, Mode::Kernel), Ok(42));
        }
        let mut m = user(cache, 0x70040000);
        put(&mut m, 0x2004, 0xffff2017);
        m.cpu.state.set_reg(1, DATA);
        m.bus.receive(42);
        assert_eq!(m.step(), Step::Retired);
        assert_eq!(m.cpu.state.reg(0), 42);
        assert_eq!(
            m.bus.read(0xffff2000, Width::Word, Mode::Kernel),
            Ok(u32::MAX)
        );
        let mut m = user(cache, 0);
        m.cpu.state.ptbr = 0xffff2000;
        m.bus.receive(42);
        fault(&mut m, 7, USER_PC, USER_PC);
        assert_eq!(m.bus.read(0xffff2000, Width::Word, Mode::Kernel), Ok(42));
    }
}

#[test]
fn irq_precise_restart_and_wakeup() {
    let mut m = user(true, 0);
    put(&mut m, 0xffff000c, 1);
    put(&mut m, 0xffff1008, 2);
    put(&mut m, 0xffff1010, 1);
    m.bus.tick(2);
    fault(&mut m, 0x80000000, 0, USER_PC);
    put(&mut m, 0xffff0014, 1);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.cpu.state.pc, USER_PC);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.cpu.state.pc, USER_PC + 4);
    let mut m = Machine::new(
        Board::new(16 << 20, &0xc4000000u32.to_le_bytes()).unwrap(),
        true,
    );
    put(&mut m, 4, 0xc8000000);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.cpu.state.run, RunState::Waiting);
    assert_eq!(m.step(), Step::Idle);
    put(&mut m, 0xffff000c, 1);
    put(&mut m, 0xffff1010, 1);
    assert_eq!(m.step(), Step::Retired);
    assert_eq!(m.cpu.state.run, RunState::Halted);
}
