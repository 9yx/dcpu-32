//! Release workloads for the v1 ABI. Guest assembly is the benchmark input.
use dcpu32::{
    assembler::assemble,
    board::Board,
    cpu::{RunState, Step},
    ports::{Bus, Mode, Width},
    runtime::Machine,
};
use std::time::Instant;

const CLIENT: u32 = 0x400000;
const SERVER_SHARED: u32 = CLIENT + 4096;
const DATA: u32 = 0x800000;
const PHYS_DATA: u32 = 0x200000;
const CLIENT_CODE: u32 = 0x10000;
const SERVER_CODE: u32 = 0x11000;
const CLIENT_ROOT: u32 = 0x1000;
const SERVER_ROOT: u32 = 0x2000;
const CLIENT_PT: u32 = 0x3000;
const SERVER_PT: u32 = 0x4000;
const CLIENT_FRAME: u32 = 0xa000;
const SERVER_FRAME: u32 = 0xa080;
const STACK: u32 = 0x600000;
const MIB: u32 = 1 << 20;
const REPEATS: u32 = 100_000;
const STEP_LIMIT: u64 = 50_000_000;
type Vm = Machine<Board>;

const ARITH: &str = "
loop: MUL A,A,C
    ADD A,A,X
    BGES A,ZERO,positive
    ADDI B,B,1
positive: ADDI I,I,-1
    BNE I,ZERO,loop
    SYS";

const COPY: &str = "
outer: SET A,I
    SET B,J
inner: LDW C,[A]
    STW C,[B]
    ADDI A,A,4
    ADDI B,B,4
    BNE A,X,inner
    ADDI Y,Y,-1
    BNE Y,ZERO,outer
    SYS";

const CALL: &str = "
loop: CALL inc
    ADDI I,I,-1
    BNE I,ZERO,loop
    SYS
inc: ADDI A,A,1
    RET";

const CAS_HIT: &str = "
loop: SET B,I
    ADDI C,I,1
    CAS B,A,C
    BNE B,I,fail
    ADDI I,I,1
    BNE I,J,loop
    SYS
fail: ADDI I,ZERO,-1
    SYS";

const CAS_MISS: &str = "
loop: ADDI B,ZERO,1
    CAS B,A,C
    BNE B,ZERO,fail
    ADDI I,I,1
    BNE I,J,loop
    SYS
fail: ADDI I,ZERO,-1
    SYS";

const SYSCALL: &str = "
loop: ADDI EX,ZERO,1
    SYS
    ADDI I,I,-1
    BNE I,ZERO,loop
    SET EX,ZERO
    SYS";
const SYS_KERNEL: &str = "
    BEQ EX,ZERO,done
    ADDI B,B,1
    SET EX,ZERO
    ERET
done: HALT";

// The client writes each reply to a separate slot. Inspection of the full log
// happens after timing, so every reply is observable without a host callback.
const IPC_CLIENT: &str = "
loop: ADDI A,ZERO,1
    SET B,I
    ADDI C,I,1
    ADDI X,I,2
    ADDI Y,I,3
    ADDI EX,ZERO,1
    JMP request
    .org 0x80
request: SYS
    STW B,[J]
    STW C,[J+4]
    STW X,[J+8]
    STW Y,[J+12]
    ADDI J,J,16
    ADDI I,I,1
    BNE I,R8,loop
    SET EX,ZERO
    SYS";

const IPC_SERVER: &str = "
handle: ADDI B,B,7
    ADDI C,C,7
    ADDI X,X,7
    ADDI Y,Y,7
    ADDI I,I,1
    ADDI EX,ZERO,2
    SYS
    JMP handle";

// Software switch for one endpoint with two ready threads. Its message registers
// stay live across dispatch. Eight other GPRs, USP, and the continuation are
// saved per thread. The banked KSP is independent of either USP.
fn ipc_kernel(same_space: bool) -> String {
    let switch_space = if same_space {
        ""
    } else {
        "
        LDW EX,[R10+40]
        CSRW PTBR,EX
        LDW EX,[R10+44]
        CSRW ASID,EX"
    };
    format!(
        "
        BEQ EX,ZERO,done
        STW Z,[SP]
        STW R10,[SP+4]
        ADDI R10,ZERO,1
        BNE A,R10,bad_endpoint
        BNE EX,R10,reply
        LI Z,{CLIENT_FRAME}
        LI R10,{SERVER_FRAME}
        JMP switch
    reply: LI Z,{SERVER_FRAME}
        LI R10,{CLIENT_FRAME}
    switch: CSRR EX,EPC
        STW EX,[Z]
        CSRR EX,USP
        STW EX,[Z+4]
        LDW EX,[SP]
        STW EX,[Z+8]
        STW I,[Z+12]
        STW J,[Z+16]
        STW R8,[Z+20]
        STW R9,[Z+24]
        LDW EX,[SP+4]
        STW EX,[Z+28]
        STW TP,[Z+32]
        STW L,[Z+36]
        {switch_space}
        LDW EX,[R10]
        CSRW EPC,EX
        LDW EX,[R10+4]
        CSRW USP,EX
        LDW Z,[R10+8]
        LDW I,[R10+12]
        LDW J,[R10+16]
        LDW R8,[R10+20]
        LDW R9,[R10+24]
        LDW TP,[R10+32]
        LDW L,[R10+36]
        LDW R10,[R10+28]
        SET EX,ZERO
        ERET
    bad_endpoint: ADDI I,ZERO,-1
    done: HALT"
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Alu,
    Copy,
    Call,
    Sys,
    IpcShared,
    IpcSplit,
    CasHit,
    CasMiss,
}

impl Work {
    fn name(self) -> &'static str {
        match self {
            Self::Alu => "alu",
            Self::Copy => "copy",
            Self::Call => "call",
            Self::Sys => "sys",
            Self::IpcShared => "ipc_shared",
            Self::IpcSplit => "ipc_split",
            Self::CasHit => "cas_hit",
            Self::CasMiss => "cas_miss",
        }
    }
    fn units(self) -> u32 {
        match self {
            Self::Alu | Self::Call => 1_000_000,
            Self::Copy => 16 * MIB,
            _ => REPEATS,
        }
    }
}

fn write(vm: &mut Vm, addr: u32, value: u32) {
    vm.bus
        .write(addr, Width::Word, value, Mode::Kernel)
        .unwrap();
}
fn install(vm: &mut Vm, phys: u32, code: &[u8]) {
    assert!(code.len() <= 4096 && code.len() % 4 == 0);
    for (i, bytes) in code.chunks_exact(4).enumerate() {
        write(
            vm,
            phys + i as u32 * 4,
            u32::from_le_bytes(bytes.try_into().unwrap()),
        );
    }
}
fn map(vm: &mut Vm, root: u32, table: u32, va: u32, pa: u32, flags: u32) {
    write(vm, root + (va >> 22) * 4, table | 1);
    write(vm, table + ((va >> 12) & 1023) * 4, pa | flags);
}

fn prepare(work: Work, cached: bool) -> Vm {
    let guest = match work {
        Work::Alu => ARITH,
        Work::Copy => COPY,
        Work::Call => CALL,
        Work::Sys => SYSCALL,
        Work::CasHit => CAS_HIT,
        Work::CasMiss => CAS_MISS,
        Work::IpcShared | Work::IpcSplit => IPC_CLIENT,
    };
    let kernel = match work {
        Work::IpcShared | Work::IpcSplit => ipc_kernel(work == Work::IpcShared),
        Work::Sys => SYS_KERNEL.to_owned(),
        _ => "HALT".to_owned(),
    };
    let board = Board::new(16 << 20, &assemble(&kernel).unwrap()).unwrap();
    let mut vm = Vm::new(board, cached);
    install(&mut vm, CLIENT_CODE, &assemble(guest).unwrap());
    map(&mut vm, CLIENT_ROOT, CLIENT_PT, CLIENT, CLIENT_CODE, 0x1b);
    map(&mut vm, CLIENT_ROOT, CLIENT_PT, STACK, 0x14000, 0x17);
    let data_size = match work {
        Work::Copy => 2 * MIB,
        Work::IpcShared | Work::IpcSplit => 16 * REPEATS,
        Work::CasHit | Work::CasMiss => 4,
        _ => 0,
    };
    for offset in (0..data_size).step_by(4096) {
        map(
            &mut vm,
            CLIENT_ROOT,
            0x5000,
            DATA + offset,
            PHYS_DATA + offset,
            0x17,
        );
    }
    let s = &mut vm.cpu.state;
    s.pc = CLIENT;
    s.ptbr = CLIENT_ROOT;
    s.asid = 1;
    s.mode = Mode::User;
    s.ie = true;
    s.ksp = 0x9000;
    s.usp = STACK + 4096;
    match work {
        Work::Alu => {
            s.set_reg(0, 1);
            s.set_reg(2, 1664525);
            s.set_reg(3, 1013904223);
            s.set_reg(6, work.units());
        }
        Work::Copy => {
            s.set_reg(6, DATA);
            s.set_reg(7, DATA + MIB);
            s.set_reg(3, DATA + MIB);
            s.set_reg(4, 16);
            for i in 0..MIB / 4 {
                write(&mut vm, PHYS_DATA + 4 * i, i ^ 0xdeadbeef);
            }
        }
        Work::Call => s.set_reg(6, work.units()),
        Work::Sys => {
            s.set_reg(11, 1);
            s.set_reg(6, REPEATS);
        }
        Work::CasHit | Work::CasMiss => {
            s.set_reg(0, DATA);
            s.set_reg(2, 2);
            s.set_reg(7, REPEATS);
        }
        Work::IpcShared | Work::IpcSplit => {
            s.set_reg(7, DATA);
            s.set_reg(8, REPEATS);
            let shared = work == Work::IpcShared;
            let (root, pt, va, asid, stack) = if shared {
                (CLIENT_ROOT, CLIENT_PT, SERVER_SHARED, 1, STACK + 4096)
            } else {
                (SERVER_ROOT, SERVER_PT, CLIENT, 2, STACK)
            };
            install(&mut vm, SERVER_CODE, &assemble(IPC_SERVER).unwrap());
            map(&mut vm, root, pt, va, SERVER_CODE, 0x1b);
            map(&mut vm, root, pt, stack, 0x15000, 0x17);
            write(&mut vm, SERVER_FRAME, va);
            write(&mut vm, SERVER_FRAME + 4, stack + 4096);
            write(&mut vm, SERVER_FRAME + 40, root);
            write(&mut vm, SERVER_FRAME + 44, asid);
            write(&mut vm, CLIENT_FRAME + 40, CLIENT_ROOT);
            write(&mut vm, CLIENT_FRAME + 44, 1);
        }
    }
    vm
}

fn validate(work: Work, vm: &Vm) {
    let s = &vm.cpu.state;
    assert_eq!(s.run, RunState::Halted);
    assert_eq!(s.cause, 1); // final SYS takes the explicit shutdown path
    assert_eq!((s.usp, s.ksp), (STACK + 4096, 0x9000));
    match work {
        Work::Alu => assert_eq!((s.reg(0), s.reg(1)), (0x15d54c41, 500492)),
        Work::Copy => {
            assert_eq!(s.reg(4), 0);
            for i in 0..MIB / 4 {
                assert_eq!(
                    vm.bus.ram_word(PHYS_DATA + MIB + 4 * i),
                    Some(i ^ 0xdeadbeef)
                );
            }
        }
        Work::Call => assert_eq!(s.reg(0), work.units()),
        Work::Sys => assert_eq!((s.reg(1), s.reg(6)), (REPEATS, 0)),
        Work::CasHit | Work::CasMiss => {
            assert_eq!(s.reg(6), REPEATS);
            assert_eq!(
                vm.bus.ram_word(PHYS_DATA),
                Some(if work == Work::CasHit { REPEATS } else { 0 })
            );
        }
        Work::IpcShared | Work::IpcSplit => {
            assert_eq!((s.asid, s.ptbr, s.reg(6)), (1, CLIENT_ROOT, REPEATS));
            assert_eq!(vm.bus.ram_word(SERVER_FRAME + 12), Some(REPEATS));
            for i in 0..REPEATS {
                for field in 0..4 {
                    assert_eq!(
                        vm.bus.ram_word(PHYS_DATA + 16 * i + 4 * field),
                        Some(i + field + 7)
                    );
                }
            }
        }
    }
}

fn sample(work: Work, cached: bool) -> (u128, u64) {
    let mut vm = prepare(work, cached);
    let start = Instant::now();
    let (steps, retired) = vm.run(STEP_LIMIT);
    let ns = start.elapsed().as_nanos();
    assert_eq!(steps, retired);
    validate(work, &vm);
    (ns, retired)
}

fn quantile(sorted: &[u128], percentile: usize) -> u128 {
    sorted[(sorted.len() * percentile).div_ceil(100) - 1]
}

// Separate run measures an individual request boundary to the resumption of
// its caller, before the four stores. Checking the boundary adds overhead.
fn individual_ipc(work: Work, cached: bool) {
    let mut vm = prepare(work, cached);
    let mut since = None;
    let mut latencies = Vec::with_capacity(REPEATS as usize);
    for _ in 0..STEP_LIMIT {
        let s = &vm.cpu.state;
        if s.mode == Mode::User && s.asid == 1 {
            if s.pc == CLIENT + 0x80 {
                since = Some(Instant::now());
            }
            if s.pc == CLIENT + 0x84 {
                latencies.push(
                    since
                        .take()
                        .expect("reply with no request")
                        .elapsed()
                        .as_nanos(),
                );
            }
        }
        if vm.step() == Step::Idle {
            break;
        }
    }
    validate(work, &vm);
    assert_eq!(latencies.len(), REPEATS as usize);
    latencies.sort_unstable();
    println!(
        "latency {} count={} p50_ns={} p99_ns={}",
        work.name(),
        latencies.len(),
        quantile(&latencies, 50),
        quantile(&latencies, 99)
    );
}

fn main() {
    let samples = std::env::var("DCPU_BENCH_SAMPLES")
        .map_or(15, |s| s.parse::<usize>().expect("positive sample count"));
    assert!(samples > 0);
    let cached = match std::env::var("DCPU_BENCH_CACHE").as_deref() {
        Err(_) | Ok("on") => true,
        Ok("off") => false,
        _ => panic!("DCPU_BENCH_CACHE must be on or off"),
    };
    println!("cache={cached} warmups=3 samples={samples}");
    for work in [
        Work::Alu,
        Work::Copy,
        Work::Sys,
        Work::IpcSplit,
        Work::IpcShared,
        Work::CasHit,
        Work::CasMiss,
        Work::Call,
    ] {
        for _ in 0..3 {
            sample(work, cached);
        }
        let mut times = Vec::with_capacity(samples);
        let mut instructions = 0;
        for n in 0..samples {
            let (ns, retired) = sample(work, cached);
            if n > 0 {
                assert_eq!(instructions, retired);
            }
            instructions = retired;
            times.push(ns);
        }
        println!("raw {} elapsed_ns={times:?}", work.name());
        times.sort_unstable();
        let median = quantile(&times, 50) as f64;
        println!(
            "median {} units={} retired={} ns_per_unit={:.2} mips={:.2} mib_per_s={:.2}",
            work.name(),
            work.units(),
            instructions,
            median / f64::from(work.units()),
            instructions as f64 * 1000.0 / median,
            if work == Work::Copy {
                16e9 / median
            } else {
                0.0
            }
        );
        if matches!(work, Work::IpcShared | Work::IpcSplit) {
            individual_ipc(work, cached);
        }
    }
}
