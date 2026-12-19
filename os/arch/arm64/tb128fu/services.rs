//! Privileged board operations. The caller supplies only an authorized opcode.
//! Each reply overwrites exactly the words defined by that operation.
use dcpu32_arm64::board_call::BoardCall::{self, *};
use super::{adreno, memory, CAN_RESET};
use dcpu32_khaje::{adreno_cp, gpu_memory, gpucc, rpm};
use core::{arch::asm, ptr};

fn words(dst: &mut [u64], values: impl IntoIterator<Item = u32>) {
    for (out, value) in dst.iter_mut().zip(values) {
        *out = u64::from(value);
    }
}

fn optional<const N: usize>(dst: &mut [u64], values: Option<[u32; N]>) {
    dst[0] = values.is_some() as u64;
    if let Some(values) = values {
        words(&mut dst[1..], values);
    }
}

pub(crate) unsafe fn dispatch(op: BoardCall, out: &mut [u64; 31]) {
    match op {
        #[cfg(feature = "worker-probe")]
        WorkerProbe => out[0] = (CPUS == 8 && crate::monitor::arm_workers()) as u64,
        #[cfg(not(feature = "worker-probe"))]
        WorkerProbe => out[0] = 0,
        #[cfg(feature = "tablet-smp")]
        WorkerStats => words(out, crate::monitor::worker_stats()),
        #[cfg(not(feature = "tablet-smp"))]
        WorkerStats => words(out, [0; 8]),
        #[cfg(feature = "tablet-smp")]
        WorkerPower => words(out, crate::handoff::POWER.into_iter().chain([crate::handoff::wake_count()]).chain(crate::monitor::queue_stats())),
        #[cfg(feature = "virt-process")]
        WorkerPower => words(out, [0; 4].into_iter().chain(crate::monitor::queue_stats())),
        #[cfg(not(any(feature = "tablet-smp", feature = "virt-process")))]
        WorkerPower => words(out, [0; 8]),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        WorkerStarts => words(out, crate::handoff::STARTS.into_iter()
            .chain([cfg!(feature = "warm-reject-probe") as u32]).chain(crate::monitor::FINISHES)),
        #[cfg(not(any(feature = "virt-process", feature = "tablet-smp")))]
        WorkerStarts => words(out, [0; 8]),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        FullStats => words(out, crate::monitor::full_stats()),
        #[cfg(not(any(feature = "virt-process", feature = "tablet-smp")))]
        FullStats | WorkerRuntime | WorkerYields | WorkerSteals | BacklogSteals | RepeatSteals
        | DetachedFrames | Redispatched | RedispatchedJobs | PendingDispatch => words(out, [0; 8]),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        PendingDispatch => words(out, crate::monitor::PIPELINED),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        RedispatchedJobs => words(out, crate::handoff::REDISPATCHED_JOBS.iter()
            .map(|n| n.load(core::sync::atomic::Ordering::Relaxed))),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        Redispatched => words(out, crate::handoff::REDISPATCHED.iter()
            .map(|n| n.load(core::sync::atomic::Ordering::Relaxed))),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        DetachedFrames => words(out, crate::handoff::DETACHED),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        RepeatSteals => words(out, crate::monitor::repeat_steals()),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        BacklogSteals => words(out, crate::monitor::backlog_steals()),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        WorkerSteals => words(out, crate::monitor::worker_steals()),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        WorkerYields => words(out, crate::monitor::worker_yields()),
        #[cfg(any(feature = "virt-process", feature = "tablet-smp"))]
        WorkerRuntime => words(out, crate::monitor::worker_runtime()),
        IrqOnce => words(out, crate::handoff::irq_once(CPUS, false)),
        UserIrqOnce => words(out, crate::handoff::irq_once(CPUS, true)),
        BootWindow | BootOnce => words(out, if CPUS == 8 {
            crate::gic::boot_window(matches!(op, BootOnce))
        } else { [u32::MAX; 8] }),
        BootIrq | BootTimer | BootPpi | BootBorrow | BootRoute => words(out, if CPUS == 8 {
            use crate::gic::BootProbe;
            crate::gic::boot_probe(match op {
                BootTimer => BootProbe::Timer,
                BootPpi => BootProbe::Ppi,
                BootBorrow => BootProbe::Borrow,
                BootRoute => BootProbe::Route,
                _ => BootProbe::Snapshot,
            })
        } else { [u32::MAX; 8] }),
        IrqInfo | TimerTest => words(out, if CPUS == 8 {
            crate::handoff::irq_info(op == TimerTest)
        } else { [u32::MAX; 8] }),
        CoreStates => words(out, crate::psci::states(CPUS)),
        MmuTest | El0Test => words(out, probe_cores(op == El0Test)),
        CoreTest => words(out, crate::psci::probe(CPUS)),
        ArmProcess | ArmChildTest | ArmAppTest | ArmMigration | ArmPairTest | ArmForkRun | ArmSlotRun =>
            out[0] = crate::monitor::arm_process(CPUS, op) as u64,
        ProcessResult => words(out, crate::monitor::process_result()),
        SmpTest => words(out, crate::smp::test(CPUS)),
        ChargerDiagnostic => {
            let sensors = SENSORS.unwrap();
            words(out, sensors.buses.charger_diagnostic(sensors.routing));
        }
        Battery => words(out, SENSORS.unwrap().buses.sample(None)),
        BatteryPins => {
            let sensors = SENSORS.unwrap();
            words(out, sensors.buses.sample(Some(sensors.routing)));
        }
        BusDiagnostic => {
            let sensors = SENSORS.unwrap();
            words(out, sensors.buses.diagnostic(sensors.routing));
        }
        HealthDiagnostic => words(out, SENSORS.unwrap().diagnostic()),
        Health => words(out, SENSORS.unwrap().sample()),
        ClockSnapshot => optional(out, gpucc_snapshot()),
        Prepare => out[0] = gpucc_prepare(),
        RpmQueues => optional(out, rpm_queues()),
        Link | Vote => out[0] = rpm_request(op == Vote),
        RpmHeaders => words(out, rpm_headers()),
        Cx | Gx => out[0] = gpu_power(op == Gx),
        ClockTree | ClockStart => {
            let (status, data) = gpu_clocks(op == ClockStart);
            out[0] = status;
            words(&mut out[1..], data);
        }
        Sample => optional(out, gpu_sample()),
        Smmu => optional(out, gpu_smmu()),
        Bank => optional(out, gpu_bank()),
        Stage => out[0] = gpu_stage() as u64,
        Bind => out[0] = gpu_bind(),
        Zap => words(out, gpu_zap()),
        Route | Start | Snapshot | Fault | Write | Fill => words(out, gpu_cp(op)),
    }
}

static mut CPUS: usize = 0;
pub(super) unsafe fn init(devices: u32, sensors: super::health::Resources, cpus: usize) {
    CPUS = cpus;
    SENSORS = Some(sensors);
    if devices & adreno::RPM_LINK != 0 {
        LINK = Some(rpm::Link::Cold);
    }
    RPM_MAPPED = devices & adreno::RPM_READY != 0;
    GPUCC_MAPPED = devices & adreno::GPUCC_READY != 0;
}

static mut SENSORS: Option<super::health::Resources> = None;
static mut GPUCC_MAPPED: bool = false;
static mut RPM_MAPPED: bool = false;

unsafe fn rpm_queues() -> Option<[u32; 4]> {
    if !RPM_MAPPED {
        return None;
    }
    let toc = (adreno::RPM_TOC_PAGE + 0xf00) as *const u32;
    let words = core::array::from_fn(|i| ptr::read_volatile(toc.add(i)));
    gpucc::rpm_queues(&words)
}

static mut LINK: Option<rpm::Link> = None;

// Only GLINK headers are retained, never request or response payloads.
static mut RPM_HEADERS: [u32; 8] = [0; 8];

unsafe fn rpm_headers() -> [u32; 8] { RPM_HEADERS }

struct RpmPipe;
impl rpm::Pipe for RpmPipe {
    fn read(&mut self, offset: usize) -> u32 {
        unsafe { ptr::read_volatile((adreno::RPM_FIFO + offset) as *const u32) }
    }
    fn write(&mut self, offset: usize, word: u32) {
        unsafe { ptr::write_volatile((adreno::RPM_FIFO + offset) as *mut u32, word) }
    }
    fn kick(&mut self) {
        unsafe {
            asm!("dsb sy", options(nostack));
            ptr::write_volatile((adreno::APCS + 8) as *mut u32, 1);
            asm!("dsb sy", options(nostack));
        }
    }
    fn micros(&mut self) -> u64 { crate::micros() }
    fn header(&mut self, first: u32, second: u32) {
        unsafe {
            let mut headers = RPM_HEADERS;
            headers.rotate_left(2);
            headers[6] = first;
            headers[7] = second;
            RPM_HEADERS = headers;
        }
    }
}

// Only root 1 can enter this synchronous monitor call. Never accept queue
// offsets from the peer, and recheck the read-only directory before use.
unsafe fn rpm_request(vote: bool) -> u64 {
    let Some(mut link) = LINK else { return 0 };
    if rpm_queues() != Some(rpm::QUEUES) { return 0; }
    let status = link.run(&mut RpmPipe, vote);
    LINK = Some(link);
    status
}

static mut POWER: gpucc::Power = gpucc::Power::new();

unsafe fn gpu_power(gx: bool) -> u64 {
    if !GPUCC_MAPPED || !matches!(LINK, Some(rpm::Link::Accepted)) {
        return 0;
    }
    (&mut *(&raw mut POWER)).enable(&mut Controller, gx) as u64
}

unsafe fn gpu_clocks(start: bool) -> (u64, [u32; 6]) {
    if !matches!(LINK, Some(rpm::Link::Accepted)) {
        return (0, [0; 6]);
    }
    let status = if start {
        (&mut *(&raw mut POWER)).start_clocks(&mut Controller) as u64
    } else {
        1
    };
    (status, gpucc::clock_snapshot(&mut Controller))
}

unsafe fn gpu_smmu() -> Option<[u32; 7]> {
    if !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return None;
    }
    Some(gpucc::smmu_snapshot(|offset| {
        ptr::read_volatile((adreno::SMMU + offset) as *const u32)
    }))
}

unsafe fn gpu_bank() -> Option<[u32; 7]> {
    if !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return None;
    }
    gpu_memory::bank(|offset| ptr::read_volatile((adreno::SMMU + offset) as *const u32))
}

// A dedicated, EL1-only identity-mapped BSS allocation. Never use a process
// page as a long-lived GPU buffer. No translation or stream is enabled here.
static mut GPU_ARENA: gpu_memory::Arena = gpu_memory::Arena::empty();
static mut STAGED: bool = false;

unsafe fn gpu_stage() -> bool {
    if !memory::publish(false) || !matches!(LINK, Some(rpm::Link::Accepted)) {
        return false;
    }
    let Some([flags, _, _, control, _, _, fault]) = gpu_bank() else { return false };
    if flags & 0x300 != 0 || control & 1 != 0 || fault & !gpu_memory::FSR_FORMAT != 0 { return false; }
    let code = core::slice::from_raw_parts(0x42400000 as *const u8, 32260);
    let pa = &raw const GPU_ARENA as usize;
    if !STAGED {
        if !(&mut *(&raw mut GPU_ARENA)).prepare(pa, code) { return false; }
        let ctr: u64;
        asm!("mrs {}, ctr_el0", out(reg) ctr);
        for address in (pa..pa + size_of::<gpu_memory::Arena>()).step_by(4 << ((ctr >> 16) & 15)) {
            asm!("dc cvac, {}", in(reg) address);
        }
        asm!("dsb sy");
        STAGED = true;
    }
    (&*(&raw const GPU_ARENA)).valid(pa, code)
}

static mut BINDING: gpu_memory::Binding = gpu_memory::Binding::Cold;

struct ContextBank;
impl gpu_memory::Context for ContextBank {
    fn read(&mut self, offset: usize) -> u32 {
        unsafe { ptr::read_volatile((adreno::SMMU + offset) as *const u32) }
    }
    fn write(&mut self, offset: usize, value: u32) {
        unsafe {
            ptr::write_volatile((adreno::SMMU + offset) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
    }
    fn root(&mut self, set: Option<u64>) -> u64 {
        let reg = (adreno::SMMU + 0x8020) as *mut u64;
        unsafe {
            if let Some(value) = set {
                ptr::write_volatile(reg, value);
                asm!("dsb sy", options(nostack));
            }
            ptr::read_volatile(reg)
        }
    }
    fn wait(&mut self) { gpucc::Registers::delay_us(&mut Controller, 1); }
}

unsafe fn gpu_bind() -> u64 {
    if !STAGED || !(&*(&raw const POWER)).smmu_clocks(&mut Controller) { return 0; }
    if BINDING == gpu_memory::Binding::Routed { return 18; }
    (&mut *(&raw mut BINDING)).bind(&mut ContextBank, &raw const GPU_ARENA as u64)
}

static mut ENGINE: adreno_cp::Engine = adreno_cp::Engine::Cold;

struct CommandProcessor;
impl adreno_cp::Core for CommandProcessor {
    fn read(&mut self, word: usize) -> u32 {
        unsafe { ptr::read_volatile((adreno::GPU_BASE as *const u32).add(word)) }
    }
    fn write(&mut self, word: usize, value: u32) {
        unsafe {
            ptr::write_volatile((adreno::GPU_BASE as *mut u32).add(word), value);
            asm!("dsb sy", options(nostack));
        }
    }
    fn page_matches(&mut self, filled: bool) -> bool {
        unsafe {
            let p = (&raw const GPU_ARENA).byte_add(gpu_memory::Arena::RESULT_OFFSET).cast::<u32>();
            let ctr: u64;
            asm!("dsb sy", "mrs {}, ctr_el0", out(reg) ctr);
            for i in (0..1024).step_by(1 << ((ctr >> 16) & 15)) {
                asm!("dc ivac, {}", in(reg) p.add(i));
            }
            asm!("dsb sy");
            gpu_memory::check_page(filled, |i| ptr::read_volatile(p.add(i)))
        }
    }
    fn result(&mut self) -> [u32; 3] {
        // Dedicated page, cleaned before routing and never written by the CPU
        // afterwards. Drop the stale CPU line before observing DMA.
        unsafe {
            let p = (&raw const GPU_ARENA).byte_add(gpu_memory::Arena::RESULT_OFFSET).cast::<u32>();
            asm!("dsb sy", "dc ivac, {}", "dsb sy", in(reg) p, options(nostack));
            core::array::from_fn(|i| ptr::read_volatile(p.add(i)))
        }
    }
    fn wait(&mut self) { gpucc::Registers::delay_us(&mut Controller, 1); }
    fn healthy(&mut self) -> bool {
        use gpu_memory::Context;
        ContextBank.read(0x48) == 0 && ContextBank.read(0x8058) & !gpu_memory::FSR_FORMAT == 0
    }
}

unsafe fn gpu_cp(op: BoardCall) -> [u32; 8] {
    if !STAGED || !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return [0; 8];
    }
    if op == Fault {
        use gpu_memory::Context;
        if BINDING != gpu_memory::Binding::Routed { return [0; 8]; }
        let mut io = ContextBank;
        let fs = io.read(0x8058);
        if fs & !gpu_memory::FSR_FORMAT == 0 { return [1,fs,0,0,0,0,0,0]; }
        let address = ptr::read_volatile((adreno::SMMU + 0x8060) as *const u64);
        return [1, fs, address as u32, (address >> 32) as u32, io.read(0x8068),
            io.read(0x806c), io.read(0x1400) & 0xffff, io.read(0x48)];
    }
    let pa = &raw const GPU_ARENA as u64;
    let binding = &mut *(&raw mut BINDING);
    let mut cp = CommandProcessor;
    let mut report = [0; 8];
    report[0] = match op {
        Route if binding.route(&mut ContextBank, pa) => 1,
        Start if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).start(&mut cp),
        Snapshot => 1,
        Fill if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).fill(&mut cp),
        Write if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).probe(&mut cp, ZAP_RESULT == Some([1, 0, 0])),
        _ => 0,
    };
    report[1..].copy_from_slice(&adreno_cp::snapshot(&mut cp));
    if op == Fill {
        let p = (&raw const GPU_ARENA).byte_add(gpu_memory::Arena::RESULT_OFFSET).cast::<u32>();
        report[1] = ptr::read_volatile(p.add(267));
    }
    if op == Write { report[1] = adreno_cp::Core::result(&mut cp)[1]; }
    report
}

#[repr(align(4096))]
struct Metadata([u8; 8192]);
static mut MDT: Metadata = Metadata([0; 8192]);
static mut ZAP_RESULT: Option<[u32; 3]> = None;

// Qualcomm SiP PIL, standard SMC64 convention. Preserve the continuation
// cookie in x6 for interrupted requests. No caller-supplied PAS ID.
unsafe fn scm(function: u64, info: u64, arg0: u64, a: u64, b: u64) -> [u32; 2] {
    let mut call = 0x42000000 | function;
    let mut cookie = 0u64;
    let mut reply: u64;
    for _ in 0..64 {
        asm!("dsb sy", "smc #0", "isb",
            inout("x0") call, inout("x1") info => reply, inout("x2") arg0 => _,
            inout("x3") a => _, inout("x4") b => _, inout("x5") 0u64 => _,
            inout("x6") cookie, inout("x7") 0u64 => _, clobber_abi("C"));
        if call != 1 { return [call as u32, reply as u32]; }
    }
    [1, 0]
}

unsafe fn gpu_zap() -> [u32; 3] {
    if let Some(result) = ZAP_RESULT { return result; }
    if !CAN_RESET || ENGINE != adreno_cp::Engine::Initialized || gpu_cp(Start)[0] != 1 {
        return [0; 3];
    }
    let mdt = &raw mut MDT.0 as *mut u8;
    ptr::copy_nonoverlapping(0x42400000 as *const u8, mdt, 6860);
    let ctr: u64;
    asm!("mrs {}, ctr_el0", out(reg) ctr);
    for offset in (0..8192).step_by(4 << ((ctr >> 16) & 15)) {
        asm!("dc civac, {}", in(reg) mdt.add(offset));
    }
    let result = adreno_cp::authenticate(|step| match step {
        adreno_cp::Pas::Supported => {
            // The Khaje PIL driver uses these three calls. Check their SiP
            // function IDs individually using SCM_INFO_IS_CALL_AVAIL.
            for id in [0x02000201, 0x02000202, 0x02000205] {
                let [status, reply] = scm(0x601, 1, id, 0, 0);
                if status != 0 || reply == 0 { return [status, 0]; }
            }
            [0, 1]
        },
        adreno_cp::Pas::Init => scm(0x201, 0x82, 13, mdt as u64, 0),
        adreno_cp::Pas::Setup => scm(0x202, 3, 13, adreno::ZAP as u64, 4096),
        adreno_cp::Pas::Auth => {
            ptr::copy_nonoverlapping(0x42402000 as *const u8, adreno::ZAP as *mut u8, 2096);
            ptr::write_bytes((adreno::ZAP + 2096) as *mut u8, 0, 4096 - 2096);
            scm(0x205, 1, 13, 0, 0)
        }
    });
    ZAP_RESULT = Some(result);
    result
}

unsafe fn gpu_sample() -> Option<[u32; 3]> {
    if !(&*(&raw const POWER)).can_sample(&mut Controller) {
        return None;
    }
    // A6xx XML register offsets count 32-bit words. Only sample counter low.
    let base = adreno::GPU_BASE as *const u32;
    let status = ptr::read_volatile(base.add(0x210));
    let before = ptr::read_volatile(base.add(0x980));
    gpucc::Registers::delay_us(&mut Controller, 100);
    let after = ptr::read_volatile(base.add(0x980));
    Some([status, before, after])
}

struct Controller;

fn clock_address(reg: gpucc::Register) -> usize {
    use gpucc::Register::*;
    match reg {
        CfgAhb | MemNoc | Snoc => adreno::GCC_GPU_PAGE + (reg as usize & 0xfff),
        SmmuVote => adreno::SMMU_VOTE,
        _ => adreno::GPUCC_PAGE + reg as usize,
    }
}

impl gpucc::Registers for Controller {
    fn delay_us(&mut self, us: u64) {
        let start = crate::micros();
        while crate::micros().wrapping_sub(start) <= us { core::hint::spin_loop(); }
    }

    fn read(&mut self, reg: gpucc::Register) -> u32 {
        unsafe { ptr::read_volatile(clock_address(reg) as *const u32) }
    }

    fn write(&mut self, reg: gpucc::Register, value: u32) {
        unsafe {
            ptr::write_volatile(clock_address(reg) as *mut u32, value);
            asm!("dsb sy", options(nostack));
        }
    }
}

unsafe fn gpucc_snapshot() -> Option<[u32; 7]> {
    GPUCC_MAPPED.then(|| gpucc::snapshot(&mut Controller))
}

unsafe fn gpucc_prepare() -> u64 {
    if !GPUCC_MAPPED {
        return 0;
    }
    gpucc::prepare(&mut Controller) as u64
}

unsafe fn probe_cores(enter: bool) -> [u32; 8] {
    #[repr(align(16))]
    struct Scratch(u64);
    #[link_section = ".snapshot"]
    static mut SCRATCH: Scratch = Scratch(0);
    let mut result = [u32::MAX; 8];
    result[0] = 0;
    if CPUS != 8 { return result; }
    let ttbr: u64;
    asm!("mrs {}, ttbr0_el1", out(reg) ttbr);
    let marker = &raw mut SCRATCH.0;
    for cpu in 1..8 {
        use crate::handoff::{fixture, translate, probe};
        let stack = (marker as usize, marker as usize);
        result[cpu] = if enter {
            probe(cpu, ttbr, crate::handoff::Mapping { text: fixture(), stack }, marker)
        } else {
            translate(cpu, ttbr, fixture(), stack)
        };
        if result[cpu] != 0 { return result; }
        result[0] |= 1 << cpu;
    }
    result
}
