//! Curses input modes over the POSIX terminal line discipline.
use core::{ffi::c_int, fmt};

use crate::termios::{ICANON, ICRNL, IEXTEN, IGNCR, INLCR, INPCK, ISIG, ISTRIP, IXANY, IXOFF, IXON, NOFLSH};

use super::{screen, status, tcgetattr, tcsetattr, Output, Screen, Termios, ERR, OK, TCSANOW, VMIN, VTIME, Window};
use super::super::terminfo::{cur_term, SavedMode};

const RAW_INPUT: u32 = IGNCR | INLCR | INPCK | ISTRIP | IXANY | IXOFF;

impl Screen {
    pub(super) fn emit_meta(&self, enabled: bool) -> fmt::Result {
        let mut output = Output::new(&self.terminal);
        output.optional(&self.terminal, if enabled { b"smm" } else { b"rmm" }, 1)?;
        output.flush()
    }

    pub(super) fn install_mode(&mut self, attrs: Termios) -> Result<(), u32> {
        if self.input_tty {
            tcsetattr(self.input_fd, TCSANOW, &attrs)?;
        }
        self.applied = attrs;
        Ok(())
    }

    pub(super) fn input_mode(&self) -> Result<Termios, u32> {
        if self.input_tty { tcgetattr(self.input_fd) } else { Ok(self.applied) }
    }

    pub(super) fn apply_program(&mut self, program: Termios) -> c_int {
        if self.active && self.install_mode(program).is_err() {
            return ERR;
        }
        self.program = program;
        OK
    }

    fn mode_for_update(&self) -> Termios {
        if self.active { self.applied } else { self.program }
    }

    fn newline_flags(program: &mut Termios, enabled: bool) {
        program.c_iflag &= !ICRNL;
        if enabled && program.c_lflag & ICANON != 0 {
            program.c_iflag = program.c_iflag & !IGNCR | ICRNL;
        }
    }

    pub(super) fn input_timeout(&self, timeout: c_int) -> c_int {
        let tenths = self.applied.c_cc[VTIME];
        if self.applied.c_lflag & ICANON == 0 && self.applied.c_cc[VMIN] == 0 && tenths != 0 {
            let halfdelay = i32::from(tenths) * 100;
            if timeout < 0 { halfdelay } else { timeout.min(halfdelay) }
        } else {
            timeout
        }
    }
}

fn set_meta_width(program: &mut Termios, enabled: bool) {
    if enabled { program.c_iflag &= !ISTRIP } else { program.c_iflag |= ISTRIP }
}

#[no_mangle]
pub unsafe extern "C" fn meta(_window: *mut Window, enabled: bool) -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    let mut program = screen.mode_for_update();
    set_meta_width(&mut program, enabled);
    if screen.active {
        let saved = screen.applied;
        if screen.install_mode(program).is_err() {
            return ERR;
        }
        if screen.emit_meta(enabled).is_err() {
            let _ = screen.install_mode(saved);
            return ERR;
        }
    }
    screen.program = program;
    screen.meta_input = Some(enabled);
    OK
}

unsafe fn define_mode(mode: SavedMode) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return status(unsafe { cur_term.as_mut() }.is_some_and(|terminal| terminal.save_mode(mode)));
    };
    let Ok(attrs) = screen.input_mode() else { return ERR };
    match mode {
        SavedMode::Program => screen.program = attrs,
        SavedMode::Shell => screen.shell = attrs,
    }
    screen.applied = attrs;
    OK
}

unsafe fn restore_mode(mode: SavedMode) -> c_int {
    if let Some(screen) = unsafe { screen() } {
        let attrs = match mode {
            SavedMode::Program => screen.program,
            SavedMode::Shell => screen.shell,
        };
        return status(screen.install_mode(attrs).is_ok());
    }
    status(unsafe { cur_term.as_ref() }.is_some_and(|terminal| terminal.restore_mode(mode)))
}

#[no_mangle]
pub unsafe extern "C" fn def_prog_mode() -> c_int {
    unsafe { define_mode(SavedMode::Program) }
}

#[no_mangle]
pub unsafe extern "C" fn def_shell_mode() -> c_int {
    unsafe { define_mode(SavedMode::Shell) }
}

#[no_mangle]
pub unsafe extern "C" fn reset_prog_mode() -> c_int {
    unsafe { restore_mode(SavedMode::Program) }
}

#[no_mangle]
pub unsafe extern "C" fn reset_shell_mode() -> c_int {
    unsafe { restore_mode(SavedMode::Shell) }
}

#[no_mangle]
pub unsafe extern "C" fn savetty() -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    screen.saved = Some(screen.program);
    OK
}

#[no_mangle]
pub unsafe extern "C" fn resetty() -> c_int {
    let Some(screen) = (unsafe { screen() }) else { return ERR };
    status(screen.saved.is_some_and(|attrs| screen.install_mode(attrs).is_ok()))
}

#[derive(Clone, Copy)]
enum Mode {
    Cooked,
    RestoreCooked,
    Cbreak,
    HalfDelay(u8),
    Raw,
}

unsafe fn set_mode(mode: Mode) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    let mut program = screen.mode_for_update();
    if matches!(mode, Mode::Raw) {
        program.c_iflag &= !(RAW_INPUT | IXON);
        program.c_lflag &= !(ISIG | IEXTEN);
    } else {
        program.c_iflag = (program.c_iflag & !RAW_INPUT) | (screen.shell.c_iflag & RAW_INPUT);
        program.c_lflag = (program.c_lflag & !IEXTEN) | (screen.shell.c_lflag & IEXTEN);
    }
    if matches!(mode, Mode::RestoreCooked) {
        program.c_lflag |= ISIG;
        program.c_iflag |= IXON;
    }
    if let Some(enabled) = screen.meta_input {
        set_meta_width(&mut program, enabled);
    }
    let (min, time) = match mode {
        Mode::Cooked | Mode::RestoreCooked => {
            program.c_lflag |= ICANON;
            (screen.shell.c_cc[VMIN], screen.shell.c_cc[VTIME])
        }
        Mode::HalfDelay(tenths) => {
            program.c_lflag &= !ICANON;
            (0, tenths)
        }
        Mode::Cbreak | Mode::Raw => {
            program.c_lflag &= !ICANON;
            (1, 0)
        }
    };
    program.c_cc[VMIN] = min;
    program.c_cc[VTIME] = time;
    Screen::newline_flags(&mut program, screen.newline);
    screen.apply_program(program)
}

#[no_mangle]
pub unsafe extern "C" fn cbreak() -> c_int {
    unsafe { set_mode(Mode::Cbreak) }
}

#[no_mangle]
pub unsafe extern "C" fn nocbreak() -> c_int {
    unsafe { set_mode(Mode::Cooked) }
}

#[no_mangle]
pub unsafe extern "C" fn raw() -> c_int {
    unsafe { set_mode(Mode::Raw) }
}

#[no_mangle]
pub unsafe extern "C" fn noraw() -> c_int {
    unsafe { set_mode(Mode::RestoreCooked) }
}

#[no_mangle]
pub unsafe extern "C" fn halfdelay(tenths: c_int) -> c_int {
    if !(1..=255).contains(&tenths) {
        return ERR;
    }
    unsafe { set_mode(Mode::HalfDelay(tenths as u8)) }
}

unsafe fn set_newline(enabled: bool) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    let mut program = screen.mode_for_update();
    Screen::newline_flags(&mut program, enabled);
    if screen.apply_program(program) == ERR {
        return ERR;
    }
    screen.newline = enabled;
    OK
}

#[no_mangle]
pub unsafe extern "C" fn nl() -> c_int {
    unsafe { set_newline(true) }
}

#[no_mangle]
pub unsafe extern "C" fn nonl() -> c_int {
    unsafe { set_newline(false) }
}

#[no_mangle]
pub unsafe extern "C" fn intrflush(_window: *mut Window, enabled: bool) -> c_int {
    let Some(screen) = (unsafe { screen() }) else {
        return ERR;
    };
    let mut program = screen.mode_for_update();
    if enabled {
        program.c_lflag &= !NOFLSH;
    } else {
        program.c_lflag |= NOFLSH;
    }
    screen.apply_program(program)
}

#[no_mangle]
pub unsafe extern "C" fn qiflush() {
    unsafe { intrflush(core::ptr::null_mut(), true) };
}

#[no_mangle]
pub unsafe extern "C" fn noqiflush() {
    unsafe { intrflush(core::ptr::null_mut(), false) };
}
