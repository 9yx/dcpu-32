//! DCPU-32 v1 physical board. All guest-visible time comes from explicit ticks.
use std::collections::VecDeque;
use std::io;

pub use crate::disk::{FileDisk, MemoryDisk};
pub use crate::ethernet::{FRAME_MAX as ETHERNET_FRAME_MAX, FRAME_MIN as ETHERNET_FRAME_MIN};
use crate::ethernet::Ethernet;
use crate::virtio::Mmio;
use crate::virtio_blk::Block;
use crate::virtio_input::Input;
use crate::virtio_sound::Sound;
use crate::virtio_9p::HostShare;
use crate::virtio_net::Net;
use crate::virtio_gpu::{gpu::Gpu, VirtioGpu};
pub use crate::speaker::{SpeakerPlayback, SpeakerTone, SPEAKER_PIT_HZ};
use crate::speaker::Speaker;
use dcpu32_application::boot::BootMemory;

use dcpu32_domain::ports::{Bus, BusError, Mode, Width};
use dcpu32_hgc::{Hgc, FIRST_PORT, VRAM_SIZE};

pub const DEFAULT_RAM: usize = 64 << 20;
pub const SECTOR_SIZE: usize = 512;
pub type Sector = [u8; SECTOR_SIZE];
const BOARD: u32 = 0xffff_0000;
const TIMER: u32 = 0xffff_1000;
pub const UART: u32 = 0xffff_2000;
pub const DISK: u32 = 0xffff_3000;
pub const HGC_REGS: u32 = 0xffff_4000;
pub const KEYBOARD_DATA: u32 = HGC_REGS + 0x100;
pub const HGC_POINTER_WARP: u32 = HGC_REGS + 0x104;
pub const HGC_POINTER_MANAGED: u32 = HGC_REGS + 0x108;
pub const SPEAKER: u32 = 0xffff_5000;
pub const ENTROPY: u32 = 0xffff_6000;
pub const ETHERNET: u32 = 0xffff_7000;
pub const VIRTIO_GPU: u32 = 0xffff_8000;
pub const VIRTIO_BLK: u32 = 0xffff_9000;
pub const VIRTIO_INPUT: u32 = 0xffff_a000;
pub const VIRTIO_SOUND: u32 = 0xffff_b000;
pub const VIRTIO_9P: u32 = 0xffff_c000;
pub const VIRTIO_NET: u32 = 0xffff_d000;
pub const VIRTIO_GPU_IRQ: u32 = 1 << 6;
pub const HGC_VRAM: u32 = 0xfffe_0000;
const HGC_VRAM_END: u32 = HGC_VRAM + VRAM_SIZE as u32;
const HGC_PRINTER_IRQ: u32 = 1 << 3;
pub const ETHERNET_IRQ: u32 = 1 << 5;
const KEYBOARD_IRQ: u32 = 1 << 4;
const INPUT_CAPACITY: usize = 30;

/// Geometry is fixed at attachment. A failed write leaves the old sector intact.
pub trait SectorStore {
    fn sectors(&self) -> u64;
    fn read_only(&self) -> bool;
    fn read_sector(&mut self, lba: u64) -> io::Result<Sector>;
    fn write_sector(&mut self, lba: u64, data: &Sector) -> io::Result<()>;
    fn read_sectors(&mut self, lba: u64, blocks: &mut [Sector]) -> io::Result<()> {
        self.check_span(lba, blocks.len())?;
        for (index, block) in blocks.iter_mut().enumerate() {
            *block = self.read_sector(lba + index as u64)?;
        }
        Ok(())
    }
    fn write_sectors(&mut self, lba: u64, blocks: &[Sector]) -> io::Result<()> {
        self.check_span(lba, blocks.len())?;
        for (index, block) in blocks.iter().enumerate() {
            self.write_sector(lba + index as u64, block)?;
        }
        Ok(())
    }
    fn check_span(&self, lba: u64, count: usize) -> io::Result<()> {
        if lba.checked_add(count as u64).is_none_or(|end| end > self.sectors()) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "sector range outside disk"));
        }
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Default)]
struct Timer {
    now: u64,
    realtime_epoch: u64,
    snapshot_high: u32,
    delay: u64,
    remaining: u64, // zero when disarmed
    pending: bool,
}

impl Timer {
    fn tick(&mut self, delta: u64) {
        self.now = self.now.wrapping_add(delta);
        if self.remaining > 0 {
            self.remaining = self.remaining.saturating_sub(delta);
            if self.remaining == 0 {
                self.pending = true;
            }
        }
    }

    fn read(&mut self, offset: u32) -> Result<u32, BusError> {
        Ok(match offset {
            0 => {
                self.snapshot_high = (self.now >> 32) as u32;
                self.now as u32
            }
            4 => self.snapshot_high,
            8 => self.delay as u32,
            12 => (self.delay >> 32) as u32,
            20 => u32::from(self.remaining != 0) | (u32::from(self.pending) << 1),
            24 => self.realtime_epoch as u32,
            28 => (self.realtime_epoch >> 32) as u32,
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match (offset, value) {
            (8, _) => self.delay = (self.delay & 0xffff_ffff_0000_0000) | u64::from(value),
            (12, _) => self.delay = (self.delay & 0xffff_ffff) | (u64::from(value) << 32),
            (16, 1) => {
                self.remaining = self.delay;
                self.pending = self.delay == 0;
            }
            (16, 2) => {
                self.remaining = 0;
                self.pending = false;
            }
            (16, 3) => self.pending = false,
            _ => return Err(BusError),
        }
        Ok(())
    }
}

/// Serial output in the order written to the UART.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UartOutput {
    Frame(UartFrame),
    Break(bool),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UartFrame {
    pub data: u8,
    /// Wire levels in transmission order, with the start bit at bit 0.
    pub bits: u16,
    /// Number of half-bit intervals, including a possible 1.5-bit stop.
    pub half_bits: u8,
    /// One bit interval lasts divisor / 115200 seconds.
    pub divisor: u16,
}

#[derive(Default)]
struct Uart {
    rx: VecDeque<u8>,
    tx: Vec<UartOutput>,
    enabled: bool,
    overrun: bool,
    framing_error: bool,
    parity_error: bool,
    break_asserted: bool,
    break_received: bool,
    modem_outputs: u8,
    modem_inputs: u8,
    modem_changes: u8,
    received: u32,
    configuration: u32,
}

impl Uart {
    fn read(&mut self, offset: u32) -> Result<u32, BusError> {
        Ok(match offset {
            0 => self.rx.pop_front().map(u32::from).unwrap_or(u32::MAX),
            8 => u32::from(!self.rx.is_empty()) | 2
                | (u32::from(self.overrun) << 2)
                | (u32::from(self.framing_error) << 3)
                | (u32::from(self.parity_error) << 4),
            12 => u32::from(self.enabled),
            20 => u32::from(self.break_asserted),
            24 => u32::from(self.modem_outputs),
            28 => {
                let modem = self.modem_inputs | std::mem::take(&mut self.modem_changes);
                u32::from(modem) | (u32::from(std::mem::take(&mut self.break_received)) << 8)
            }
            32 => self.received,
            36 => u32::from(self.modem_inputs),
            40 => self.uart_configuration(),
            _ => return Err(BusError),
        })
    }

    fn uart_configuration(&self) -> u32 {
        if self.configuration == 0 {
            // Console reset uses 9600 baud, eight data bits and one stop bit.
            (12 << 8) | 3
        } else {
            self.configuration
        }
    }

    fn parity_bit(&self, byte: u8) -> Option<bool> {
        let config = self.uart_configuration();
        if config & 8 == 0 {
            return None;
        }
        let even = config & 0x10 != 0;
        if config & 0x20 != 0 {
            return Some(!even);
        }
        Some((byte.count_ones() & 1 != 0) ^ !even)
    }

    fn frame_data(&self, byte: u8) -> u8 {
        byte & (u8::MAX >> (3 - (self.uart_configuration() & 3)))
    }

    fn transmit_frame(&self, byte: u8) -> UartFrame {
        let config = self.uart_configuration();
        let data = self.frame_data(byte);
        let width = 5 + (config & 3) as u8;
        let mut stop_position = 1 + width;
        let mut bits = u16::from(data) << 1;
        if let Some(parity) = self.parity_bit(data) {
            bits |= u16::from(parity) << stop_position;
            stop_position += 1;
        }
        let stop_half_bits = match (config & 4 != 0, width) {
            (false, _) => 2,
            (true, 5) => 3,
            (true, _) => 4,
        };
        let stop_bits = if stop_half_bits == 2 { 1 } else { 3 };
        bits |= stop_bits << stop_position;
        UartFrame {
            data,
            bits,
            half_bits: stop_position * 2 + stop_half_bits,
            divisor: (config >> 8) as u16,
        }
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            4 => {
                let byte = u8::try_from(value).map_err(|_| BusError)?;
                self.tx.push(UartOutput::Frame(self.transmit_frame(byte)));
            }
            20 if value <= 1 => {
                let asserted = value != 0;
                if self.break_asserted != asserted {
                    self.break_asserted = asserted;
                    self.tx.push(UartOutput::Break(asserted));
                }
            }
            40 if value & !0x00ff_ff3f == 0 && value >> 8 != 0 => self.configuration = value,
            24 if value <= 3 => self.modem_outputs = value as u8,
            12 if value <= 1 => self.enabled = value == 1,
            16 if value <= 7 => {
                if value & 1 != 0 {
                    self.overrun = false;
                }
                if value & 2 != 0 {
                    self.framing_error = false;
                }
                if value & 4 != 0 {
                    self.parity_error = false;
                }
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
}

struct Disk {
    media: Option<Box<dyn SectorStore>>,
    buffer: Sector,
    lba: u64,
    result: u32,
    done: bool,
    enabled: bool,
}

impl Default for Disk {
    fn default() -> Self {
        Self {
            media: None,
            buffer: [0; SECTOR_SIZE],
            lba: 0,
            result: 0,
            done: false,
            enabled: false,
        }
    }
}

impl Disk {
    fn transfer(&mut self, command: u32) -> u32 {
        let Some(media) = &mut self.media else {
            return 1;
        };
        if command != 3 && self.lba >= media.sectors() {
            return 2;
        }
        if command == 2 && media.read_only() {
            return 3;
        }
        let transfer = match command {
            1 => media
                .read_sector(self.lba)
                .map(|sector| self.buffer = sector),
            2 => media.write_sector(self.lba, &self.buffer),
            3 => media.flush(),
            _ => unreachable!(),
        };
        if transfer.is_err() {
            4
        } else {
            0
        }
    }

    fn read(&self, offset: u32) -> Result<u32, BusError> {
        let media = self.media.as_ref();
        Ok(match offset {
            0 => media.map_or(0, |disk| disk.sectors() as u32),
            4 => self.lba as u32,
            12 => {
                u32::from(media.is_some())
                    | (u32::from(media.is_some_and(|disk| disk.read_only())) << 1)
                    | (u32::from(self.done) << 2)
            }
            16 => self.result,
            20 => u32::from(self.enabled),
            28 => media.map_or(0, |disk| (disk.sectors() >> 32) as u32),
            32 => (self.lba >> 32) as u32,
            0x200..=0x3fc => {
                let start = (offset - 0x200) as usize;
                u32::from_le_bytes(self.buffer[start..start + 4].try_into().unwrap())
            }
            _ => return Err(BusError),
        })
    }

    fn write(&mut self, offset: u32, value: u32) -> Result<(), BusError> {
        match offset {
            4 => self.lba = (self.lba & !u64::from(u32::MAX)) | u64::from(value),
            32 => self.lba = u64::from(self.lba as u32) | (u64::from(value) << 32),
            8 if !self.done && matches!(value, 1..=3) => {
                self.result = self.transfer(value);
                self.done = true;
            }
            20 if value <= 1 => self.enabled = value == 1,
            24 if value <= 1 => {
                if value == 1 {
                    self.done = false;
                }
            }
            0x200..=0x3fc => {
                let start = (offset - 0x200) as usize;
                self.buffer[start..start + 4].copy_from_slice(&value.to_le_bytes());
            }
            _ => return Err(BusError),
        }
        Ok(())
    }
}

pub struct Board {
    ram: Vec<u8>,
    mask: u32,
    timer: Timer,
    uart: Uart,
    disk: Disk,
    ethernet: Option<Ethernet>,
    hgc: Option<Hgc>,
    virtio_gpu: Option<VirtioGpu>,
    virtio_blk: Option<Mmio<Block>>,
    virtio_input: Option<Mmio<Input>>,
    virtio_sound: Option<Mmio<Sound>>,
    virtio_9p: Option<Mmio<HostShare>>,
    virtio_net: Option<Mmio<Net>>,

    entropy: crate::entropy::Entropy,
    input: VecDeque<u32>,
    pending_pointer_motion: Option<u32>,
    pointer_warp: Option<(u16, u16)>,
    pointer_managed: bool,
    speaker: Speaker,
}

impl BootMemory for Board {
    fn load_ram(&mut self, address: u32, bytes: &[u8]) -> Result<(), String> {
        let start = address as usize;
        let end = start
            .checked_add(bytes.len())
            .ok_or("RAM address overflow")?;
        self.ram
            .get_mut(start..end)
            .ok_or("load outside guest RAM")?
            .copy_from_slice(bytes);
        Ok(())
    }
}

impl Board {
    pub fn new(ram_bytes: usize, kernel: &[u8]) -> Result<Self, String> {
        if !(16 << 20..=1 << 30).contains(&ram_bytes) || ram_bytes % 4096 != 0 {
            return Err("RAM must be 16..=1024 MiB and a multiple of 4096 bytes".into());
        }
        if kernel.len() > ram_bytes {
            return Err("kernel image exceeds RAM".into());
        }
        let mut ram = Vec::new();
        ram.try_reserve_exact(ram_bytes)
            .map_err(|e| format!("cannot allocate RAM: {e}"))?;
        ram.resize(ram_bytes, 0);
        ram[..kernel.len()].copy_from_slice(kernel);
        Ok(Self {
            ram,
            mask: 0,
            timer: Timer::default(),
            uart: Uart::default(),
            disk: Disk::default(),
            ethernet: None,
            hgc: None,
            virtio_gpu: None,
            virtio_blk: None,
            virtio_input: None,
            virtio_sound: None,
            virtio_9p: None,
            virtio_net: None,

            entropy: crate::entropy::Entropy::default(),
            input: VecDeque::new(),
            pending_pointer_motion: None,
            pointer_warp: None,
            pointer_managed: false,
            speaker: Speaker::default(),
        })
    }

    /// Consume a cold board to serialize the RAM prepared by a boot loader.
    pub fn into_ram(self) -> Vec<u8> {
        self.ram
    }

    /// Install the medium during cold-start configuration, before running the CPU.
    /// Set the Unix microseconds present on the timer's reset registers before execution.
    pub fn with_realtime_epoch(mut self, unix_micros: u64) -> Self {
        self.timer.realtime_epoch = unix_micros;
        self
    }

    pub fn attach_disk(&mut self, disk: Box<dyn SectorStore>) -> Result<(), String> {
        if self.disk.media.is_some() || self.virtio_blk.is_some() {
            return Err("disk slot already occupied".into());
        }
        if disk.sectors() == 0 {
            return Err("disk contains no sectors".into());
        }
        self.disk.media = Some(disk);
        Ok(())
    }

    pub fn flush_disk(&mut self) -> io::Result<()> {
        if let Some(blk) = &mut self.virtio_blk { blk.device.flush()?; }
        if let Some(media) = &mut self.disk.media {
            media.flush()?;
        }
        Ok(())
    }

    pub fn attach_virtio_blk(&mut self, media: Box<dyn SectorStore>) -> Result<(), String> {
        if self.disk.media.is_some() || self.virtio_blk.is_some() || media.sectors() == 0 {
            return Err("disk slot occupied or medium empty".into());
        }
        self.virtio_blk = Some(Mmio::new(Block::new(media), 0x02c0_0000..0x02c4_0000));
        Ok(())
    }

    pub fn attach_virtio_input(&mut self) {
        self.virtio_input.get_or_insert_with(|| Mmio::new(Input::default(), 0x02c4_0000..0x02c8_0000));
    }

    pub fn virtio_input_push(&mut self, events: &[(u16, u16, i32)]) {
        if let Some(port) = &mut self.virtio_input {
            port.device.push(events);
            port.poll(0, &mut self.ram);
        }
    }

    pub fn attach_virtio_sound(&mut self) {
        self.virtio_sound.get_or_insert_with(|| Mmio::new(Sound::default(), 0x02c8_0000..0x02cc_0000));
    }

    pub fn take_virtio_pcm(&mut self) -> Option<Vec<i16>> {
        let port = self.virtio_sound.as_mut()?;
        let block = port.device.take_pcm()?;
        port.poll(2, &mut self.ram);
        Some(block)
    }

    pub fn attach_virtio_9p(&mut self, root: &std::path::Path) -> io::Result<()> {
        self.virtio_9p = Some(Mmio::new(HostShare::open(root)?, 0x02cc_0000..0x02d0_0000));
        Ok(())
    }

    pub fn attach_virtio_net(&mut self) {
        self.virtio_net.get_or_insert_with(|| Mmio::new(Net::default(), 0x02d0_0000..0x02d4_0000));
    }

    pub fn tick(&mut self, delta: u64) {
        self.timer.tick(delta);
        if let Some(hgc) = &mut self.hgc {
            hgc.tick(delta);
        }
    }

    /// Install the Ethernet device during cold-start configuration.
    pub fn attach_ethernet(&mut self) {
        self.ethernet.get_or_insert_with(Ethernet::default);
    }

    pub fn ethernet_can_receive(&self) -> bool {
        self.virtio_net.as_ref().map_or_else(|| self.ethernet.as_ref().is_some_and(Ethernet::can_receive), |port| port.device.can_receive())
    }

    /// Offer a complete frame at an instruction boundary.
    pub fn receive_ethernet(&mut self, frame: &[u8]) -> bool {
        if let Some(port) = &mut self.virtio_net {
            let accepted = port.device.receive(frame);
            port.poll(0, &mut self.ram);
            return accepted;
        }
        self.ethernet.as_mut().is_some_and(|port| port.receive(frame))
    }

    /// Leave the frame in its slot until the host transport accepts it.
    pub fn ethernet_transmit(&self) -> Option<&[u8]> {
        if let Some(port) = &self.virtio_net { return port.device.transmit(); }
        self.ethernet.as_ref()?.transmit()
    }

    pub fn complete_ethernet_transmit(&mut self) {
        if let Some(port) = &mut self.virtio_net {
            port.device.complete_transmit();
            port.poll(1, &mut self.ram);
            return;
        }
        if let Some(port) = &mut self.ethernet {
            port.complete_transmit();
        }
    }

    /// Install the MMIO VirtIO-GPU during cold-start configuration.
    pub fn attach_virtio_gpu(&mut self) -> &mut Gpu {
        &mut self.virtio_gpu.get_or_insert_with(VirtioGpu::default).device
    }

    pub fn virtio_gpu(&self) -> Option<&Gpu> {
        self.virtio_gpu.as_ref().map(|device| &device.device)
    }

    pub fn virtio_gpu_mut(&mut self) -> Option<&mut Gpu> {
        self.virtio_gpu.as_mut().map(|device| &mut device.device)
    }

    /// Install the Hercules expansion card during cold-start configuration.
    pub fn attach_hgc(&mut self) -> &mut Hgc {
        self.hgc.get_or_insert_with(Hgc::default)
    }

    pub fn hgc(&self) -> Option<&Hgc> {
        self.hgc.as_ref()
    }

    pub fn hgc_mut(&mut self) -> Option<&mut Hgc> {
        self.hgc.as_mut()
    }

    /// Queue a Win16 virtual key, PC scan byte and Shift/Ctrl flags.
    pub fn receive_key(&mut self, virtual_key: u8, scan: u8, modifiers: u8) -> bool {
        if virtual_key == 0 || modifiers & !3 != 0 {
            return false;
        }
        self.push_input(u32::from_le_bytes([virtual_key, scan, modifiers, 0]))
    }

    /// Queue a pointer position, button transition and current buttons.
    pub fn receive_pointer(&mut self, x: u16, y: u16, action: u8, buttons: u8) -> bool {
        if self.hgc.is_none() || x >= 720 || y >= 348 || action > 6 || buttons & !7 != 0 {
            return false;
        }
        let word = (1 << 31) | u32::from(x) | (u32::from(y) << 10)
            | (u32::from(action) << 19) | (u32::from(buttons) << 22);
        const MOTION_MASK: u32 = (1 << 31) | (7 << 19);
        if action == 0 {
            if let Some(tail) = self.input.back_mut().filter(|tail| **tail & MOTION_MASK == 1 << 31) {
                *tail = word;
                return true;
            }
            if self.input.len() == INPUT_CAPACITY {
                self.pending_pointer_motion = Some(word);
                return true;
            }
        }
        self.push_input(word)
    }

    fn push_input(&mut self, word: u32) -> bool {
        if self.hgc.is_none() || self.input.len() == INPUT_CAPACITY {
            return false;
        }
        self.input.push_back(word);
        true
    }

    fn read_input(&mut self) -> u32 {
        let word = self.input.pop_front().unwrap_or(0);
        if let Some(pending) = self.pending_pointer_motion.take() {
            self.input.push_back(pending);
        }
        word
    }

    pub fn take_speaker_playback(&mut self) -> Option<SpeakerPlayback> {
        self.speaker.take_playback()
    }

    /// Take the latest guest request to move the monitor's host pointer.
    pub fn take_pointer_warp(&mut self) -> Option<(u16, u16)> {
        self.pointer_warp.take()
    }

    pub fn pointer_managed(&self) -> bool {
        self.pointer_managed
    }

    /// Accept a byte when the UART has room. A sender that can wait may
    /// retry later without setting the overrun flag.
    pub fn try_receive(&mut self, byte: u8) -> bool {
        if self.uart.rx.len() == 256 {
            return false;
        }
        self.uart.rx.push_back(self.uart.frame_data(byte));
        self.uart.received = self.uart.received.wrapping_add(1);
        true
    }

    pub fn receive(&mut self, byte: u8) {
        if !self.try_receive(byte) {
            self.uart.overrun = true;
        }
    }

    /// Receive sampled wire bits, starting with the start bit in bit 0.
    /// Data follows least significant bit first, then optional parity and the first stop bit.
    pub fn receive_uart_frame(&mut self, bits: u16) {
        if bits & 1 != 0 {
            return;
        }
        let length = 5 + (self.uart.uart_configuration() & 3);
        let byte = self.uart.frame_data((bits >> 1) as u8);
        let parity = self.uart.parity_bit(byte);
        let stop_position = length + 1 + u32::from(parity.is_some());
        let stop = 1 << stop_position;
        if bits & (stop | (stop - 1)) == 0 {
            self.receive_uart_break();
            return;
        }
        if bits & stop == 0 {
            self.receive_uart_framing_error();
        }
        if parity.is_some_and(|expected| expected != (bits & (1 << (length + 1)) != 0)) {
            self.receive_uart_parity_error();
        }
        self.receive(byte);
    }

    /// Latch an incoming serial BREAK independently of the transmit line.
    pub fn receive_uart_break(&mut self) {
        self.uart.break_received = true;
    }

    /// Latch a framing error reported by the attached serial endpoint.
    pub fn receive_uart_framing_error(&mut self) {
        self.uart.framing_error = true;
    }

    /// Latch a parity error reported by the attached serial endpoint.
    pub fn receive_uart_parity_error(&mut self) {
        self.uart.parity_error = true;
    }

    pub fn uart_break_asserted(&self) -> bool {
        self.uart.break_asserted
    }

    /// Input levels use the UART MSR bits 4 through 7 (CTS, DSR, RI and DCD).
    pub fn set_uart_modem_inputs(&mut self, levels: u8) {
        let levels = levels & 0xf0;
        let old = self.uart.modem_inputs;
        let changed = (old ^ levels) & 0xb0;
        let ring_ended = old & !levels & 0x40;
        self.uart.modem_changes |= (changed | ring_ended) >> 4;
        self.uart.modem_inputs = levels;
    }

    pub fn uart_configuration(&self) -> u32 {
        self.uart.uart_configuration()
    }

    pub fn uart_modem_outputs(&self) -> u8 {
        self.uart.modem_outputs
    }

    /// Drain the same output through the byte-oriented console interface.
    pub fn take_output(&mut self) -> Vec<u8> {
        self.take_uart_output().into_iter().filter_map(|event| match event {
            UartOutput::Frame(frame) => Some(frame.data),
            UartOutput::Break(_) => None,
        }).collect()
    }

    /// Drain frames and BREAK transitions for a serial endpoint.
    /// While BREAK is asserted, the endpoint holds the wire low.
    pub fn take_uart_output(&mut self) -> Vec<UartOutput> {
        std::mem::take(&mut self.uart.tx)
    }

    fn raw(&self) -> u32 {
        let uart = self.uart.enabled && (self.uart.overrun || self.uart.framing_error || self.uart.parity_error || !self.uart.rx.is_empty());
        let disk = self.disk.enabled && self.disk.done;
        let printer = self.hgc.as_ref().is_some_and(Hgc::printer_irq);
        u32::from(self.timer.pending)
            | (u32::from(uart) << 1)
            | (u32::from(disk) << 2)
            | (u32::from(printer) * HGC_PRINTER_IRQ)
            | (u32::from(self.ethernet.as_ref().is_some_and(Ethernet::irq)) * ETHERNET_IRQ)
            | (u32::from(self.virtio_gpu.as_ref().is_some_and(VirtioGpu::irq)) * VIRTIO_GPU_IRQ)
            | (u32::from(self.virtio_net.as_ref().is_some_and(Mmio::irq)) << 11)
            | (u32::from(self.virtio_9p.as_ref().is_some_and(Mmio::irq)) << 10)
            | (u32::from(self.virtio_sound.as_ref().is_some_and(Mmio::irq)) << 9)
            | (u32::from(self.virtio_input.as_ref().is_some_and(Mmio::irq)) << 8)
            | (u32::from(self.virtio_blk.as_ref().is_some_and(Mmio::irq)) << 7)
            | (u32::from(!self.input.is_empty()) * KEYBOARD_IRQ)
    }

    fn allowed_irq_mask(&self) -> u32 {
        7 | KEYBOARD_IRQ | (u32::from(self.hgc.is_some()) * HGC_PRINTER_IRQ)
            | (u32::from(self.ethernet.is_some()) * ETHERNET_IRQ)
            | (u32::from(self.virtio_gpu.is_some()) * VIRTIO_GPU_IRQ)
            | (u32::from(self.virtio_net.is_some()) << 11)
            | (u32::from(self.virtio_9p.is_some()) << 10)
            | (u32::from(self.virtio_sound.is_some()) << 9)
            | (u32::from(self.virtio_input.is_some()) << 8)
            | (u32::from(self.virtio_blk.is_some()) << 7)
    }

    fn acknowledge(&mut self, mask: u32) {
        if mask & 1 != 0 {
            self.timer.pending = false;
        }
        if mask & 2 != 0 {
            self.uart.overrun = false;
        }
        if mask & 4 != 0 {
            self.disk.done = false;
        }
        if mask & ETHERNET_IRQ != 0 {
            if let Some(port) = &mut self.ethernet {
                port.acknowledge();
            }
        }
        if mask & HGC_PRINTER_IRQ != 0 {
            if let Some(hgc) = &mut self.hgc {
                hgc.acknowledge_printer();
            }
        }
    }

    fn device(pa: u32, width: Width, mode: Mode) -> Result<(u32, u32), BusError> {
        if (!(VIRTIO_BLK..VIRTIO_NET + 4096).contains(&pa) && width.bytes() != 4) || pa as usize % width.bytes() != 0 {
            return Err(BusError);
        }
        let page = pa & !0xfff;
        if (page == BOARD || page == TIMER) && mode == Mode::User {
            return Err(BusError);
        }
        Ok((page, pa & 0xfff))
    }

    fn hgc_port(offset: u32) -> Result<u16, BusError> {
        (offset < 0x40)
            .then_some(FIRST_PORT + (offset / 4) as u16)
            .ok_or(BusError)
    }
}

impl Bus for Board {
    fn ram_size(&self) -> usize {
        self.ram.len()
    }

    fn ram_word(&self, addr: u32) -> Option<u32> {
        let start = addr as usize;
        if addr & 3 != 0 || start > self.ram.len() - 4 {
            return None;
        }
        Some(u32::from_le_bytes(
            self.ram[start..start + 4].try_into().unwrap(),
        ))
    }

    fn read(&mut self, pa: u32, width: Width, mode: Mode) -> Result<u32, BusError> {
        let start = pa as usize;
        if start < self.ram.len() {
            let bytes = self.ram.get(start..start + width.bytes()).ok_or(BusError)?;
            return Ok(match width {
                Width::Byte => u32::from(bytes[0]),
                Width::Half => u32::from(u16::from_le_bytes(bytes.try_into().unwrap())),
                Width::Word => u32::from_le_bytes(bytes.try_into().unwrap()),
            });
        }
        if (HGC_VRAM..HGC_VRAM_END).contains(&pa) {
            let hgc = self.hgc.as_ref().ok_or(BusError)?;
            let mut bytes = [0; 4];
            if (pa as usize) % width.bytes() != 0
                || !hgc.read_vram((pa - HGC_VRAM) as usize, &mut bytes[..width.bytes()])
            {
                return Err(BusError);
            }
            return Ok(u32::from_le_bytes(bytes));
        }
        match Self::device(pa, width, mode)? {
            (BOARD, offset) => Ok(match offset {
                0 => 1,
                4 => self.ram.len() as u32,
                8 => self.raw(),
                12 => self.mask,
                16 => self.pending(),
                _ => return Err(BusError),
            }),
            (TIMER, offset) => self.timer.read(offset),
            (UART, offset) => self.uart.read(offset),
            (DISK, offset) => self.disk.read(offset),
            (ENTROPY, 0) => Ok(self.entropy.read()),
            (ETHERNET, offset) => self.ethernet.as_ref().ok_or(BusError)?.read(offset),
            (VIRTIO_BLK, 0) if self.virtio_blk.is_none() && width == Width::Word => Ok(0),
            (VIRTIO_BLK, offset) => self.virtio_blk.as_ref().ok_or(BusError)?.read_width(offset, width, mode),
            (VIRTIO_INPUT, 0) if self.virtio_input.is_none() && width == Width::Word => Ok(0),
            (VIRTIO_INPUT, offset) => self.virtio_input.as_ref().ok_or(BusError)?.read_width(offset, width, mode),
            (VIRTIO_SOUND, 0) if self.virtio_sound.is_none() && width == Width::Word => Ok(0),
            (VIRTIO_SOUND, offset) => self.virtio_sound.as_ref().ok_or(BusError)?.read_width(offset, width, mode),
            (VIRTIO_9P, 0) if self.virtio_9p.is_none() && width == Width::Word => Ok(0),
            (VIRTIO_9P, offset) => self.virtio_9p.as_ref().ok_or(BusError)?.read_width(offset, width, mode),
            (VIRTIO_NET, 0) if self.virtio_net.is_none() && width == Width::Word => Ok(0),
            (VIRTIO_NET, offset) => self.virtio_net.as_ref().ok_or(BusError)?.read_width(offset, width, mode),
            (VIRTIO_GPU, 0) if self.virtio_gpu.is_none() => Ok(0),
            (VIRTIO_GPU, offset) => self.virtio_gpu.as_ref().ok_or(BusError)?.read(offset, mode),
            (SPEAKER, offset) => self.speaker.read(offset),
            (HGC_REGS, 0x100) => Ok(self.read_input()),
            (HGC_REGS, 0x104) => Ok(u32::from(self.hgc.is_some())),
            (HGC_REGS, 0x108) if width == Width::Word => Ok(u32::from(self.pointer_managed)),
            (HGC_REGS, offset) => self
                .hgc
                .as_ref()
                .ok_or(BusError)?
                .read_port(Self::hgc_port(offset)?)
                .map(u32::from)
                .ok_or(BusError),
            _ => Err(BusError),
        }
    }

    fn write(&mut self, pa: u32, width: Width, value: u32, mode: Mode) -> Result<(), BusError> {
        let start = pa as usize;
        if start < self.ram.len() {
            let bytes = self
                .ram
                .get_mut(start..start + width.bytes())
                .ok_or(BusError)?;
            bytes.copy_from_slice(&value.to_le_bytes()[..width.bytes()]);
            return Ok(());
        }
        if (HGC_VRAM..HGC_VRAM_END).contains(&pa) {
            let hgc = self.hgc.as_mut().ok_or(BusError)?;
            if (pa as usize) % width.bytes() != 0
                || !hgc.write_vram(
                    (pa - HGC_VRAM) as usize,
                    &value.to_le_bytes()[..width.bytes()],
                )
            {
                return Err(BusError);
            }
            return Ok(());
        }
        match Self::device(pa, width, mode)? {
            (BOARD, 12) if value & !self.allowed_irq_mask() == 0 => {
                self.mask = value;
                Ok(())
            }
            (BOARD, 20) if value & !self.allowed_irq_mask() == 0 => {
                self.acknowledge(value);
                Ok(())
            }
            (TIMER, offset) => self.timer.write(offset, value),
            (UART, offset) => self.uart.write(offset, value),
            (DISK, offset) => self.disk.write(offset, value),
            (ETHERNET, offset) => self.ethernet.as_mut().ok_or(BusError)?.write(offset, value),
            (VIRTIO_BLK, offset) => self.virtio_blk.as_mut().ok_or(BusError)?.write_width(offset, width, value, &mut self.ram, mode),
            (VIRTIO_INPUT, offset) => self.virtio_input.as_mut().ok_or(BusError)?.write_width(offset, width, value, &mut self.ram, mode),
            (VIRTIO_SOUND, offset) => {
                let port = self.virtio_sound.as_mut().ok_or(BusError)?;
                port.write_width(offset, width, value, &mut self.ram, mode)?;
                if port.device.releasing() {
                    port.poll(2, &mut self.ram);
                    port.poll(0, &mut self.ram);
                }
                Ok(())
            }
            (VIRTIO_9P, offset) => self.virtio_9p.as_mut().ok_or(BusError)?.write_width(offset, width, value, &mut self.ram, mode),
            (VIRTIO_NET, offset) => self.virtio_net.as_mut().ok_or(BusError)?.write_width(offset, width, value, &mut self.ram, mode),
            (VIRTIO_GPU, offset) => self.virtio_gpu.as_mut().ok_or(BusError)?.write(offset, value, &mut self.ram, mode),
            (SPEAKER, offset) => self.speaker.write(offset, value),
            (HGC_REGS, 0x104) if self.hgc.is_some() => {
                let x = value as u16;
                let y = (value >> 16) as u16;
                if x >= 720 || y >= 348 {
                    return Err(BusError);
                }
                self.pointer_warp = Some((x, y));
                Ok(())
            }
            (HGC_REGS, 0x108) if self.hgc.is_some() && width == Width::Word && value <= 1 => {
                self.pointer_managed = value == 1;
                Ok(())
            }
            (HGC_REGS, offset) => {
                let byte = u8::try_from(value).map_err(|_| BusError)?;
                let hgc = self.hgc.as_mut().ok_or(BusError)?;
                hgc.write_port(Self::hgc_port(offset)?, byte)
                    .then_some(())
                    .ok_or(BusError)
            }
            _ => Err(BusError),
        }
    }

    fn pending(&self) -> u32 {
        self.raw() & self.mask
    }
}
