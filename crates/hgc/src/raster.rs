use crate::{Hgc, BLINK, GRAPHICS, PAGE_ONE, PAGE_SIZE, VIDEO};

const FONT: &[u8; 256 * 14] = include_bytes!("../assets/mda9.f14");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Intensity {
    #[default]
    Off,
    Normal,
    Bright,
}

pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<Intensity>,
}

pub(crate) struct Cell {
    bits: u16,
    foreground: Intensity,
    background: Intensity,
}

impl Cell {
    pub fn dot(&self, index: usize, dots: usize) -> Intensity {
        if self.bits & (1 << (dots - 1 - index)) == 0 {
            self.background
        } else {
            self.foreground
        }
    }
}

impl Hgc {
    /// Compose the active picture using the current VRAM and CRTC field state.
    pub fn frame(&self) -> Frame {
        let dots = self.dots_per_character();
        let columns = self.crtc.displayed_columns();
        let rasters = self.crtc.rasters();
        let width = columns * dots;
        let height = self.crtc.displayed_rows() * rasters;
        let mut pixels = vec![Intensity::Off; width * height];
        if self.mode & VIDEO != 0 && width != 0 {
            for (y, line) in pixels.chunks_exact_mut(width).enumerate() {
                let raster = y % rasters;
                for (column, output) in line.chunks_exact_mut(dots).enumerate() {
                    let address = self.crtc.address(y / rasters, column);
                    let cell = self.cell(address, raster);
                    for (index, pixel) in output.iter_mut().enumerate() {
                        *pixel = cell.dot(index, dots);
                    }
                }
            }
        }
        Frame {
            width,
            height,
            pixels,
        }
    }

    pub(crate) fn cell(&self, address: usize, raster: usize) -> Cell {
        let page = usize::from(self.mode & PAGE_ONE != 0) * PAGE_SIZE;
        if self.mode & GRAPHICS != 0 {
            let word = page + ((raster & 3) << 13) + ((address << 1) & 0x1fff);
            return Cell {
                bits: u16::from_be_bytes([self.vram[word], self.vram[word + 1]]),
                foreground: Intensity::Normal,
                background: Intensity::Off,
            };
        }

        let text_mask = if self.config & 1 != 0 { 0x7fff } else { 0xfff };
        let word = (address << 1) & text_mask;
        // The text attribute fetch stays on page 0 even with page 1 selected.
        let character = self.vram[page + word];
        let attribute = self.vram[word + 1];
        let blink = self.mode & BLINK != 0;
        let (foreground, background) = colors(attribute, blink);

        let glyph = if raster < 14 {
            FONT[usize::from(character) * 14 + raster]
        } else {
            0
        };
        let ninth = u16::from((0xc0..=0xdf).contains(&character) && glyph & 1 != 0);
        let mut bits = (u16::from(glyph) << 1) | ninth;
        if attribute & 7 == 1 && raster == 12 {
            bits = 0x1ff;
        }
        if self.crtc.cursor(address, raster) {
            // The cursor inverts the cell, including the ninth dot.
            return Cell {
                bits: bits ^ 0x1ff,
                foreground: if foreground == background {
                    Intensity::Normal
                } else {
                    foreground
                },
                background,
            };
        }
        if blink && attribute & 0x80 != 0 && self.crtc.fields & 16 != 0 {
            bits = 0;
        }
        Cell {
            bits,
            foreground,
            background,
        }
    }
}

fn colors(attribute: u8, blink: bool) -> (Intensity, Intensity) {
    use Intensity::{Bright, Normal, Off};
    match attribute & 0x77 {
        0 => (Off, Off),
        0x70 => (
            Off,
            if !blink && attribute & 0x80 != 0 {
                Bright
            } else {
                Normal
            },
        ),
        _ => (if attribute & 8 != 0 { Bright } else { Normal }, Off),
    }
}
