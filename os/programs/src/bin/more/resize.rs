//! Terminal size selection and signal-aware waiting for pager commands.
use core::sync::atomic::{AtomicU32, Ordering};
use dcpu32_user::{
    EBADF, EINTR,
    poll::{POLLIN, POLLNVAL, PollFd, ppoll},
    signal::{SIG_BLOCK, SIG_SETMASK, SIGCONT, SIGWINCH, SigAction, signal_bit, sigaction, sigprocmask},
    tcgetwinsize,
};

const RESIZE: u32 = 1;
const CONTINUE: u32 = 2;
static EVENTS: AtomicU32 = AtomicU32::new(0);

extern "C" fn notify(signal: i32) {
    EVENTS.fetch_or(if signal == SIGCONT { CONTINUE } else { RESIZE }, Ordering::Relaxed);
}

pub(super) struct Signals {
    resize: SigAction,
    resume: SigAction,
}

impl Signals {
    pub fn install() -> Result<Self, u32> {
        let handler = SigAction::handler(notify, 0, 0);
        let resize = sigaction(SIGWINCH, Some(handler))?;
        match sigaction(SIGCONT, Some(handler)) {
            Ok(resume) => Ok(Self { resize, resume }),
            Err(error) => {
                let _ = sigaction(SIGWINCH, Some(resize));
                Err(error)
            }
        }
    }

    pub fn watch(&self, fd: i32, update: &mut impl FnMut(bool) -> Result<(), u32>) -> Result<(), u32> {
        // Block across the flag check, then restore the caller's mask atomically
        // with the wait. An event arriving between these operations cannot be lost.
        let signals = signal_bit(SIGWINCH).unwrap() | signal_bit(SIGCONT).unwrap();
        let mask = sigprocmask(SIG_BLOCK, Some(signals))?;
        let result = (|| {
            let mut fds = [PollFd::new(fd, POLLIN)];
            loop {
                self.update(update)?;
                match ppoll(&mut fds, None, Some(mask)) {
                    Ok(_) if fds[0].revents & POLLNVAL != 0 => return Err(EBADF),
                    Ok(_) => return Ok(()),
                    Err(EINTR) => (),
                    Err(error) => return Err(error),
                }
            }
        })();
        let restored = sigprocmask(SIG_SETMASK, Some(mask));
        result.and(restored.map(|_| ()))
    }

    pub fn update(&self, update: &mut impl FnMut(bool) -> Result<(), u32>) -> Result<(), u32> {
        let events = EVENTS.swap(0, Ordering::Relaxed);
        if events != 0 {
            update(events & CONTINUE != 0)?;
        }
        Ok(())
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        let _ = sigaction(SIGWINCH, Some(self.resize));
        let _ = sigaction(SIGCONT, Some(self.resume));
    }
}

pub(super) struct Dimensions {
    fixed_rows: Option<usize>,
    fixed_columns: Option<usize>,
    pub height: usize,
    pub columns: usize,
}

impl Dimensions {
    pub fn new(fixed_rows: Option<usize>, fixed_columns: Option<usize>) -> Self {
        let mut size = Self {
            fixed_rows,
            fixed_columns,
            height: fixed_rows.unwrap_or(24).saturating_sub(1).max(1),
            columns: fixed_columns.unwrap_or(80),
        };
        size.update();
        size
    }

    pub fn update(&mut self) {
        if let Ok(size) = tcgetwinsize(1) {
            if self.fixed_rows.is_none() && size.ws_row != 0 {
                self.height = usize::from(size.ws_row.saturating_sub(1).max(1));
            }
            if self.fixed_columns.is_none() && size.ws_col != 0 {
                self.columns = usize::from(size.ws_col);
            }
        }
    }
}
