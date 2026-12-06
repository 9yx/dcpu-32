use dcpu32_user::{
    signal::{
        kill, raise, sigaction, signal_bit, sigpending, sigprocmask, sigwaitinfo, SigAction, SigSet,
        SA_NOCLDWAIT, SIGCHLD, SIGCONT, SIGHUP, SIGINT, SIGQUIT, SIGTERM, SIG_BLOCK, SIG_UNBLOCK,
    },
    spawn::{Attributes, POSIX_SPAWN_SETSIGMASK},
    waitpid, EINTR, WNOHANG,
};

pub(super) struct Signals {
    watched: SigSet,
    child: SigSet,
    attrs: Attributes,
    interrupt: Option<i32>,
}

impl Signals {
    pub fn install() -> Result<Self, u32> {
        let child = signal_bit(SIGCHLD).unwrap();
        let inherited_mask = sigprocmask(SIG_BLOCK, Some(child))?;
        let mut watched = 0;
        for signal in [SIGHUP, SIGINT, SIGQUIT, SIGTERM] {
            let bit = signal_bit(signal).unwrap();
            if inherited_mask & bit == 0 && !sigaction(signal, None)?.is_ignored() {
                watched |= bit;
            }
        }
        sigprocmask(SIG_BLOCK, Some(watched))?;
        let child_action = sigaction(SIGCHLD, None)?;
        if child_action.is_ignored() || child_action.flags & SA_NOCLDWAIT != 0 {
            sigaction(SIGCHLD, Some(SigAction::DEFAULT))?;
        }
        let attrs = Attributes {
            flags: POSIX_SPAWN_SETSIGMASK,
            signal_mask: inherited_mask,
            ..Attributes::default()
        };
        Ok(Self { watched, child, attrs, interrupt: None })
    }

    pub fn spawn_attributes(&self) -> &Attributes {
        &self.attrs
    }

    pub fn interrupted(&self) -> bool {
        self.interrupt.is_some()
    }

    fn poll_interrupt(&mut self) -> Result<(), u32> {
        if self.interrupt.is_none() && sigpending()? & self.watched != 0 {
            self.interrupt = Some(sigwaitinfo(self.watched)?.si_signo);
        }
        Ok(())
    }

    // Blocking SIGCHLD makes a child exit between waitpid and sigwaitinfo visible.
    pub fn wait(&mut self) -> Result<Option<(i32, bool)>, u32> {
        loop {
            self.poll_interrupt()?;
            if self.interrupted() { return Ok(None); }
            match waitpid(-1, WNOHANG) {
                Ok((pid, status)) if pid > 0 => return Ok(Some((pid, status == 0))),
                Ok(_) | Err(EINTR) => (),
                Err(error) => return Err(error),
            }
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
