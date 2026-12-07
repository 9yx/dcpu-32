//! Indexed foreground/background pairs for the current terminfo screen.
use core::{ffi::{c_int, c_short}, fmt, mem::size_of, slice};

use super::{free, malloc, screen, Output, Screen, Terminal, COLOR_MASK, ERR, OK};

const PAIR_SHIFT: u32 = 16;
const MAX_INDEX_COUNT: i32 = i16::MAX as i32 + 1;

#[no_mangle]
pub static mut COLORS: c_int = 0;
#[no_mangle]
pub static mut COLOR_PAIRS: c_int = 0;

pub(super) fn clear_globals() {
    unsafe {
        COLORS = 0;
        COLOR_PAIRS = 0;
    }
}

pub(super) fn publish(screen: &Screen) {
    if let Some(state) = &screen.colors {
        unsafe {
            COLORS = state.colors;
            COLOR_PAIRS = state.count;
        }
    } else {
        clear_globals();
    }
}

pub(super) fn pair_number(cell: u32) -> c_short {
    ((cell & COLOR_MASK) >> PAIR_SHIFT) as c_short
}

pub(super) fn pair_bits(pair: c_short) -> u32 {
    (pair as u32) << PAIR_SHIFT & COLOR_MASK
}

pub(super) fn window_pair(pair: c_short) -> bool {
    pair == 0 || (pair > 0 && c_int::from(pair) < unsafe { COLOR_PAIRS })
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Pair {
    foreground: c_short,
    background: c_short,
}

impl Pair {
    const UNDEFINED: Self = Self { foreground: -1, background: -1 };
    const DEFAULT: Self = Self { foreground: 7, background: 0 };
}

pub(super) struct ColorState {
    pairs: *mut Pair,
    colors: i32,
    count: i32,
    legacy: bool,
    palette: Option<Palette>,
}

impl Drop for ColorState {
    fn drop(&mut self) {
        unsafe { free(self.pairs.cast()) };
    }
}

#[derive(Clone, Copy)]
struct Rgb(c_short, c_short, c_short);

impl Rgb {
    fn default_for(index: c_short) -> Self {
        let intensity = if index < 8 { 680 } else { 1000 };
        let channel = |mask| if index & mask == 0 { 0 } else { intensity };
        Self(channel(1), channel(2), channel(4))
    }

    fn parameters(self, hls: bool) -> (i32, i32, i32) {
        let (r, g, b) = (i32::from(self.0), i32::from(self.1), i32::from(self.2));
        if !hls {
            return (r, g, b);
        }
        let low = r.min(g).min(b);
        let high = r.max(g).max(b);
        let delta = high - low;
        let sum = high + low;
        let lightness = sum / 20;
        if delta == 0 {
            return (0, lightness, 0);
        }
        let saturation = 100 * delta / if sum < 1000 { sum } else { 2000 - sum };
        // DEC terminals put blue at zero degrees, red at 120 and green at 240.
        let hue = if high == r {
            120 + 60 * (g - b) / delta
        } else if high == g {
            240 + 60 * (b - r) / delta
        } else {
            360 + 60 * (r - g) / delta
        };
        (hue.rem_euclid(360), lightness, saturation)
    }
}

struct Palette {
    entries: *mut Option<Rgb>,
    count: usize,
    hls: bool,
}

impl Palette {
    fn allocate(count: usize, hls: bool) -> Option<Self> {
        let entries = malloc(count * size_of::<Option<Rgb>>()).cast::<Option<Rgb>>();
        if entries.is_null() {
            return None;
        }
        for index in 0..count {
            unsafe { entries.add(index).write(None) };
        }
        Some(Self { entries, count, hls })
    }

    fn entries(&self) -> &[Option<Rgb>] {
        unsafe { slice::from_raw_parts(self.entries, self.count) }
    }
}

impl Drop for Palette {
    fn drop(&mut self) {
        unsafe { free(self.entries.cast()) };
    }
}

fn mutable_palette(terminal: &Terminal) -> bool {
    terminal.boolean_capability(b"ccc")
        && terminal.capability(b"initc").is_some_and(|sequence| !sequence.is_empty())
}

fn capabilities(terminal: &Terminal) -> Option<(i32, i32, bool)> {
    let colors = terminal.numeric_capability(b"colors")?.min(MAX_INDEX_COUNT);
    let pairs = terminal.numeric_capability(b"pairs")?.min(MAX_INDEX_COUNT);
    let supports = |code| terminal.capability(code).is_some_and(|value| !value.is_empty());
    if colors < 8 || pairs < 2 || !supports(b"sgr0") {
        return None;
    }
    if supports(b"setaf") && supports(b"setab") {
        Some((colors, pairs, false))
    } else if supports(b"setf") && supports(b"setb") {
        Some((colors, pairs, true))
    } else {
        None
    }
}

impl ColorState {
    pub(super) fn retarget(&mut self, terminal: &Terminal) -> Option<()> {
        let (colors, count, legacy) = capabilities(terminal)?;
        if colors < self.colors || count < self.count
            || (self.palette.is_some() && !mutable_palette(terminal))
        {
            return None;
        }
        self.legacy = legacy;
        if let Some(palette) = &mut self.palette {
            palette.hls = terminal.boolean_capability(b"hls");
        }
        Some(())
    }

    fn slot(&self, pair: c_short) -> Option<*mut Pair> {
        (pair >= 0 && i32::from(pair) < self.count)
            .then(|| unsafe { self.pairs.add(pair as usize) })
    }

    fn pair(&self, pair: c_short) -> Option<Pair> {
        let pair = unsafe { self.slot(pair)?.read() };
        (pair != Pair::UNDEFINED).then_some(pair)
    }

    fn terminal_index(&self, index: i32) -> i32 {
        if self.legacy && index < 16 {
            // Legacy terminfo orders blue before red.
            (index & !5) | ((index & 1) << 2) | ((index & 4) >> 2)
        } else {
            index
        }
    }

    fn emit_color(
        &self, terminal: &mut Terminal, output: &mut Output, index: i32, rgb: Rgb, hls: bool,
    ) -> fmt::Result {
        let (r, g, b) = rgb.parameters(hls);
        let index = self.terminal_index(index);
        let mut buffer = [0; 256];
        let length = terminal.expand_capability(b"initc", [index, r, g, b, 0, 0, 0, 0, 0], &mut buffer)
            .filter(|&length| length != 0).ok_or(fmt::Error)?;
        output.capability(&buffer[..length], 1)
    }

    pub(super) fn restore_defaults(&self, terminal: &Terminal, output: &mut Output) -> fmt::Result {
        if self.palette.as_ref().is_some_and(|palette| palette.entries().iter().any(Option::is_some)) {
            output.optional(terminal, b"oc", 1)?;
        }
        output.optional(terminal, b"op", 1)
    }

    pub(super) fn restore_palette(&self, terminal: &mut Terminal) -> fmt::Result {
        if let Some(palette) = &self.palette {
            let mut output = Output::new(terminal);
            for (index, color) in palette.entries().iter().enumerate() {
                if let Some(rgb) = color {
                    self.emit_color(terminal, &mut output, index as i32, *rgb, palette.hls)?;
                }
            }
            output.flush()?;
        }
        Ok(())
    }

    pub(super) fn emit(
        &self, cell: u32, terminal: &mut Terminal, output: &mut Output, buffer: &mut [u8],
    ) -> Result<bool, fmt::Error> {
        let number = pair_number(cell);
        let Some(commands) = self.commands(number) else {
            return Ok(false);
        };
        for (code, index) in commands {
            let length = terminal.expand_capability(code, [index, 0, 0, 0, 0, 0, 0, 0, 0], buffer)
                .filter(|&length| length != 0).ok_or(fmt::Error)?;
            output.capability(&buffer[..length], 1)?;
        }
        Ok(true)
    }

    pub(super) fn commands(&self, number: c_short) -> Option<[(&'static [u8], i32); 2]> {
        let pair = self.pair(number).filter(|_| number != 0)?;
        let (foreground, background): (&[u8], &[u8]) =
            if self.legacy { (b"setf", b"setb") } else { (b"setaf", b"setab") };
        Some([(foreground, self.terminal_index(i32::from(pair.foreground))),
              (background, self.terminal_index(i32::from(pair.background)))])
    }
}

#[no_mangle]
pub unsafe extern "C" fn has_colors() -> bool {
    unsafe { screen() }.is_some_and(|screen| capabilities(&screen.terminal).is_some())
}

#[no_mangle]
pub unsafe extern "C" fn can_change_color() -> bool {
    unsafe { screen() }.is_some_and(|screen| {
        capabilities(&screen.terminal).is_some() && mutable_palette(&screen.terminal)
    })
}

#[no_mangle]
pub unsafe extern "C" fn start_color() -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    if screen.colors.is_some() {
        return OK;
    }
    let Some((colors, count, legacy)) = capabilities(&screen.terminal) else {
        return ERR;
    };
    let palette = if mutable_palette(&screen.terminal) {
        let Some(palette) = Palette::allocate(colors as usize, screen.terminal.boolean_capability(b"hls")) else {
            return ERR;
        };
        Some(palette)
    } else {
        None
    };
    let pairs = malloc(count as usize * size_of::<Pair>()).cast::<Pair>();
    if pairs.is_null() {
        return ERR;
    }
    let state = ColorState { pairs, colors, count, legacy, palette };
    unsafe {
        pairs.write(Pair::DEFAULT);
        for index in 1..count as usize {
            pairs.add(index).write(Pair::UNDEFINED);
        }
    }
    let mut output = Output::new(&screen.terminal);
    if output.optional(&screen.terminal, b"oc", 1)
        .and_then(|_| output.optional(&screen.terminal, b"op", 1))
        .and_then(|_| output.flush()).is_err()
    {
        return ERR;
    }
    screen.colors = Some(state);
    unsafe {
        COLORS = colors;
        COLOR_PAIRS = count;
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn init_color(index: c_short, r: c_short, g: c_short, b: c_short) -> c_int {
    if index < 0 || ![r, g, b].into_iter().all(|value| (0..=1000).contains(&value)) {
        return ERR;
    }
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    let Some(colors) = &screen.colors else {
        return ERR;
    };
    let Some(palette) = colors.palette.as_ref().filter(|palette| (index as usize) < palette.count) else {
        return ERR;
    };
    let rgb = Rgb(r, g, b);
    if screen.active {
        let mut output = Output::new(&screen.terminal);
        if colors.emit_color(&mut screen.terminal, &mut output, i32::from(index), rgb, palette.hls)
            .and_then(|_| output.flush()).is_err()
        {
            return ERR;
        }
    }
    unsafe { palette.entries.add(index as usize).write(Some(rgb)) };
    OK
}

#[no_mangle]
pub unsafe extern "C" fn color_content(
    index: c_short, r: *mut c_short, g: *mut c_short, b: *mut c_short,
) -> c_int {
    if index < 0 || i32::from(index) >= unsafe { COLORS } || r.is_null() || g.is_null() || b.is_null() {
        return ERR;
    }
    let Some(colors) = (unsafe { screen() }).and_then(|screen| screen.colors.as_ref()) else {
        return ERR;
    };
    let rgb = colors.palette.as_ref().and_then(|palette| palette.entries()[index as usize])
        .unwrap_or_else(|| Rgb::default_for(index));
    unsafe {
        r.write(rgb.0);
        g.write(rgb.1);
        b.write(rgb.2);
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn init_pair(pair: c_short, foreground: c_short, background: c_short) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    let limit = unsafe { COLORS };
    if pair <= 0 || foreground < 0 || background < 0
        || i32::from(foreground) >= limit || i32::from(background) >= limit
    {
        return ERR;
    }
    let Some(slot) = screen.colors.as_ref().and_then(|colors| colors.slot(pair)) else {
        return ERR;
    };
    let next = Pair { foreground, background };
    let old = unsafe { slot.replace(next) };
    if old != Pair::UNDEFINED && old != next {
        screen.clear = true;
        if screen.active && screen.paint().is_err() {
            return ERR;
        }
    }
    OK
}

#[no_mangle]
pub unsafe extern "C" fn pair_content(pair: c_short, foreground: *mut c_short, background: *mut c_short) -> c_int {
    if foreground.is_null() || background.is_null() {
        return ERR;
    }
    let Some(pair) = (unsafe { screen() }).and_then(|screen| screen.colors.as_ref())
        .and_then(|colors| colors.pair(pair))
    else {
        return ERR;
    };
    unsafe {
        foreground.write(pair.foreground);
        background.write(pair.background);
    }
    OK
}
