//! Indexed foreground/background pairs for the current terminfo screen.
use core::{ffi::{c_int, c_short}, fmt, mem::size_of};

use super::{free, malloc, screen, Output, Terminal, COLOR_MASK, ERR, OK};

const PAIR_SHIFT: u32 = 16;
const MAX_INDEX_COUNT: i32 = i16::MAX as i32 + 1;

#[no_mangle]
pub static mut COLORS: c_int = 0;
#[no_mangle]
pub static mut COLOR_PAIRS: c_int = 0;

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
    count: i32,
    legacy: bool,
}

impl Drop for ColorState {
    fn drop(&mut self) {
        unsafe { free(self.pairs.cast()) };
    }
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
    fn slot(&self, pair: c_short) -> Option<*mut Pair> {
        (pair >= 0 && i32::from(pair) < self.count)
            .then(|| unsafe { self.pairs.add(pair as usize) })
    }

    fn pair(&self, pair: c_short) -> Option<Pair> {
        let pair = unsafe { self.slot(pair)?.read() };
        (pair != Pair::UNDEFINED).then_some(pair)
    }

    pub(super) fn emit(
        &self, cell: u32, terminal: &mut Terminal, output: &mut Output, buffer: &mut [u8],
    ) -> Result<bool, fmt::Error> {
        let number = pair_number(cell);
        let Some(pair) = self.pair(number).filter(|_| number != 0) else {
            return Ok(false);
        };
        let (foreground, background): (&[u8], &[u8]) =
            if self.legacy { (b"setf", b"setb") } else { (b"setaf", b"setab") };
        for (code, index) in [(foreground, pair.foreground), (background, pair.background)] {
            let mut index = i32::from(index);
            if self.legacy && index < 8 {
                // Legacy terminfo orders blue before red.
                index = ((index & 1) << 2) | (index & 2) | ((index & 4) >> 2);
            }
            let length = terminal.expand_capability(code, [index, 0, 0, 0, 0, 0, 0, 0, 0], buffer)
                .filter(|&length| length != 0).ok_or(fmt::Error)?;
            output.capability(&buffer[..length], 1)?;
        }
        Ok(true)
    }
}

#[no_mangle]
pub unsafe extern "C" fn has_colors() -> bool {
    unsafe { screen() }.is_some_and(|screen| capabilities(&screen.terminal).is_some())
}

#[no_mangle]
pub extern "C" fn can_change_color() -> bool {
    false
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
    let pairs = malloc(count as usize * size_of::<Pair>()).cast::<Pair>();
    if pairs.is_null() {
        return ERR;
    }
    let state = ColorState { pairs, count, legacy };
    unsafe {
        pairs.write(Pair::DEFAULT);
        for index in 1..count as usize {
            pairs.add(index).write(Pair::UNDEFINED);
        }
    }
    let mut output = Output::new(&screen.terminal);
    if output.optional(&screen.terminal, b"op", 1).and_then(|_| output.flush()).is_err() {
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
