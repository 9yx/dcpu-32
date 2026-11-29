//! Hercules GB101. ISA port numbers and VRAM offsets are independent of the host bus.
#![forbid(unsafe_code)]

mod crtc;
mod printer;
mod raster;

use crtc::Crtc;
use printer::Printer;
pub use raster::{Frame, Intensity};

pub const FIRST_PORT: u16 = 0x3b0;
pub const VRAM_SIZE: usize = 0x1_0000;
const PAGE_SIZE: usize = VRAM_SIZE / 2;
const GRAPHICS: u8 = 0x02;
const VIDEO: u8 = 0x08;
const BLINK: u8 = 0x20;
const PAGE_ONE: u8 = 0x80;

pub struct Hgc {
    vram: Box<[u8]>,
    crtc: Crtc,
    printer: Printer,
    mode: u8,
    config: u8,
    light_pen: bool,
}

impl Default for Hgc {
    fn default() -> Self {
        Self {
            vram: vec![0; VRAM_SIZE].into_boxed_slice(),
            crtc: Crtc::default(),
            printer: Printer::default(),
            mode: 0,
            config: 0,
            light_pen: false,
        }
    }
}

impl Hgc {
    pub fn video_enabled(&self) -> bool {
        self.mode & VIDEO != 0
    }

    pub fn read_port(&self, port: u16) -> Option<u8> {
        Some(match port {
            0x3b0 | 0x3b2 | 0x3b4 | 0x3b6 => self.crtc.index,
            0x3b1 | 0x3b3 | 0x3b5 | 0x3b7 => self.crtc.read(),
            0x3ba => self.status(),
            0x3bc => self.printer.data,
            0x3bd => self.printer.status(),
            0x3be => self.printer.control,
            _ => return None,
        })
    }

    pub fn write_port(&mut self, port: u16, value: u8) -> bool {
        match port {
            0x3b0 | 0x3b2 | 0x3b4 | 0x3b6 => self.crtc.index = value & 0x1f,
            0x3b1 | 0x3b3 | 0x3b5 | 0x3b7 => self.crtc.write(value, self.mode & VIDEO != 0),
            0x3b8 => {
                // Configuration gates setting each latch. Clearing a latch is always possible.
                let permitted = (self.config & 1) * GRAPHICS | ((self.config >> 1) & 1) * PAGE_ONE;
                self.mode =
                    value & (VIDEO | BLINK | permitted | (self.mode & (GRAPHICS | PAGE_ONE)));
            }
            0x3b9 => self.trigger_light_pen(),
            0x3bb => self.light_pen = false,
            0x3bc => self.printer.data = value,
            0x3be => self.printer.write_control(value),
            0x3bf => self.config = value & 3,
            _ => return false,
        }
        true
    }

    pub fn trigger_light_pen(&mut self) {
        if !self.light_pen {
            self.crtc.capture_light_pen(self.dots_per_character());
            self.light_pen = true;
        }
    }

    pub fn read_vram(&self, offset: usize, bytes: &mut [u8]) -> bool {
        let Some(start) = self.memory_offset(offset, bytes.len()) else {
            return false;
        };
        bytes.copy_from_slice(&self.vram[start..start + bytes.len()]);
        true
    }

    pub fn write_vram(&mut self, offset: usize, bytes: &[u8]) -> bool {
        let Some(start) = self.memory_offset(offset, bytes.len()) else {
            return false;
        };
        self.vram[start..start + bytes.len()].copy_from_slice(bytes);
        true
    }

    pub fn tick(&mut self, microseconds: u64) {
        self.crtc.tick(microseconds, self.dots_per_character());
        self.printer.tick(microseconds);
    }

    pub fn printer_irq(&self) -> bool {
        self.printer.irq && self.printer.control & 0x10 != 0
    }

    pub fn acknowledge_printer(&mut self) {
        self.printer.irq = false;
    }

    pub fn take_printed(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.printer.output)
    }

    fn memory_offset(&self, offset: usize, len: usize) -> Option<usize> {
        let aperture = if self.config & 2 != 0 {
            VRAM_SIZE
        } else {
            PAGE_SIZE
        };
        if offset.checked_add(len)? > aperture {
            return None;
        }
        let start = if self.config & 1 == 0 {
            offset & 0xfff
        } else {
            offset
        };
        // Aligned bus transactions cannot span a mirror boundary.
        (self.config & 1 != 0 || start + len <= 0x1000).then_some(start)
    }

    fn dots_per_character(&self) -> usize {
        if self.mode & GRAPHICS != 0 {
            16
        } else {
            9
        }
    }

    fn status(&self) -> u8 {
        let beam = self.crtc.beam(self.dots_per_character());
        let video = self.mode & VIDEO != 0
            && beam.displayed
            && self
                .cell(beam.address, beam.raster)
                .dot(beam.dot, self.dots_per_character())
                != Intensity::Off;
        (u8::from(!beam.vsync) << 7)
            | (u8::from(video) << 3)
            | (u8::from(self.light_pen) << 1)
            | u8::from(beam.hsync)
    }
}
