//! Early TB128FU console. Use only a matching, loader-reserved splash surface.
use core::{arch::asm, ptr};

#[path = "adreno.rs"]
mod adreno;
#[path = "gpucc.rs"]
mod gpucc;
#[path = "pm4.rs"]
mod pm4;
#[path = "gpu_memory.rs"]
mod gpu_memory;
#[path = "adreno_cp.rs"]
mod adreno_cp;
#[path = "rpm.rs"]
mod rpm;
#[path = "display.rs"]
mod display;
#[path = "process_ram.rs"]
mod process_ram;
#[path = "memory.rs"]
pub(crate) mod memory;
use display::{draw, BASE, HEIGHT, SIZE, WIDTH};
pub use memory::publish;
fn word(data: &[u8], offset: usize) -> Option<usize> {
    Some(u32::from_be_bytes(data.get(offset..offset + 4)?.try_into().ok()?) as usize)
}

fn block(data: &[u8], offset: usize, length: usize) -> Option<&[u8]> {
    let start = word(data, offset)?;
    data.get(start..start + word(data, length)?)
}

// Check fixed board resources. Never use an address
// from an arbitrary property as a pointer. All FDT cells are big endian.
pub fn matches(data: &[u8]) -> Option<u32> {
    if word(data, 0)? != 0xd00dfeed || word(data, 4)? != data.len() || word(data, 20)? != 17 {
        return None;
    }
    let mut tokens = block(data, 8, 36)?;
    let strings = block(data, 12, 32)?;
    let mut path = [b"".as_slice(); 32];
    let mut depth = 0;
    let mut root = false;
    let mut soc = false;
    let mut khaje_id = false;
    let mut panel = false;
    let mut ram = false;
    let mut extra_ram = false;
    let mut extra_conflict = !process_ram::reservations_clear(data, word(data, 16)?, word(data, 8)?);
    let mut process_ram = false;
    let mut process_conflict = false;
    let mut app_ram = false;
    let mut conflict = false;
    let mut splash = false;
    let mut cells = 0;
    let mut restart = 0;
    let mut spmi = 0;
    let mut usb = 0;
    let mut ufs = 0;
    let mut touch = 0u16;
    let mut gpu = adreno::Resources::default();
    let mut variant = 0u8;
    loop {
        let token = word(tokens, 0)?;
        tokens = tokens.get(4..)?;
        match token {
            1 => {
                let end = tokens.iter().position(|&b| b == 0)?;
                if depth == 0 {
                    if root || end != 0 {
                        return None;
                    }
                    root = true;
                }
                *path.get_mut(depth)? = &tokens[..end];
                depth += 1;
                tokens = tokens.get((end + 4) & !3..)?;
            }
            2 => depth = depth.checked_sub(1)?,
            3 if depth > 0 => {
                let len = word(tokens, 0)?;
                let names = strings.get(word(tokens, 4)?..)?;
                let name = &names[..names.iter().position(|&b| b == 0)?];
                let value = tokens.get(8..8 + len)?;
                tokens = tokens.get((11 + len) & !3..)?;
                if depth == 2 && path[1] == b"chosen" && name == b"bootargs" {
                    for (bit, panel_name) in [
                        (1, b"qcom,mdss_dsi_hx83102p_boe_2k_video".as_slice()),
                        (2, b"qcom,mdss_dsi_hx83102p_boe_tg_2k_video"),
                    ] {
                        if value.windows(panel_name.len()).any(|s| s == panel_name) {
                            variant |= bit;
                        }
                    }
                }
                if depth == 3 {
                    if path[1] == b"soc" && path[2] == b"ufshc@4804000" {
                        ufs |= match name {
                            b"compatible" if value == b"qcom,ufshc\0" => 1,
                            b"reg"
                                if len == 16
                                    && word(value, 0)? == 0x4804000
                                    && word(value, 4)? == 0x3000 =>
                            {
                                2
                            }
                            b"status" if value == b"ok\0" || value == b"okay\0" => 4,
                            b"non-removable" => 8,
                            _ => 0,
                        };
                    }
                    gpu.property(path[1], path[2], name, value);
                } else if depth == 4 && path[1] == b"soc" && path[2] == adreno::IOMMU {
                    gpu.property(path[2], path[3], name, value);
                }
                if (3..=5).contains(&depth) && path[1] == b"soc" {
                    gpu.rpm_property(&path[2..depth], name, value);
                }
                let reserved = depth >= 2 && path[1] == b"reserved-memory";
                if depth == 1 && name == b"compatible" {
                    soc = value.split(|&b| b == 0).any(|s| s == b"qcom,khaje");
                }
                if depth == 1 && name == b"qcom,msm-id" {
                    khaje_id = len == 8 && word(value, 0)? == 518 && word(value, 4)? == 0x10000;
                }
                if depth == 2 && path[1] == b"psci" && name == b"method" && value == b"smc\0" {
                    restart |= 1;
                }
                if depth >= 3 && path[1] == b"soc" && path[2] == b"qcom,msm-imem@c125000" {
                    match (depth, name) {
                        (3, b"reg")
                            if word(value, 0) == Some(0xc125000)
                                && word(value, 4) == Some(0x1000) =>
                        {
                            restart |= 2
                        }
                        (3, b"ranges")
                            if word(value, 0) == Some(0)
                                && word(value, 4) == Some(0xc125000)
                                && word(value, 8) == Some(0x1000) =>
                        {
                            restart |= 4
                        }
                        (4, b"reg")
                            if path[3] == b"restart_reason@65c"
                                && word(value, 0) == Some(0x65c)
                                && word(value, 4) == Some(4) =>
                        {
                            restart |= 8
                        }
                        (4, b"compatible")
                            if path[3] == b"restart_reason@65c"
                                && value == b"qcom,msm-imem-restart_reason\0" =>
                        {
                            restart |= 16
                        }
                        _ => (),
                    }
                }
                if depth >= 3 && path[1] == b"soc" {
                    match (depth, path[2], name) {
                        (3, b"pinctrl@400000", b"compatible")
                            if value == b"qcom,khaje-pinctrl\0" =>
                        {
                            touch |= 1
                        }
                        (3, b"pinctrl@400000", b"reg")
                            if word(value, 0) == Some(0x400000)
                                && word(value, 4) == Some(0xc00000) =>
                        {
                            touch |= 2
                        }
                        (3, b"pinctrl@400000", b"phandle") if word(value, 0) == Some(0x6c) => {
                            touch |= 4
                        }
                        (3, b"spi@4a80000", b"reg") if word(value, 0) == Some(0x4a80000) => {
                            touch |= 8
                        }
                        (4, b"spi@4a80000", _) if path[3] == b"himax_ts@0" => {
                            touch |= match name {
                                b"compatible" if value == b"himax,hxcommon\0" => 16,
                                b"reg" if word(value, 0) == Some(0) => 32,
                                b"himax,irq-gpio"
                                    if word(value, 0) == Some(0x6c)
                                        && word(value, 4) == Some(80) =>
                                {
                                    64
                                }
                                b"himax,rst-gpio"
                                    if word(value, 0) == Some(0x6c)
                                        && word(value, 4) == Some(86) =>
                                {
                                    128
                                }
                                _ => 0,
                            };
                        }
                        _ => (),
                    }
                    match (depth, path[2], name) {
                        (3, b"clock-controller@1400000", b"reg")
                            if word(value, 0) == Some(0x1400000)
                                && word(value, 4) == Some(0x1f0000) =>
                        {
                            usb |= 1
                        }
                        (3, b"qcom,gdsc@141a004", b"reg")
                            if word(value, 0) == Some(0x141a004) && word(value, 4) == Some(4) =>
                        {
                            usb |= 2
                        }
                        (3, b"ssusb@4e00000", b"reg")
                            if word(value, 0) == Some(0x4e00000)
                                && word(value, 4) == Some(0x100000) =>
                        {
                            usb |= 4
                        }
                        (3, b"ssusb@4e00000", b"compatible") if value == b"qcom,dwc-usb3-msm\0" => {
                            usb |= 8
                        }
                        (4, b"ssusb@4e00000", b"compatible")
                            if path[3] == b"dwc3@4e00000" && value == b"snps,dwc3\0" =>
                        {
                            usb |= 16
                        }
                        (4, b"ssusb@4e00000", b"reg")
                            if path[3] == b"dwc3@4e00000"
                                && word(value, 0) == Some(0x4e00000)
                                && word(value, 4) == Some(0xe000) =>
                        {
                            usb |= 32
                        }
                        (4, b"ssusb@4e00000", b"maximum-speed")
                            if path[3] == b"dwc3@4e00000" && value == b"high-speed\0" =>
                        {
                            usb |= 128
                        }
                        (4, b"ssusb@4e00000", b"snps,disable-clk-gating")
                            if path[3] == b"dwc3@4e00000" && value.is_empty() =>
                        {
                            usb |= 256
                        }
                        (3 | 4, b"ssusb@4e00000", b"status")
                            if value != b"okay\0" && value != b"ok\0" =>
                        {
                            usb |= 64
                        }
                        _ => (),
                    }
                }
                if depth == 3 && path[1] == b"soc" && path[2] == b"qcom,spmi@1c40000" {
                    if name == b"reg"
                        && word(value, 8) == Some(0x1e00000)
                        && word(value, 12) == Some(0x2000000)
                        && word(value, 32) == Some(0x1c0a000)
                        && word(value, 36) == Some(0x26000)
                    {
                        restart |= 32;
                    }
                    match name {
                        b"compatible" if value == b"qcom,spmi-pmic-arb\0" => spmi |= 1,
                        b"qcom,ee" if value == [0; 4] => spmi |= 2,
                        b"reg"
                            if word(value, 0) == Some(0x1c40000)
                                && word(value, 4) == Some(0x1100)
                                && word(value, 16) == Some(0x3e00000)
                                && word(value, 20) == Some(0x100000) =>
                        {
                            spmi |= 4
                        }
                        b"status" if value != b"okay\0" && value != b"ok\0" => spmi |= 8,
                        _ => (),
                    }
                }
                if depth >= 4
                    && path[1] == b"soc"
                    && path[2] == b"qcom,spmi@1c40000"
                    && path[3] == b"qcom,pm6125@0"
                {
                    if depth == 4 && name == b"reg" && value == [0; 8] {
                        restart |= 64;
                    }
                    if depth == 5 && path[4] == b"qcom,power-on@800" {
                        match name {
                            b"reg"
                                if word(value, 0) == Some(0x800)
                                    && word(value, 4) == Some(0x100) =>
                            {
                                restart |= 128
                            }
                            b"qcom,store-hard-reset-reason" if len == 0 => restart |= 256,
                            b"qcom,system-reset" if len == 0 => restart |= 512,
                            _ => (),
                        }
                    }
                }
                if depth == 4
                    && path[1] == b"soc"
                    && path[2] == b"spi@4a80000"
                    && path[3] == b"himax_ts@0"
                    && name == b"himax,display-coords"
                {
                    panel = len == 16
                        && word(value, 0)? == 0
                        && word(value, 4)? == WIDTH
                        && word(value, 8)? == 0
                        && word(value, 12)? == HEIGHT;
                }
                if depth == 1 || (depth == 2 && reserved) {
                    let bit = match name {
                        b"#address-cells" => 1,
                        b"#size-cells" => 2,
                        b"ranges" if reserved && !value.is_empty() => return None,
                        _ => 0,
                    };
                    if bit != 0 {
                        if value != 2u32.to_be_bytes() {
                            return None;
                        }
                        cells |= bit << ((depth - 1) * 2);
                    }
                }
                if depth == 2
                    && path[1].split(|&b| b == b'@').next()? == b"memory"
                    && name == b"reg"
                {
                    if len % 16 != 0 {
                        return None;
                    }
                    for entry in value.chunks_exact(16) {
                        let start = u64::from_be_bytes(entry[..8].try_into().ok()?);
                        let size = u64::from_be_bytes(entry[8..].try_into().ok()?);
                        extra_ram |= process_ram::covers(start, start.checked_add(size)?);
                        process_ram |= start <= 0x42000000 && start.checked_add(size)? >= 0x45000000;
                        app_ram |= start <= 0x42000000 && start.checked_add(size)? >= 0x42800000;
                        ram |= start <= BASE as u64
                            && start.checked_add(size)? >= (BASE + SIZE) as u64;
                    }
                }
                if depth == 3 && reserved && name == b"reg" {
                    conflict |= len % 16 != 0;
                    for pair in value.chunks_exact(16) {
                        let start = u64::from_be_bytes(pair[..8].try_into().ok()?);
                        let size = u64::from_be_bytes(pair[8..].try_into().ok()?);
                        extra_conflict |= process_ram::overlaps(start, size);
                        process_conflict |= start < 0x45000000 && start.saturating_add(size) > 0x42800000;
                        conflict |= start < 0x42800000 && start.saturating_add(size) > 0x42000000;
                    }
                }
                if depth == 3 && reserved && path[2] == b"cont_splash_region@5c000000" {
                    if name == b"status" && value != b"okay\0" && value != b"ok\0" {
                        return None;
                    }
                    if name == b"reg" {
                        if splash
                            || len != 16
                            || value[..8] != BASE.to_be_bytes()
                            || value[8..] != SIZE.to_be_bytes()
                        {
                            return None;
                        }
                        splash = true;
                    }
                }
            }
            4 => (),
            9 if depth == 0 && soc && khaje_id && panel && ram && splash && cells == 15 => {
                let devices = (((restart == 1023 && spmi == 7) as u8) << 2)
                    | (variant << 4)
                    | (((touch == 255) as u8) << 3)
                    | (spmi == 7) as u8
                    | (((usb == (63 | 128 | 256)) as u8) << 1);
                return Some(
                    u32::from(devices)
                        | gpu.board_flags()
                        | (u32::from(ufs == 15) << 24)
                        | (u32::from(app_ram && !conflict) << 25)
                        | (if extra_ram && !extra_conflict { process_ram::EXTENDED } else { 0 })
                        | (u32::from(process_ram && !process_conflict && !conflict) << 26),
                );
            }
            _ => return None,
        }
    }
}

static mut GPUCC_MAPPED: bool = false;
static mut RPM_MAPPED: bool = false;

pub unsafe fn rpm_queues() -> Option<[u32; 4]> {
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

pub unsafe fn rpm_headers() -> [u32; 8] { RPM_HEADERS }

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
    fn micros(&mut self) -> u64 { super::micros() }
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
pub unsafe fn rpm_request(vote: bool) -> u64 {
    let Some(mut link) = LINK else { return 0 };
    if rpm_queues() != Some(rpm::QUEUES) { return 0; }
    let status = link.run(&mut RpmPipe, vote);
    LINK = Some(link);
    status
}

static mut POWER: gpucc::Power = gpucc::Power::new();

pub unsafe fn gpu_power(gx: bool) -> u64 {
    if !GPUCC_MAPPED || !matches!(LINK, Some(rpm::Link::Accepted)) {
        return 0;
    }
    (&mut *(&raw mut POWER)).enable(&mut Controller, gx) as u64
}

pub unsafe fn gpu_clocks(start: bool) -> (u64, [u32; 6]) {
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

pub unsafe fn gpu_smmu() -> Option<[u32; 7]> {
    if !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return None;
    }
    Some(gpucc::smmu_snapshot(|offset| {
        ptr::read_volatile((adreno::SMMU + offset) as *const u32)
    }))
}

pub unsafe fn gpu_bank() -> Option<[u32; 7]> {
    if !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return None;
    }
    gpu_memory::bank(|offset| ptr::read_volatile((adreno::SMMU + offset) as *const u32))
}

// A dedicated, EL1-only identity-mapped BSS allocation. Never use a process
// page as a long-lived GPU buffer. No translation or stream is enabled here.
static mut GPU_ARENA: gpu_memory::Arena = gpu_memory::Arena::empty();
static mut STAGED: bool = false;

pub unsafe fn gpu_stage() -> bool {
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

pub unsafe fn gpu_bind() -> u64 {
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
            let p = &raw const GPU_ARENA.result as *const u32;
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
            let p = &raw const GPU_ARENA.result as *const u32;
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

pub unsafe fn gpu_cp(op: u64) -> [u32; 8] {
    if !STAGED || !(&*(&raw const POWER)).smmu_clocks(&mut Controller) {
        return [0; 8];
    }
    if op == 31 {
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
        27 if binding.route(&mut ContextBank, pa) => 1,
        28 if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).start(&mut cp),
        29 => 1,
        33 if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).fill(&mut cp),
        32 if *binding == gpu_memory::Binding::Routed && binding.route(&mut ContextBank, pa) =>
            (&mut *(&raw mut ENGINE)).probe(&mut cp, ZAP_RESULT == Some([1, 0, 0])),
        _ => 0,
    };
    report[1..].copy_from_slice(&adreno_cp::snapshot(&mut cp));
    if op == 33 {
        let p = &raw const GPU_ARENA.result as *const u32;
        report[1] = ptr::read_volatile(p.add(267));
    }
    if op == 32 { report[1] = adreno_cp::Core::result(&mut cp)[1]; }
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

pub unsafe fn gpu_zap() -> [u32; 3] {
    if let Some(result) = ZAP_RESULT { return result; }
    if !CAN_RESET || ENGINE != adreno_cp::Engine::Initialized || gpu_cp(28)[0] != 1 {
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

pub unsafe fn gpu_sample() -> Option<[u32; 3]> {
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
        let start = super::micros();
        while super::micros().wrapping_sub(start) <= us { core::hint::spin_loop(); }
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

pub unsafe fn gpucc_snapshot() -> Option<[u32; 7]> {
    GPUCC_MAPPED.then(|| gpucc::snapshot(&mut Controller))
}

pub unsafe fn gpucc_prepare() -> u64 {
    if !GPUCC_MAPPED {
        return 0;
    }
    gpucc::prepare(&mut Controller) as u64
}

static mut CAN_RESET: bool = false;
static mut READY: bool = false;

pub unsafe fn init(dtb: usize) -> u32 {
    // Limit this experiment to a low, aligned FDT outside the image and splash.
    if !(0x4100_0000..=0x7fff_ffd8).contains(&dtb) || dtb % 8 != 0 {
        halt();
    }
    let size = u32::from_be((dtb as *const u32).add(1).read()) as usize;
    if !(40..=0x20_0000).contains(&size)
        || dtb + size > 0x8000_0000
        || (dtb < BASE + SIZE && dtb + size > BASE)
    {
        halt();
    }
    let Some(mut devices) = matches(core::slice::from_raw_parts(dtb as *const u8, size)) else {
        halt()
    };
    if dtb < 0x42800000 && dtb + size > 0x42000000 {
        devices &= !(1 << 25);
    }
    if dtb < 0x45000000 && dtb + size > 0x42000000 { devices &= !(1 << 26); }
    if process_ram::overlaps(dtb as u64, size as u64) {
        devices &= !process_ram::EXTENDED;
    }
    if dtb < adreno::ZAP + 8192 && dtb + size > adreno::ZAP {
        devices &= !adreno::RPM_LINK;
    }
    CAN_RESET = devices & 4 != 0;
    memory::enable(devices);
    if devices & adreno::RPM_LINK != 0 {
        LINK = Some(rpm::Link::Cold);
    }
    RPM_MAPPED = devices & adreno::RPM_READY != 0;
    GPUCC_MAPPED = devices & adreno::GPUCC_READY != 0;
    READY = true;
    for i in 0..WIDTH * HEIGHT {
        ptr::write_volatile((BASE as *mut u32).add(i), 0xff181818);
    }
    draw(0, 0, b"DCPU-32   ARM64");
    devices
}

fn halt() -> ! {
    loop {
        unsafe { asm!("wfe") }
    }
}

pub fn fault() -> ! {
    if unsafe { READY } {
        draw(1, 0, b"KERNEL FAULT       ");
    }
    halt()
}
pub fn ipc_ok() {
    draw(1, 0, b"EL0 IPC 41 -> 42 OK");
}

// Only the loader-owned restart reason. Never modify download-mode flags.
pub unsafe fn bootloader() {
    if !CAN_RESET {
        return;
    }
    let reason = 0x0c12565c as *mut u32;
    let old = reason.read_volatile();
    reason.write_volatile(0x77665500);
    asm!("dsb sy");
    if reason.read_volatile() == 0x77665500 {
        // PSCI SYSTEM_RESET2 architectural warm reset, then SYSTEM_RESET
        // only if firmware returns (e.g. PSCI 1.0).
        for call in [0xc4000012u64, 0x84000009] {
            asm!("smc #0", inout("x0") call=>_,inout("x1") 0u64=>_,inout("x2") 0u64=>_,inout("x3") 0u64=>_,clobber_abi("C"));
        }
    }
    reason.write_volatile(old);
    asm!("dsb sy");
}
