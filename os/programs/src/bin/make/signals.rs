#[cfg(target_arch = "dcpu32")]
use core::sync::atomic::{AtomicI32, Ordering::Relaxed};

#[cfg(target_arch = "dcpu32")]
use dcpu32_user::{poll::{ppoll, PollFd}, signal::sigwaitinfo, WNOHANG};
use dcpu32_user::{
    signal::{
        kill, raise, sigaction, signal_bit, sigpending, sigprocmask, SigAction, SigSet,
        SA_NOCLDWAIT, SIGCHLD, SIGCONT, SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIG_BLOCK, SIG_UNBLOCK,
    },
    spawn::{Attributes, POSIX_SPAWN_SETSIGMASK},
    waitpid, EINTR,
};

const INTERRUPTS: [i32; 4] = [SIGHUP, SIGINT, SIGQUIT, SIGTERM];
#[cfg(target_arch = "dcpu32")]
static INTERRUPTED_IO: AtomicI32 = AtomicI32::new(0);

#[cfg(target_arch = "dcpu32")]
extern "C" fn interrupt_io(signal: i32) {
    INTERRUPTED_IO.store(signal, Relaxed);
}

pub(super) struct Signals {
    watched: SigSet,
    #[cfg(target_arch = "dcpu32")]
    child: SigSet,
    attrs: Attributes,
    interrupt: Option<i32>,
}

impl Signals {
    pub fn install() -> Result<Self, u32> {
        let child = signal_bit(SIGCHLD).unwrap();
        let inherited_mask = sigprocmask(SIG_BLOCK, Some(child))?;
        let mut watched = 0;
        for signal in INTERRUPTS {
            let bit = signal_bit(signal).unwrap();
            if inherited_mask & bit == 0 && !sigaction(signal, None)?.is_ignored() {
                watched |= bit;
            }
        }
        sigprocmask(SIG_BLOCK, Some(watched))?;
        #[cfg(target_arch = "dcpu32")]
        for signal in INTERRUPTS {
            if watched & signal_bit(signal).unwrap() != 0 {
                sigaction(signal, Some(SigAction::handler(interrupt_io, watched, 0)))?;
            }
        }
        let child_action = sigaction(SIGCHLD, None)?;
        if child_action.is_ignored() || child_action.flags & SA_NOCLDWAIT != 0 {
            sigaction(SIGCHLD, Some(SigAction::DEFAULT))?;
        }
        let attrs = Attributes {
            flags: POSIX_SPAWN_SETSIGMASK,
            signal_mask: inherited_mask,
            ..Attributes::default()
        };
        Ok(Self { watched, #[cfg(target_arch = "dcpu32")] child, attrs, interrupt: None })
    }

    pub fn spawn_attributes(&self) -> &Attributes {
        &self.attrs
    }

    pub fn interrupted(&self) -> bool {
        self.interrupt.is_some()
    }

    pub(super) fn poll_interrupt(&mut self) -> Result<(), u32> {
        if self.interrupt.is_none() {
            // The cooperative tablet checks blocked interrupts at command
            // boundaries. Re-raising in finish restores the default action.
            #[cfg(target_arch = "aarch64")]
            {
                let pending = sigpending()? & self.watched;
                self.interrupt = INTERRUPTS.into_iter().find(|&s| pending & signal_bit(s).unwrap() != 0);
            }
            #[cfg(target_arch = "dcpu32")]
            let handler_signal = INTERRUPTED_IO.swap(0, Relaxed);
            #[cfg(target_arch = "dcpu32")]
            if handler_signal != 0 {
                self.interrupt = Some(handler_signal);
            } else if sigpending()? & self.watched != 0 {
                self.interrupt = Some(sigwaitinfo(self.watched)?.si_signo);
            }
        }
        Ok(())
    }

    #[cfg(target_arch = "dcpu32")]
    pub fn wait_readable(&mut self, fds: &mut [PollFd]) -> Result<bool, u32> {
        loop {
            self.poll_interrupt()?;
            if self.interrupted() { return Ok(false); }
            // Unblock watched signals atomically with the pipe wait. A signal
            // that arrives after the check will run interrupt_io and wake ppoll.
            match ppoll(fds, None, Some(self.attrs.signal_mask | self.child)) {
                Ok(_) => return Ok(true),
                Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        }
    }

    // Blocking SIGCHLD makes a child exit between waitpid and sigwaitinfo visible.
    pub fn wait(&mut self) -> Result<Option<(i32, bool)>, u32> {
        loop {
            self.poll_interrupt()?;
            if self.interrupted() { return Ok(None); }
            #[cfg(target_arch = "dcpu32")]
            let options = WNOHANG;
            #[cfg(target_arch = "aarch64")]
            let options = 0;
            match waitpid(-1, options) {
                Ok((pid, status)) if pid > 0 => return Ok(Some((pid, status == 0))),
                Ok(_) | Err(EINTR) => (),
                Err(error) => return Err(error),
            }
            #[cfg(target_arch = "dcpu32")]
            match sigwaitinfo(self.watched | self.child) {
                Ok(info) if info.si_signo != SIGCHLD => self.interrupt = Some(info.si_signo),
                Ok(_) | Err(EINTR) => (),
                Err(error) => return Err(error),
            }
        }
    }

    pub fn forward(&self, pid: i32) {
        if let Some(signal) = self.interrupt {
            if kill(pid, signal).is_ok() {
                // A stopped child cannot act on a pending termination signal.
                let _ = kill(pid, SIGCONT);
            }
        }
    }

    pub fn finish(mut self, status: i32, reported: bool) -> i32 {
        if self.poll_interrupt().is_err() { return 2; }
        let Some(signal) = self.interrupt else { return status; };
        if !reported && sigaction(signal, Some(SigAction::DEFAULT)).is_ok()
            && sigprocmask(SIG_UNBLOCK, signal_bit(signal)).is_ok()
        {
            let _ = raise(signal);
        }
        2
    }
}
