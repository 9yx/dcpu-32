//! Store trap source in the shell and defer evaluation out of signal handlers.
use core::{
    cell::RefCell,
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
};
use crate::io::{diagnostic, write_all};
use dcpu32_user::signal::{
    sigaction, signal_bit, signal_name, signal_number, SigAction, SigSet,
    SA_RESTART, SIGCHLD, SIGINT, SIGKILL, SIGQUIT, SIGRTMAX, SIGSTOP, SIGTERM, SIGTSTP, SIGTTIN, SIGTTOU,
};
use super::{interrupt_prompt, Flow, Shell, MAX_LINE};

struct Trap {
    length: Option<usize>,
    source: [u8; MAX_LINE],
}

impl Trap {
    const fn new() -> Self {
        Self { length: None, source: [0; MAX_LINE] }
    }

    fn action(&self) -> Option<&[u8]> {
        self.length.map(|length| &self.source[..length])
    }
}

struct Traps {
    actions: [Trap; SIGRTMAX as usize + 1],
    entry_ignored: SigSet,
    inherited: bool,
    interactive: bool,
}

impl Traps {
    fn clear_inherited(&mut self) {
        if self.inherited {
            for trap in &mut self.actions {
                if trap.length != Some(0) {
                    trap.length = None;
                }
            }
            self.inherited = false;
        }
    }
}

struct Storage(RefCell<Traps>);
// Evaluation is single-threaded. Signal handlers only touch PENDING.
unsafe impl Sync for Storage {}

static TABLE: Storage = Storage(RefCell::new(Traps {
    actions: [const { Trap::new() }; SIGRTMAX as usize + 1],
    entry_ignored: 0,
    inherited: false,
    interactive: false,
}));
static PENDING: AtomicU32 = AtomicU32::new(0);
static RUNNING_CHILD_TRAP: AtomicBool = AtomicBool::new(false);
pub(super) const INTERACTIVE_IGNORES: [i32; 2] = [SIGQUIT, SIGTERM];

pub(super) fn initialize(interactive: bool, prompt: bool) -> Result<(), u32> {
    let mut traps = TABLE.0.borrow_mut();
    for signal in 1..=SIGRTMAX {
        if sigaction(signal, None)?.is_ignored() {
            if !interactive {
                traps.entry_ignored |= signal_bit(signal).unwrap();
            }
            if !interactive || signal != SIGINT {
                traps.actions[signal as usize].length = Some(0);
            }
        }
    }
    if interactive {
        if !prompt {
            sigaction(SIGINT, Some(SigAction::handler(interrupt_without_prompt, 0, SA_RESTART)))?;
        }
        for signal in INTERACTIVE_IGNORES {
            sigaction(signal, Some(SigAction::IGNORE))?;
        }
        traps.interactive = true;
    }
    Ok(())
}

extern "C" fn interrupt_without_prompt(_: i32) {}

extern "C" fn caught(signal: i32) {
    // External commands run by a CHLD action can themselves finish children.
    // Coalesce those notifications into the CHLD action already running.
    if signal != SIGCHLD || !RUNNING_CHILD_TRAP.load(Ordering::Relaxed) {
        record(signal);
    }
}

pub(in crate::shell) fn record(signal: i32) {
    if let Some(bit) = signal_bit(signal) {
        PENDING.fetch_or(bit, Ordering::Relaxed);
    }
}

pub(in crate::shell) fn caught_mask() -> SigSet {
    let traps = TABLE.0.borrow();
    if traps.inherited {
        return 0;
    }
    let mask = (1..=SIGRTMAX).fold(0, |mask, signal| {
        if traps.actions[signal as usize].length.is_some_and(|length| length != 0) {
            mask | signal_bit(signal).unwrap()
        } else {
            mask
        }
    });
    if RUNNING_CHILD_TRAP.load(Ordering::Relaxed) {
        mask & !signal_bit(SIGCHLD).unwrap()
    } else {
        mask
    }
}

pub(in crate::shell) fn pending(mask: SigSet) -> Option<i32> {
    let pending = PENDING.load(Ordering::Relaxed) & mask;
    (pending != 0).then(|| pending.trailing_zeros() as i32 + 1)
}

pub(super) fn ignored(signal: i32) -> bool {
    TABLE.0.borrow().actions[signal as usize].length == Some(0)
}

pub(super) fn interactive_ignores() -> &'static [i32] {
    if TABLE.0.borrow().interactive { &INTERACTIVE_IGNORES } else { &[] }
}

pub(super) fn enter_child() -> Result<(), u32> {
    let mut traps = TABLE.0.borrow_mut();
    traps.clear_inherited();
    for signal in 1..=SIGRTMAX {
        let action = traps.actions[signal as usize].length;
        if action.is_some_and(|length| length != 0)
            || (action.is_none() && traps.interactive && INTERACTIVE_IGNORES.contains(&signal))
        {
            sigaction(signal, Some(SigAction::DEFAULT))?;
        }
    }
    traps.interactive = false;
    // Keep an inherited listing until this shell changes a trap.
    traps.inherited = true;
    PENDING.store(0, Ordering::Relaxed);
    RUNNING_CHILD_TRAP.store(false, Ordering::Relaxed);
    Ok(())
}

fn condition(name: &[u8]) -> Option<i32> {
    if name == b"EXIT" || (!name.is_empty() && name.iter().all(|&byte| byte == b'0')) {
        Some(0)
    } else {
        signal_number(name)
    }
}

fn print_trap(signal: i32, action: Option<&[u8]>) -> Result<(), u32> {
    let name = signal_name(signal).map_or(b"EXIT".as_slice(), |name| name.to_bytes());
    write_all(1, b"trap -- ")?;
    if let Some(action) = action {
        write_all(1, b"'")?;
        let mut parts = action.split(|&byte| byte == b'\'');
        write_all(1, parts.next().unwrap())?;
        for part in parts {
            write_all(1, b"'\\''")?;
            write_all(1, part)?;
        }
        write_all(1, b"'")?;
    } else {
        write_all(1, b"-")?;
    }
    write_all(1, b" ")?;
    write_all(1, name)?;
    write_all(1, b"\n")
}

fn report(result: Result<(), u32>) -> u8 {
    if result.is_ok() {
        0
    } else {
        diagnostic(b"trap", b"", b"cannot write trap list");
        1
    }
}

fn invalid(name: &[u8]) -> u8 {
    diagnostic(b"trap", name, b"invalid condition");
    2
}

impl Shell<'_> {
    pub(super) fn trap_builtin<'a>(&self, args: impl Iterator<Item = &'a [u8]>) -> u8 {
        let mut args = args.peekable();
        let print = args.next_if_eq(&b"-p".as_slice()).is_some();
        args.next_if_eq(&b"--".as_slice());
        let first = args.next();
        let mut traps = TABLE.0.borrow_mut();
        if first.is_none() {
            for (signal, trap) in traps.actions.iter().enumerate() {
                if matches!(signal as i32, SIGKILL | SIGSTOP) {
                    continue;
                }
                if print || trap.length.is_some() {
                    let status = report(print_trap(signal as i32, trap.action()));
                    if status != 0 { return status; }
                }
            }
            return 0;
        }
        let first = first.unwrap();
        if print {
            for name in core::iter::once(first).chain(args) {
                let Some(signal) = condition(name) else { return invalid(name) };
                let status = report(print_trap(signal, traps.actions[signal as usize].action()));
                if status != 0 { return status; }
            }
            return 0;
        }

        let numeric = !first.is_empty() && first.iter().all(u8::is_ascii_digit);
        let action = if numeric || first == b"-" { None } else { Some(first) };
        let start = if numeric { Some(first) } else { args.next() };
        let Some(start) = start else {
            diagnostic(b"trap", b"", b"expected a condition");
            return 2;
        };
        if action.is_some_and(|source| source.len() > MAX_LINE) {
            diagnostic(b"trap", b"", b"action exceeds shell limits");
            return 2;
        }
        let mut selected = [false; SIGRTMAX as usize + 1];
        for name in core::iter::once(start).chain(args) {
            let Some(signal) = condition(name) else { return invalid(name) };
            if matches!(signal, SIGKILL | SIGSTOP) && action.is_some() {
                return invalid(name);
            }
            selected[signal as usize] = true;
        }
        traps.clear_inherited();
        for (signal, enabled) in selected.into_iter().enumerate() {
            if !enabled || matches!(signal as i32, SIGKILL | SIGSTOP) {
                continue;
            }
            if let Some(bit) = signal_bit(signal as i32) {
                if traps.entry_ignored & bit != 0 {
                    continue;
                }
                let disposition = match action {
                    None if traps.interactive && INTERACTIVE_IGNORES.contains(&(signal as i32)) => SigAction::IGNORE,
                    None if traps.interactive && signal as i32 == SIGINT && !self.signal_prompt => {
                        SigAction::handler(interrupt_without_prompt, 0, SA_RESTART)
                    }
                    None => self.default_trap_action(signal as i32),
                    Some(b"") => SigAction::IGNORE,
                    Some(_) => SigAction::handler(caught, 0, 0),
                };
                if sigaction(signal as i32, Some(disposition)).is_err() {
                    diagnostic(b"trap", b"", b"cannot change signal action");
                    return 1;
                }
            }
            let trap = &mut traps.actions[signal];
            trap.length = action.map(<[u8]>::len);
            if let Some(action) = action {
                trap.source[..action.len()].copy_from_slice(action);
            }
        }
        0
    }

    fn default_trap_action(&self, signal: i32) -> SigAction {
        if self.signal_prompt && signal == SIGINT {
            SigAction::handler(interrupt_prompt, 0, 0)
        } else if self.terminal.is_some() {
            match signal {
                SIGTSTP => SigAction::handler(interrupt_prompt, 0, SA_RESTART),
                SIGTTIN | SIGTTOU => SigAction::IGNORE,
                _ => SigAction::DEFAULT,
            }
        } else {
            SigAction::DEFAULT
        }
    }

    pub(super) fn run_pending_traps(&mut self, interactive: bool) -> Flow {
        if self.running_trap || self.noexec {
            return Flow::Continue;
        }
        while let Some(signal) = pending(u32::MAX) {
            PENDING.fetch_and(!signal_bit(signal).unwrap(), Ordering::Relaxed);
            let flow = self.run_trap(signal as usize, interactive);
            if flow != Flow::Continue {
                return flow;
            }
        }
        Flow::Continue
    }

    pub(super) fn run_exit_trap(&mut self) {
        if !self.noexec {
            self.run_trap(0, self.interactive);
        }
    }

    #[inline(never)]
    fn run_trap(&mut self, signal: usize, interactive: bool) -> Flow {
        let mut source = [0; MAX_LINE];
        let length = {
            let traps = TABLE.0.borrow();
            if traps.inherited {
                return Flow::Continue;
            }
            let Some(action) = traps.actions[signal].action().filter(|action| !action.is_empty()) else {
                return Flow::Continue;
            };
            source[..action.len()].copy_from_slice(action);
            action.len()
        };
        let status = self.status;
        let status_tested = self.status_tested;
        let running = core::mem::replace(&mut self.running_trap, true);
        let child_trap = RUNNING_CHILD_TRAP.swap(signal as i32 == SIGCHLD, Ordering::Relaxed);
        let flow = self.eval(core::iter::once(&source[..length]), interactive, !interactive);
        RUNNING_CHILD_TRAP.store(child_trap, Ordering::Relaxed);
        self.running_trap = running;
        if flow != Flow::Exit {
            self.status = status;
            self.status_tested = status_tested;
        }
        flow
    }
}
