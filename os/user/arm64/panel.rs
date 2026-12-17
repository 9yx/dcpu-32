//! PID 1 paints an indexed GPI surface. PID 2 presents it during a
//! synchronous terminal write, while the producer is blocked.
use super::{browser::Browser, display, files, write};
use dcpu32_gpi::{font::ImageFont, Gpi, GpiResult, Point, Rect, Rgb};

const W: usize = 540;
const H: usize = 300;
const X: usize = 60;
const Y: usize = 1290;
const _: () = assert!(X + W * 2 <= display::WIDTH && Y + H * 2 <= display::HEIGHT);
static mut PIXELS: [u8; W * H] = [0; W * H];
static mut PRESENTED: bool = false;
const INK: usize = 0;
const PAPER: usize = 1;
const TITLE: usize = 2;
const WHITE: usize = 3;
const SHADOW: usize = 4;
const LIGHT: usize = 5;
const ACCENT: usize = 6;
const COLORS: [Rgb; 7] = [
    Rgb::new(21, 35, 51),
    Rgb::new(228, 235, 237),
    Rgb::new(12, 82, 96),
    Rgb::WHITE,
    Rgb::new(112, 135, 147),
    Rgb::new(246, 249, 250),
    Rgb::new(35, 145, 129),
];

fn rect(ps: &mut Gpi, x: i32, y: i32, w: i32, h: i32, color: usize) -> GpiResult<()> {
    ps.fill_device_rectangle(Rect::new(x, y, x + w, y + h), color as i32)
}

fn label(ps: &mut Gpi, x: i32, y: i32, color: usize, text: &[u8]) -> GpiResult<()> {
    ps.set_foreground(color as i32)?;
    ps.char_string_at(Point::new(x, y), &ImageFont::hercules(display::FONT), text)
}

fn preview(ps: &mut Gpi, name: &[u8]) -> GpiResult<()> {
    // Files created by put contain one short line of printable ASCII.
    let mut text = [0; 40];
    let mut length = 0;
    let read = files::read(name, |bytes| {
        let n = bytes.len().min(text.len() - length);
        text[length..length + n].copy_from_slice(&bytes[..n]);
        length += n;
    });
    rect(ps, 65, 69, 420, 160, SHADOW)?;
    rect(ps, 59, 75, 420, 160, INK)?;
    rect(ps, 61, 77, 416, 156, PAPER)?;
    rect(ps, 64, 198, 410, 32, TITLE)?;
    label(ps, 77, 209, WHITE, name)?;
    rect(ps, 70, 120, 397, 70, WHITE)?;
    if read.is_err() {
        label(ps, 81, 150, INK, b"Cannot read file")?;
    } else if length == 0 {
        label(ps, 81, 150, SHADOW, b"(empty file)")?;
    } else {
        label(ps, 81, 150, INK, &text[..length])?;
    }
    label(ps, 76, 92, TITLE, b"Read only")?;
    rect(ps, 324, 84, 143, 28, TITLE)?;
    label(ps, 341, 93, WHITE, b"POWER   Back")
}

fn paint(pixels: &mut [u8], browser: Option<&mut Browser>) -> GpiResult<()> {
    pixels.fill(SHADOW as u8);
    let mut ps = Gpi::new(pixels, W as u32, H as u32, &COLORS)?;
    for (i, c) in COLORS.iter().enumerate() {
        ps.set_logical_color(i as u8, *c)?;
    }
    rect(&mut ps, 0, 2, 538, 298, WHITE)?;
    rect(&mut ps, 2, 2, 536, 296, PAPER)?;
    rect(&mut ps, 5, 261, 530, 34, TITLE)?;
    rect(&mut ps, 15, 271, 20, 12, PAPER)?;
    rect(&mut ps, 15, 283, 9, 3, PAPER)?;
    label(&mut ps, 46, 273, WHITE, b"/tmp   |   RAM files")?;
    label(&mut ps, 493, 273, WHITE, b"GPI")?;
    rect(&mut ps, 6, 36, 528, 220, LIGHT)?;
    let mut count = 0;
    let mut selected = [0; 20];
    let mut len = 0;
    let mut result = Ok(());
    files::visit(|name| {
        if result.is_err() {
            return;
        }
        let x = 18 + 264 * (count / 8) as i32;
        let y = 236 - 27 * (count % 8) as i32;
        result = (|| {
            let active = browser.as_ref().is_some_and(|b| b.selected == count);
            if active {
                if name.len() > selected.len() {
                    return Err(dcpu32_gpi::GpiError::CAPACITY);
                }
                len = name.len();
                selected[..len].copy_from_slice(name);
                rect(&mut ps, x - 8, y - 6, 254, 24, TITLE)?;
            }
            rect(&mut ps, x, y - 2, 12, 16, ACCENT)?;
            rect(&mut ps, x + 2, y + 7, 8, 2, WHITE)?;
            rect(&mut ps, x + 2, y + 3, 6, 2, WHITE)?;
            label(&mut ps, x + 23, y, if active { WHITE } else { INK }, name)
        })();
        count += 1;
    })
    .map_err(|_| dcpu32_gpi::GpiError::DEVICE_ERROR)?;
    result?;
    if count == 0 {
        label(&mut ps, 144, 144, INK, b"No files   /   put NAME TEXT")?;
    } else {
        rect(&mut ps, 269, 36, 1, 220, PAPER)?;
    }
    let mut total = *b"00 files";
    total[0] += count as u8 / 10;
    total[1] += count as u8 % 10;
    label(
        &mut ps,
        16,
        14,
        INK,
        match count {
            1 => b"1 file",
            0..=9 => &total[1..],
            _ => &total,
        },
    )?;
    if let Some(b) = browser {
        b.count = count;
        if b.preview && len != 0 {
            preview(&mut ps, &selected[..len])?;
        } else {
            label(&mut ps, 116, 14, TITLE, b"VOL +/-  Select    POWER  Open")?;
            if b.selected == count {
                rect(&mut ps, 434, 6, 96, 26, TITLE)?;
            }
            label(
                &mut ps,
                460,
                14,
                if b.selected == count { WHITE } else { TITLE },
                b"Close",
            )?;
        }
    } else {
        label(&mut ps, 354, 14, TITLE, b"9P2000.L  /  POSIX")?;
    }
    Ok(())
}

pub fn tap(view: &mut Browser, x: usize, y: usize) -> bool {
    if (X..X + 2 * W).contains(&x) && (Y..Y + 2 * H).contains(&y) {
        return view.tap((x - X) / 2, (y - Y) / 2);
    }
    true
}

pub fn refresh(browser: Option<&mut Browser>) -> bool {
    if paint(unsafe { &mut *(&raw mut PIXELS) }, browser).is_err() {
        return false;
    }
    unsafe {
        (&raw mut PRESENTED).write_volatile(false);
    }
    write(&[0x14]);
    unsafe { (&raw const PRESENTED).read_volatile() }
}

// Owned by PID 2. A hidden panel shares its area with USB diagnostics,
// so its next presentation must replace every pixel.
const INVALID: u8 = u8::MAX;
static mut PREVIOUS: [u8; W * H] = [INVALID; W * H];
const _: () = assert!(X % 2 == 0 && display::WIDTH % 2 == 0 && display::BASE % 8 == 0);

pub fn present(show: bool) {
    let frame = unsafe { &*(&raw const PIXELS) };
    let previous = unsafe { &mut *(&raw mut PREVIOUS) };
    let colors = COLORS.map(|c| u64::from(0xff000000 | c.to_u32()) * 0x100000001);
    let mut matches = true;
    for (row, line) in frame.chunks_exact(W).enumerate() {
        let old = &mut previous[row * W..(row + 1) * W];
        if show && old == line {
            continue;
        }
        let offset = (Y + row * 2) * display::WIDTH + X;
        let dst = (display::BASE + offset * 4) as *mut u64;
        for (col, &index) in line.iter().enumerate() {
            if show && index == old[col] {
                continue;
            }
            let pair = if show {
                colors[index as usize]
            } else {
                0xff181818ff181818
            };
            unsafe {
                dst.add(col).write_volatile(pair);
                dst.add(col + display::WIDTH / 2).write_volatile(pair);
            }
        }
        if show {
            for (col, &index) in line.iter().enumerate() {
                if index != old[col]
                    && unsafe { dst.add(col).read_volatile() } != colors[index as usize]
                {
                    matches = false;
                    break;
                }
            }
            old.copy_from_slice(line);
        }
    }
    unsafe {
        core::arch::asm!("dsb sy");
    }
    if !show || !matches {
        previous.fill(INVALID);
    }
    unsafe {
        (&raw mut PRESENTED).write_volatile(show && matches);
    }
}
