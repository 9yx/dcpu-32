//! Read a group password from the foreground controlling terminal.

use core::{ffi::CStr, sync::atomic::{AtomicI32, Ordering}};
use dcpu32_programs::io::write_all;
use dcpu32_user::{
    close, ffi::crypt, getpgrp, open, read_byte_with_sigmask,
    signal::{
        raise, sigaction, signal_bit, sigprocmask, SigAction, SigSet,
        SIGALRM, SIGHUP, SIGINT, SIGPIPE, SIGQUIT, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU,
        SIG_BLOCK, SIG_SETMASK,
    },
    tcflush, tcgetattr, tcgetpgrp, tcsetattr, termios::{ECHO, ECHONL, TCIFLUSH, TCSANOW},
    EINTR, EPERM, O_CLOEXEC, O_NOCTTY, O_RDONLY,
};

const SIGNALS: [i32; 9] = [SIGALRM, SIGHUP, SIGINT, SIGPIPE, SIGQUIT, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU];
static INTERRUPTED: AtomicI32 = AtomicI32::new(0);

pub(super) fn authorize(hash: &CStr) -> Result<(), u32> {
    let expected = hash.to_bytes();
    // The guest crypt implementation accepts only the traditional DES format.
    if expected.len() != 13 || !expected.iter().all(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'/')) {
        return Err(EPERM);
    }
    let tty = Tty(open(b"/dev/tty", O_RDONLY | O_NOCTTY | O_CLOEXEC)?);
    if tcgetpgrp(tty.0)? != getpgrp()? {
        return Err(EPERM);
    }
    let mut secret = Password([0; 9]);
    tty.read_password(&mut secret)?;
    let result = unsafe { crypt(secret.0.as_ptr().cast(), hash.as_ptr()) };
    if result.is_null() {
        return Err(EPERM);
    }
    let actual = unsafe { CStr::from_ptr(result) }.to_bytes();
    let difference = actual.iter().zip(expected).fold(0, |diff, (a, b)| diff | (a ^ b));
    if actual.len() == expected.len() && difference == 0 { Ok(()) } else { Err(EPERM) }
}

struct Password([u8; 9]);

impl Drop for Password {
    fn drop(&mut self) {
        for byte in &mut self.0 {
            unsafe { core::ptr::write_volatile(byte, 0) };
        }
    }
}

struct Tty(i32);

impl Tty {
    fn read_password(&self, secret: &mut Password) -> Result<(), u32> {
        let original = tcgetattr(self.0)?;
        let signals = PromptSignals::install()?;
        let mut quiet = original;
        quiet.c_lflag &= !(ECHO | ECHONL);
        tcflush(self.0, TCIFLUSH)?;
        tcsetattr(self.0, TCSANOW, &quiet)?;
        let result = signals.prompt().and_then(|()| self.read_line(secret, signals.wait_mask));
        let flushed = tcflush(self.0, TCIFLUSH);
        let restored = tcsetattr(self.0, TCSANOW, &original);
        let interrupted = INTERRUPTED.load(Ordering::Relaxed);
        drop(signals);
        if interrupted != 0 {
            let _ = raise(interrupted);
            return Err(EINTR);
        }
        let _ = write_all(2, b"\n");
        restored.and(flushed).and(result)
    }

    fn read_line(&self, secret: &mut Password, wait_mask: SigSet) -> Result<(), u32> {
        let mut length = 0;
        let mut valid = true;
        loop {
            let received = read_byte_with_sigmask(self.0, wait_mask);
            if INTERRUPTED.load(Ordering::Relaxed) != 0 {
                return Err(EINTR);
            }
            match received? {
                Some(b'\n' | b'\r') if valid => return Ok(()),
                Some(b'\n' | b'\r') | None => return Err(EPERM),
                Some(byte) if length < 8 && byte != 0 && byte.is_ascii() => {
                    secret.0[length] = byte;
                    length += 1;
                }
                Some(_) => valid = false,
            }
        }
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        let _ = close(self.0);
    }
}

struct PromptSignals {
    original_mask: SigSet,
    wait_mask: SigSet,
    actions: [Option<SigAction>; SIGNALS.len()],
}

impl PromptSignals {
    fn install() -> Result<Self, u32> {
        let original_mask = sigprocmask(SIG_BLOCK, Some(SigSet::MAX))?;
        let mut state = Self { original_mask, wait_mask: SigSet::MAX, actions: [None; SIGNALS.len()] };
        INTERRUPTED.store(0, Ordering::Relaxed);
        for (index, signal) in SIGNALS.into_iter().enumerate() {
            let previous = sigaction(signal, None)?;
            if previous.is_ignored() {
                continue;
            }
            state.actions[index] = Some(sigaction(signal, Some(SigAction::handler(interrupt, 0, 0)))?);
            state.wait_mask &= !signal_bit(signal).unwrap();
        }
        state.wait_mask |= original_mask;
        Ok(state)
    }

    fn prompt(&self) -> Result<(), u32> {
        sigprocmask(SIG_SETMASK, Some(self.wait_mask))?;
        let result = if INTERRUPTED.load(Ordering::Relaxed) == 0 { write_all(2, b"Password: ") } else { Err(EINTR) };
        let blocked = sigprocmask(SIG_BLOCK, Some(SigSet::MAX));
        blocked.and(result)
    }
}

impl Drop for PromptSignals {
    fn drop(&mut self) {
        for (signal, action) in SIGNALS.into_iter().zip(self.actions) {
            if let Some(action) = action {
                let _ = sigaction(signal, Some(action));
            }
        }
        let _ = sigprocmask(SIG_SETMASK, Some(self.original_mask));
    }
}

extern "C" fn interrupt(signal: i32) {
    INTERRUPTED.store(signal, Ordering::Relaxed);
}
