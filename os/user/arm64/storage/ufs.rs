//! TB128FU UFSHCI. Use the idle firmware-initialized controller on LUN 0.
use core::sync::atomic::{AtomicBool, Ordering};

static AVAILABLE: AtomicBool = AtomicBool::new(false);

pub fn configure(board: u32) {
    AVAILABLE.store(board & (1 << 24) != 0, Ordering::Release);
}

fn read(offset: usize) -> u32 {
    unsafe { core::ptr::read_volatile((0x4804000 + offset) as *const u32) }
}

fn field(label: &[u8], value: u32) {
    let mut line = [b' '; 23];
    line[..label.len()].copy_from_slice(label);
    for i in 0..8 {
        line[6 + i] = b"0123456789abcdef"[((value >> (28 - i * 4)) & 15) as usize];
    }
    line[14] = b'\n';
    super::write(&line[..15]);
}

pub fn report() {
    if !AVAILABLE.load(Ordering::Acquire) {
        return super::write(b"UFS absent");
    }
    for (name, offset) in [
        (b"CAP", 0),
        (b"VER", 8),
        (b"AHI", 0x18),
        (b"INT", 0x20),
        (b"HCS", 0x30),
        (b"HCE", 0x34),
        (b"DBR", 0x58),
        (b"RSR", 0x60),
        (b"TDB", 0x78),
    ] {
        field(name, read(offset));
    }
}

use super::{frequency, ticks};
use core::ptr::{read_volatile, write_volatile};
use dcpu32_user::{
    block::{partition::named_gpt, BlockDevice},
    EINVAL, EIO,
};

#[used]
#[link_section = ".ufs_dma"]
static mut DMA: [u8; 12288] = [0; 12288];
static FAILED: AtomicBool = AtomicBool::new(false);

fn reg(offset: usize, value: u32) {
    unsafe {
        write_volatile((0x4804000 + offset) as *mut u32, value);
    }
}

fn barrier() {
    unsafe {
        core::arch::asm!("dsb sy", options(nostack, preserves_flags));
    }
}

fn wait(offset: usize, expected: u32) -> Result<(), u32> {
    let start = ticks();
    while read(offset) != expected {
        if ticks().wrapping_sub(start) > frequency() / 2 {
            FAILED.store(true, Ordering::Release);
            return Err(EIO);
        }
    }
    Ok(())
}

// Single synchronous owner. Never submit to a list inherited from firmware.
fn attach() -> Result<(), u32> {
    if !AVAILABLE.load(Ordering::Acquire)
        || FAILED.load(Ordering::Acquire)
        || read(8) != 0x300
        || read(0x34) != 1
        || read(0x30) & 3 != 3
        || read(0x58) != 0
        || read(0x78) != 0
    {
        return Err(EIO);
    }
    reg(0x60, 0);
    wait(0x60, 0)?;
    let base = (&raw mut DMA) as usize;
    reg(0x50, base as u32);
    reg(0x54, 0);
    barrier();
    if read(0x50) != base as u32 || read(0x54) != 0 {
        return Err(EIO);
    }
    reg(0x60, 1);
    wait(0x60, 1)
}

// The transfer list, command descriptor and payload each own one uncached page.
enum Command<'a> {
    Capacity(&'a mut [u8; 8]),
    Read(u32, &'a mut [u8; 4096]),
    Write(u32, &'a [u8; 4096]),
    Flush,
}

fn transfer(command: Command<'_>) -> Result<(), u32> {
    if FAILED.load(Ordering::Acquire) || read(0x58) != 0 {
        return Err(EIO);
    }
    let ptr = (&raw mut DMA).cast::<u8>();
    let base = ptr as u32;
    let (direction, flags, n) = match command {
        Command::Capacity(_) => (2, 0x40, 8u32),
        Command::Read(..) => (2, 0x40, 4096),
        Command::Write(page, _) if (FIRST..FIRST + COUNT).contains(&page) => (1, 0x20, 4096),
        Command::Write(..) => return Err(EINVAL),
        Command::Flush => (0, 0, 0),
    };
    {
        let dma = unsafe { &mut *(&raw mut DMA) };
        dma.fill(0);
        for (i, word) in [
            0x11000000u32 | direction << 25,
            0,
            15,
            0,
            base + 4096,
            0,
            128 << 16 | 128,
            256 << 16 | u32::from(n != 0),
        ]
        .iter()
        .enumerate()
        {
            dma[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        let cmd = &mut dma[4096..8192];
        cmd[0] = 1;
        cmd[1] = flags;
        cmd[12..16].copy_from_slice(&n.to_be_bytes());
        match &command {
            Command::Capacity(_) => cmd[16] = 0x25,
            Command::Flush => cmd[16] = 0x35,
            Command::Read(page, _) | Command::Write(page, _) => {
                cmd[16] = if direction == 1 { 0x2a } else { 0x28 };
                cmd[18..22].copy_from_slice(&page.to_be_bytes());
                cmd[24] = 1;
            }
        }
        if n != 0 {
            cmd[1024..1028].copy_from_slice(&(base + 8192).to_le_bytes());
            cmd[1036..1040].copy_from_slice(&(n - 1).to_le_bytes());
        }
        if let Command::Write(_, data) = &command {
            dma[8192..].copy_from_slice(*data);
        }
    }
    barrier();
    reg(0x58, 1);
    barrier();
    wait(0x58, 0)?;
    barrier();
    let byte = |i| unsafe { read_volatile(ptr.add(i)) };
    let rsp = 4096 + 512;
    if byte(8) & 15 != 0
        || byte(rsp) != 0x21
        || byte(rsp + 1) & 0x60 != 0
        || byte(rsp + 3) != 0
        || byte(rsp + 6) != 0
        || byte(rsp + 7) != 0
    {
        FAILED.store(true, Ordering::Release);
        return Err(EIO);
    }
    let out: &mut [u8] = match command {
        Command::Capacity(out) => out,
        Command::Read(_, out) => out,
        _ => return Ok(()),
    };
    for (i, b) in out.iter_mut().enumerate() {
        *b = byte(8192 + i);
    }
    Ok(())
}

struct Disk {
    blocks: u64,
    cached: Option<u32>,
    data: [u8; 4096],
}

impl BlockDevice for Disk {
    fn capacity(&self) -> u64 {
        self.blocks
    }
    fn read_sector(&mut self, lba: u64, out: &mut [u8; 512]) -> Result<(), u32> {
        if lba >= self.blocks {
            return Err(EINVAL);
        }
        let page = (lba / 8) as u32;
        if self.cached != Some(page) {
            self.cached = None;
            transfer(Command::Read(page, &mut self.data))?;
            self.cached = Some(page);
        }
        let start = lba as usize % 8 * 512;
        out.copy_from_slice(&self.data[start..start + 512]);
        Ok(())
    }
}

// Require both GPT copies and the geometry independently measured on this tablet.
const FIRST: u32 = 0x223731;
const COUNT: u32 = 0x1a220ca;
const LAST: u32 = 0x1c457ff;
pub const SERIAL: u32 = 0x44435055;

pub struct Controller(());
pub type Data = super::volume::Volume<Controller>;

impl super::volume::Pages for Controller {
    fn read(&mut self, page: u32, data: &mut [u8; 4096]) -> Result<(), u32> {
        transfer(Command::Read(page, data))
    }
    fn write(&mut self, page: u32, data: &[u8; 4096]) -> Result<(), u32> {
        transfer(Command::Write(page, data))
    }
    fn sync(&mut self) -> Result<(), u32> {
        transfer(Command::Flush)
    }
}

pub fn userdata() -> Result<Data, u32> {
    attach()?;
    let mut cap = [0; 8];
    transfer(Command::Capacity(&mut cap))?;
    let last = u32::from_be_bytes(cap[..4].try_into().unwrap());
    let size = u32::from_be_bytes(cap[4..].try_into().unwrap());
    if size != 4096 || last != LAST {
        return Err(EINVAL);
    }
    let mut disk = Disk {
        blocks: (u64::from(last) + 1) * 8,
        cached: None,
        data: [0; 4096],
    };
    let p = named_gpt(&mut disk, size, "userdata")?;
    if p.start != u64::from(FIRST) * 8 || p.blocks != u64::from(COUNT) * 8 {
        return Err(EINVAL);
    }
    Data::new(Controller(()), FIRST, COUNT)
}

pub fn probe() {
    match userdata() {
        Ok(_) => {
            field(b"START", FIRST);
            field(b"COUNT", COUNT);
        }
        Err(e) => field(b"ERR", e),
    }
}

#[cfg(provision)]
pub fn provision() {
    fn format() -> Result<(), u32> {
        let mut disk = userdata()?;
        disk.flush()?;
        let mut block = [0; 512];
        for lba in [0, 96] {
            disk.read_sector(lba, &mut block)?;
            if &block[3..11] == b"EXFAT   " {
                return Err(EINVAL);
            }
        }
        let count = disk.capacity();
        dcpu32_user::exfat::format_with_sector_size(
            &mut disk, 0, count, SERIAL, "DCPU32", 4096, false,
        )?;
        disk.flush()?;
        let volume = dcpu32_user::exfat::Volume::mount(userdata()?, 0, count)?;
        if volume.geometry().serial != SERIAL {
            return Err(EIO);
        }
        Ok(())
    }
    match format() {
        Ok(()) => super::write(b"formatted userdata"),
        Err(e) => field(b"ERR", e),
    }
}
