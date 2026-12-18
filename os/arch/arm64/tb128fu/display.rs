use core::{arch::asm, ptr};
pub const BASE: usize = 0x5c00_0000;
pub const SIZE: usize = 0xf0_0000;
pub const WIDTH: usize = 1200;
pub const HEIGHT: usize = 2000;
const _: () = assert!(WIDTH * HEIGHT * 4 <= SIZE);
// Original MDA ASCII plus tablet Cyrillic glyphs. See crates/hgc/assets/FONT.md.
#[path = "cyrillic.rs"]
mod cyrillic;
pub use cyrillic::Decoder;
pub const FONT: &[u8; 256 * 14] =
    &cyrillic::extend(*include_bytes!("../../../../crates/hgc/assets/mda9.f14"));

// Only the visible area of the validated splash reservation is readable.
// The terminal owns the single core for the duration of this iteration.
pub fn pixels() -> impl Iterator<Item = u32> {
    (0..WIDTH * HEIGHT).map(|i| unsafe { (BASE as *const u32).add(i).read_volatile() })
}

// Assume packed 32-bit pixels. Grayscale is independent of RGB/BGR order.
pub fn draw(row: usize, column: usize, text: &[u8]) {
    const SCALE: usize = 5;
    let y = 96 + row * 86;
    for (i, &ch) in text.iter().enumerate() {
        let x = 80 + (column + i) * 9 * SCALE;
        for dy in 0..14 * SCALE {
            let bits = FONT[ch as usize * 14 + dy / SCALE];
            for dx in 0..9 * SCALE {
                let pixel = if (bits as u16) << (dx / SCALE) & 128 != 0 {
                    0xffffffff
                } else {
                    0xff181818
                };
                let index = (y + dy) * WIDTH + x + dx;
                if index < WIDTH * HEIGHT {
                    unsafe { ptr::write_volatile((BASE as *mut u32).add(index), pixel) };
                }
            }
        }
    }
    unsafe { asm!("dsb sy") }
}
