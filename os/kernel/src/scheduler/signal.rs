//! Signal dispositions and delivery at the boundary of user execution.
use super::{process::listed, Context, Kernel, State, Task, WaitTarget, A, B, C, EAGAIN, EINVAL, EPERM, ESRCH, SP};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::signal::*;
use dcpu32_os_abi::TIMER_MAX;

const LINK: usize = 14;
const STACK_ALIGNMENT: u32 = 16;
const ARGUMENT_HOME_BYTES: u32 = 16;
const SIGNAL_FRAME_BYTES: u32 = ARGUMENT_HOME_BYTES + SIGINFO_BYTES + UCONTEXT_BYTES;
const SIGNAL_STACK_BYTES: u32 = (SIGNAL_FRAME_BYTES + STACK_ALIGNMENT - 1) & !(STACK_ALIGNMENT - 1);
const NESTING: usize = 8;
pub(super) const EINTR: u32 = 4;
const ENOMEM: u32 = 12;
const KILL_BIT: u32 = 1 << (SIGKILL - 1);
const CONT_BIT: u32 = 1 << (SIGCONT - 1);
const CHILD_BIT: u32 = 1 << (SIGCHLD - 1);
const WINCH_BIT: u32 = 1 << (SIGWINCH - 1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignalWait {
    Suspend(u32),
    Accept { set: u32, info: bool },
}

impl SignalWait {
    pub(super) fn ready(self, signals: &Signals) -> bool {
        signals.deliverable() != 0
            || matches!(self, Self::Accept { set, .. } if signals.pending() & set != 0)
    }
}
const JOB_STOPS: [i32; 3] = [SIGTSTP, SIGTTIN, SIGTTOU];
const JOB_STOP_BITS: u32 = (1 << (SIGTSTP - 1)) | (1 << (SIGTTIN - 1)) | (1 << (SIGTTOU - 1));

#[derive(Clone, Copy)]
pub(super) enum InterruptedCall {
    None,
    Wait,
    Deferred { restart: bool },
    Retried,
}

#[derive(Clone, Copy)]
pub(super) struct UserIds {
    pub(super) real: u32,
    pub(super) effective: u32,
    pub(super) saved: u32,
}

impl UserIds {
    pub(super) const ROOT: Self = Self { real: 0, effective: 0, saved: 0 };

    fn can_signal(self, target: Self) -> bool {
        [target.real, target.saved].contains(&self.real)
            || [target.real, target.saved].contains(&self.effective)
    }
}

#[derive(Clone, Copy)]
pub(super) struct SignalOrigin {
    pub(super) code: i32,
    pub(super) pid: u32,
    pub(super) uid: u32,
    // Child status, or the raw application value for queued events.
    pub(super) status: i32,
}

impl SignalOrigin {
    pub(super) const KERNEL: Self = Self { code: SI_KERNEL, pid: 0, uid: 0, status: 0 };

    fn sender(task: &Task) -> Self {
        Self { code: SI_USER, pid: task.process_id, uid: task.user_ids.real, status: 0 }
    }

    fn frame(
        self, number: u32, address: u32, saved: &Saved, alt_stack: [u32; 3],
    ) -> [u8; SIGNAL_FRAME_BYTES as usize] {
        let (status, value) = if matches!(self.code, SI_QUEUE | SI_TIMER | SI_MESGQ | SI_ASYNCIO) { (0, self.status) } else { (self.status, 0) };
        let pid = if self.code == SI_TIMER { 0 } else { self.pid };
        let info = if number == SIGSYS as u32 {
            [number, SYS_SECCOMP as u32, self.status as u32, self.pid, self.uid, address, 0, 0]
        } else {
            [number, self.code as u32, 0, pid, self.uid, address, status as u32, value as u32]
        };
        let words = info.into_iter().chain([0, saved.mask]).chain(alt_stack)
            .chain(saved.context.regs).chain([saved.context.pc]);
        let mut bytes = [0; SIGNAL_FRAME_BYTES as usize];
        for (out, word) in bytes[ARGUMENT_HOME_BYTES as usize..].chunks_exact_mut(4).zip(words) {
            out.copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }
}

#[derive(Clone, Copy)]
struct QueuedSignal {
    sender_endpoint: u32,
    bit: u32,
    origin: SignalOrigin,
}

#[derive(Clone, Copy)]
struct SignalQueue {
    entries: [QueuedSignal; SIGQUEUE_MAX + TIMER_MAX],
    len: usize,
    mask: u32,
    reserved: usize,
    aio_reserved: usize,
}

impl SignalQueue {
    const EMPTY: Self = Self {
        entries: [QueuedSignal { sender_endpoint: 0, bit: 0, origin: SignalOrigin::KERNEL }; SIGQUEUE_MAX + TIMER_MAX],
        len: 0,
        mask: 0,
        reserved: 0,
        aio_reserved: 0,
    };

    fn push(&mut self, bit: u32, origin: SignalOrigin, sender_endpoint: u32) {
        self.entries[self.len] = QueuedSignal { bit, origin, sender_endpoint };
        self.len += 1;
        self.mask |= bit;
    }

    fn pop(&mut self, bit: u32) -> SignalOrigin {
        let index = self.entries[..self.len].iter().position(|event| event.bit == bit)
            .expect("pending queued signal");
        let event = self.entries[index];
        self.entries.copy_within(index + 1..self.len, index);
        self.len -= 1;
        if !self.entries[..self.len].iter().any(|entry| entry.bit == bit) {
            self.mask &= !bit;
        }
        event.origin
    }

    fn discard(&mut self, mask: u32) {
        if self.mask & mask == 0 {
            return;
        }
        self.retain(|event| event.bit & mask == 0);
    }

    fn retain(&mut self, mut keep: impl FnMut(QueuedSignal) -> bool) {
        let mut kept = 0;
        let mut mask = 0;
        for index in 0..self.len {
            let event = self.entries[index];
            if keep(event) {
                self.entries[kept] = event;
                kept += 1;
                mask |= event.bit;
            }
        }
        self.len = kept;
        self.mask = mask;
    }

    fn from_sender(&self, pid: u32) -> usize {
        self.entries[..self.len].iter()
            .filter(|event| event.origin.code == SI_QUEUE && event.sender_endpoint == pid).count()
    }

    fn userspace_slots(&self) -> usize {
        self.reserved + self.aio_reserved
            + self.entries[..self.len].iter().filter(|event| event.origin.code != SI_TIMER).count()
    }
}

pub enum FaultKind {
    Illegal,
    Privileged,
    Misaligned,
    Unmapped,
    Protection,
    BusAccess,
    Other,
}

pub struct UserFault {
    pub kind: FaultKind,
    pub address: u32,
}

impl FaultKind {
    fn signal(self) -> (i32, i32) {
        match self {
            Self::Illegal => (SIGILL, ILL_ILLOPC),
            Self::Privileged => (SIGILL, ILL_PRVOPC),
            Self::Misaligned => (SIGBUS, BUS_ADRALN),
            Self::Unmapped => (SIGSEGV, SEGV_MAPERR),
            Self::Protection => (SIGSEGV, SEGV_ACCERR),
            Self::BusAccess => (SIGBUS, BUS_ADRERR),
            Self::Other => (SIGSEGV, SI_KERNEL),
        }
    }
}

#[derive(Clone, Copy)]
struct Action {
    handler: u32,
    mask: u32,
    flags: u32,
    trampoline: u32,
}

impl Action {
    const DEFAULT: Self = Self { handler: SIG_DFL, mask: 0, flags: 0, trampoline: 0 };
}

#[derive(Clone, Copy)]
struct Saved {
    context: Context,
    mask: u32,
}

#[derive(Clone, Copy)]
struct AltStack {
    base: u32,
    end: u32,
}

impl AltStack {
    const DISABLED: Self = Self { base: 0, end: 0 };

    fn info(self, active: bool) -> [u32; 3] {
        let flags = if self.end == 0 { SS_DISABLE } else if active { SS_ONSTACK } else { 0 };
        [self.base, self.end - self.base, flags as u32]
    }
}

impl Saved {
    const EMPTY: Self = Self { context: Context::EMPTY, mask: 0 };
}

#[derive(Clone, Copy)]
pub(super) struct Signals {
    actions: [Action; SIGSYS as usize],
    frames: [Saved; NESTING],
    depth: usize,
    mask: u32,
    pending: u32,
    origins: [SignalOrigin; SIGNALS],
    process_pending: u32,
    process_origins: [SignalOrigin; SIGNALS],
    queued: SignalQueue,
    exchange_mask: Option<u32>,
    alt_stack: AltStack,
    // The depth at which the current signal stack became active, or zero.
    alt_depth: usize,
}

impl Signals {
    pub(super) const EMPTY: Self = Self {
        actions: [Action::DEFAULT; SIGSYS as usize], frames: [Saved::EMPTY; NESTING],
        depth: 0, mask: 0, pending: 0, origins: [SignalOrigin::KERNEL; SIGNALS], exchange_mask: None,
        process_pending: 0, process_origins: [SignalOrigin::KERNEL; SIGNALS],
        queued: SignalQueue::EMPTY,
        alt_stack: AltStack::DISABLED, alt_depth: 0,
    };

    pub(super) fn new_thread(&self) -> Self {
        Self { actions: self.actions, mask: self.mask, ..Self::EMPTY }
    }

    pub(super) fn forked(mut self, root: u32) -> Self {
        // A child created in a handler returns through its own copied stack.
        for frame in &mut self.frames[..self.depth] {
            frame.context.root = root;
        }
        self.pending = 0;
        self.process_pending = 0;
        self.queued.len = 0;
        self.queued.mask = 0;
        self.queued.reserved = 0;
        self.queued.aio_reserved = 0;
        self.exchange_mask = None;
        self
    }

    pub(super) fn inherit_exec_thread(&mut self, caller: &Self) {
        // Process notifications and reservations still belong to the leader.
        self.mask = caller.mask;
        self.pending = caller.pending;
        self.origins = caller.origins;
        self.exchange_mask = None;
    }

    pub(super) fn exec(&mut self) {
        self.queued.aio_reserved = 0;
        for action in &mut self.actions {
            if action.handler != SIG_IGN {
                *action = Action::DEFAULT;
            } else {
                action.flags &= !SA_ONSTACK;
            }
        }
        self.depth = 0;
        self.alt_depth = 0;
        self.alt_stack = AltStack::DISABLED;
        self.discard_unblocked_defaults();
    }

    fn action(&mut self, number: i32, [handler, mask, flags, trampoline]: [u32; 4]) -> Result<[u32; 4], u32> {
        if number != SIGSYS { signal_bit(number).ok_or(EINVAL)?; }
        let slot = &self.actions[number as usize - 1];
        let previous = [slot.handler, slot.mask, slot.flags, 0];
        if handler == SIG_QUERY {
            return Ok(previous);
        }
        let mut supported = SA_NODEFER | SA_RESETHAND | SA_RESTART | SA_SIGINFO | SA_ONSTACK;
        if number == SIGCHLD {
            supported |= SA_NOCLDSTOP | SA_NOCLDWAIT;
        }
        if matches!(number, SIGKILL | SIGSTOP) || flags & !supported != 0 {
            return Err(EINVAL);
        }
        if handler > SIG_IGN && (handler & 3 != 0 || trampoline == 0 || trampoline & 3 != 0) {
            return Err(EINVAL);
        }
        self.install_action(number, Action { handler, mask: mask & BLOCKABLE_SIGNALS, flags, trampoline });
        Ok(previous)
    }

    fn install_action(&mut self, number: i32, action: Action) {
        self.actions[number as usize - 1] = action;
        if action.handler == SIG_IGN || (matches!(number, SIGCONT | SIGCHLD | SIGWINCH) && action.handler == SIG_DFL) {
            self.discard_pending(signal_bit(number).unwrap_or(0));
        }
    }

    fn set_mask(&mut self, how: u32, mask: u32, update: u32) -> Result<u32, u32> {
        let previous = self.mask;
        if update != 0 {
            let updated = match how {
                SIG_BLOCK => previous | mask,
                SIG_UNBLOCK => previous & !mask,
                SIG_SETMASK => mask,
                _ => return Err(EINVAL),
            };
            self.replace_mask(updated);
        }
        Ok(previous)
    }

    fn replace_mask(&mut self, mask: u32) {
        self.mask = mask & BLOCKABLE_SIGNALS;
        self.discard_unblocked_defaults();
    }

    pub(super) fn kill_pending(&self) -> bool { self.pending() & KILL_BIT != 0 }

    fn accepts(&self, number: i32, bit: u32) -> bool {
        let handler = self.actions[number as usize - 1].handler;
        handler != SIG_IGN
            && (handler != SIG_DFL || bit & (CONT_BIT | CHILD_BIT | WINCH_BIT) == 0 || self.mask & bit != 0)
    }

    fn raise(&mut self, number: i32, origin: SignalOrigin) -> Result<(), u32> {
        self.raise_scoped(number, origin, false)
    }

    fn raise_scoped(&mut self, number: i32, origin: SignalOrigin, process: bool) -> Result<(), u32> {
        let bit = signal_bit(number).ok_or(EINVAL)?;
        if self.queued.mask & bit != 0 || !self.accepts(number, bit) {
            return Ok(());
        }
        let (pending, origins) = if process {
            (&mut self.process_pending, &mut self.process_origins)
        } else {
            (&mut self.pending, &mut self.origins)
        };
        if *pending & bit == 0 {
            origins[number as usize - 1] = origin;
            *pending |= bit;
        }
        Ok(())
    }

    pub(super) fn process_masks(&self) -> [u32; 4] {
        let mut ignored = 0;
        let mut caught = 0;
        for (index, action) in self.actions[..SIGNALS].iter().enumerate() {
            if action.handler == SIG_IGN { ignored |= 1 << index; }
            if action.handler > SIG_IGN { caught |= 1 << index; }
        }
        [self.pending(), self.mask, ignored, caught]
    }

    fn pending(&self) -> u32 {
        self.pending | self.process_pending | self.queued.mask
    }

    fn take_pending(&mut self, index: usize) -> SignalOrigin {
        let bit = 1 << index;
        if self.pending & bit != 0 {
            self.pending &= !bit;
            self.origins[index]
        } else if self.process_pending & bit != 0 {
            self.process_pending &= !bit;
            self.process_origins[index]
        } else {
            self.queued.pop(bit)
        }
    }

    fn discard_pending(&mut self, bits: u32) {
        self.pending &= !bits;
        self.process_pending &= !bits;
        self.queued.discard(bits);
    }

    pub(super) fn has_timer(&self, id: u32) -> bool {
        self.queued.entries[..self.queued.len].iter()
            .any(|event| event.origin.code == SI_TIMER && event.origin.pid == id)
    }

    pub(super) fn discard_timer(&mut self, id: u32) {
        self.queued.retain(|event| event.origin.code != SI_TIMER || event.origin.pid != id);
    }

    fn child_action(&self) -> Action {
        self.actions[SIGCHLD as usize - 1]
    }

    pub(super) fn child_notification(&mut self, job_change: bool, origin: SignalOrigin) {
        let action = self.child_action();
        if !job_change || action.flags & SA_NOCLDSTOP == 0 {
            self.raise_scoped(SIGCHLD, origin, true).expect("valid child signal");
        }
    }

    pub(super) fn discards_child_exit(&self) -> bool {
        let action = self.child_action();
        action.handler == SIG_IGN || action.flags & SA_NOCLDWAIT != 0
    }

    pub(super) fn blocked_child_signal(&self) -> bool {
        self.process_pending & self.mask & CHILD_BIT != 0
    }

    pub(super) fn clear_child_signal(&mut self) {
        let code = self.process_origins[SIGCHLD as usize - 1].code;
        if (CLD_EXITED as i32..=CLD_CONTINUED as i32).contains(&code) {
            self.process_pending &= !CHILD_BIT;
        }
    }

    fn discard_unblocked_defaults(&mut self) {
        if self.mask & CONT_BIT == 0 && self.actions[SIGCONT as usize - 1].handler == SIG_DFL {
            self.discard_pending(CONT_BIT);
        }
        if self.mask & CHILD_BIT == 0 && self.child_action().handler == SIG_DFL {
            self.discard_pending(CHILD_BIT);
        }
        if self.mask & WINCH_BIT == 0 && self.actions[SIGWINCH as usize - 1].handler == SIG_DFL {
            self.discard_pending(WINCH_BIT);
        }
    }

    fn restore(&mut self) -> Result<Context, u32> {
        let depth = self.depth.checked_sub(1).ok_or(EINVAL)?;
        let saved = self.frames[depth];
        self.jump_to(depth, Some(saved.mask))?;
        Ok(saved.context)
    }

    pub(super) fn jump_state(&self) -> [u32; 4] {
        [self.depth as u32, self.mask, 0, 0]
    }

    pub(super) fn jump_to(&mut self, depth: usize, mask: Option<u32>) -> Result<(), u32> {
        if depth > self.depth {
            return Err(EINVAL);
        }
        self.depth = depth;
        if self.alt_depth > depth {
            self.alt_depth = 0;
        }
        if let Some(mask) = mask {
            self.replace_mask(mask);
        }
        Ok(())
    }

    fn on_alt_stack(&self, sp: u32) -> bool {
        self.alt_depth != 0 || (self.alt_stack.base..self.alt_stack.end).contains(&sp)
    }

    fn alternate_stack(
        &mut self, sp: u32, operation: u32, [base, size, flags, _]: [u32; 4],
    ) -> Result<[u32; 4], u32> {
        let active = self.on_alt_stack(sp);
        let [old_base, old_size, old_flags] = self.alt_stack.info(active);
        let previous = [old_base, old_size, old_flags, 0];
        match operation {
            0 => return Ok(previous),
            1 => (),
            _ => return Err(EINVAL),
        }
        if !matches!(flags as i32, 0 | SS_DISABLE) {
            return Err(EINVAL);
        }
        if active {
            return Err(EPERM);
        }
        self.alt_stack = if flags == SS_DISABLE as u32 {
            AltStack::DISABLED
        } else {
            if size < MINSIGSTKSZ {
                return Err(ENOMEM);
            }
            let end = base.checked_add(size).filter(|_| base != 0).ok_or(EINVAL)?;
            AltStack { base, end }
        };
        Ok(previous)
    }

    pub(super) fn blocks_or_ignores(&self, signal: i32) -> bool {
        self.mask & (1 << (signal - 1)) != 0 || self.actions[signal as usize - 1].handler == SIG_IGN
    }

    pub(super) fn needs_user_entry(&self) -> bool {
        self.exchange_mask.is_some() || self.deliverable() != 0
    }

    pub(super) fn deliverable(&self) -> u32 {
        self.pending() & !self.mask
    }

    fn deliver(
        &mut self, user: &mut Context, interrupted: InterruptedCall, saved_mask: Option<u32>,
        write: &mut impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) -> Result<Option<(SignalOrigin, Option<i32>)>, u32> {
        let ready = self.deliverable();
        if ready == 0 {
            return Ok(None);
        }
        let index = if ready & KILL_BIT != 0 {
            (SIGKILL - 1) as usize
        } else {
            ready.trailing_zeros() as usize
        };
        let origin = self.take_pending(index);
        let action = self.actions[index];
        if action.handler == SIG_DFL {
            return Err(index as u32 + 1);
        }
        let restart = action.flags & SA_RESTART != 0;
        match interrupted {
            InterruptedCall::None => (),
            InterruptedCall::Wait if restart => {
                // The trap saved the PC immediately after the four-byte syscall.
                user.pc = user.pc.wrapping_sub(4);
            }
            InterruptedCall::Deferred { restart: true } | InterruptedCall::Retried if restart => (),
            InterruptedCall::Retried => {
                user.pc = user.pc.wrapping_add(4);
                user.complete(u32::MAX, 0, [EINTR, 0, 0, 0]);
            }
            _ => user.complete(u32::MAX, 0, [EINTR, 0, 0, 0]),
        }
        self.enter_handler(user, index, origin, 0, saved_mask, write).map(|reset| Some((origin, reset)))
    }

    fn deliver_fault(
        &mut self, user: &mut Context, fault: UserFault,
        write: &mut impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) -> Result<Option<i32>, u32> {
        let (number, code) = fault.kind.signal();
        let index = (number - 1) as usize;
        if self.mask & (1 << index) != 0 || self.actions[index].handler <= SIG_IGN {
            return Err(number as u32);
        }
        let origin = SignalOrigin { code, ..SignalOrigin::KERNEL };
        self.enter_handler(user, index, origin, fault.address, None, write)
    }

    fn enter_handler(
        &mut self, user: &mut Context, index: usize, origin: SignalOrigin, fault_address: u32,
        saved_mask: Option<u32>, write: &mut impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) -> Result<Option<i32>, u32> {
        let action = self.actions[index];
        let extended = action.flags & SA_SIGINFO != 0;
        let sp = user.regs[SP];
        let active = self.on_alt_stack(sp);
        let switch = !active && self.alt_stack.end != 0 && action.flags & SA_ONSTACK != 0;
        let top = if switch { self.alt_stack.end } else { sp };
        let using_alt = active || switch;
        let reserve = if extended { SIGNAL_STACK_BYTES } else { ARGUMENT_HOME_BYTES };
        let stack = (top & !(STACK_ALIGNMENT - 1))
            .checked_sub(reserve).ok_or(SIGSEGV as u32)?;
        if using_alt && (stack < self.alt_stack.base || top > self.alt_stack.end) {
            return Err(SIGSEGV as u32);
        }
        let frame = self.frames.get_mut(self.depth).ok_or(SIGSEGV as u32)?;
        *frame = Saved { context: *user, mask: saved_mask.unwrap_or(self.mask) };
        if extended {
            let address = stack + ARGUMENT_HOME_BYTES;
            let bytes = origin.frame(index as u32 + 1, fault_address, frame, self.alt_stack.info(active));
            write(user.root, stack, &bytes).map_err(|_| SIGSEGV as u32)?;
            user.regs[B] = address;
            user.regs[C] = address + SIGINFO_BYTES;
        } else if using_alt {
            write(user.root, stack, &[0; ARGUMENT_HOME_BYTES as usize]).map_err(|_| SIGSEGV as u32)?;
        }
        self.depth += 1;
        if using_alt && self.alt_depth == 0 {
            self.alt_depth = self.depth;
        }
        self.mask |= action.mask;
        if action.flags & SA_NODEFER == 0 {
            self.mask |= signal_bit(index as i32 + 1).unwrap_or(0);
        }
        let number = index as i32 + 1;
        let reset = action.flags & SA_RESETHAND != 0 && !matches!(number, SIGILL | SIGTRAP);
        if reset {
            self.install_action(number, Action::DEFAULT);
        }
        user.pc = action.handler;
        user.regs[SP] = stack;
        user.regs[A] = index as u32 + 1;
        user.regs[LINK] = action.trampoline;
        Ok(reset.then_some(number))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joined_traps_follow_selection_even_when_a_peer_stops() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0x4000,0x9000], [3,0x5000,0x9000], [4,0x6000,0x9000]], 0);
        k.current = 2;
        let [_, (a, first), (b, second)] = k.ordinary_batch::<3>().unwrap();
        let pending = [(a, first.root), (b, second.root)];
        for slot in [3, 4] {
            k.current = slot;
            k.signal_call(SIGACTION, SIGUSR1 as u32, [0x2000, 0, 0, 0x3000]);
            k.queue_signal(slot, SIGUSR1).unwrap();
        }
        k.tasks[3].stopped = true;
        k.current = 2;
        k.select_for_dispatch(true, &pending, super::super::no_user_write);
        assert_eq!(k.selected_pid(), b);
        assert_eq!(k.tasks[4].frame.pc, second.pc);
        assert_ne!(k.tasks[4].signals.pending(), 0);
        k.tasks[3].stopped = false;
        k.current = 2;
        k.select_for_dispatch(true, &pending[..1], super::super::no_user_write);
        assert_eq!(k.selected_pid(), a);
        assert_eq!(k.tasks[3].frame.pc, first.pc);
        assert_ne!(k.tasks[3].signals.pending(), 0);
        k.select_for_dispatch(true, &pending[..1], super::super::no_user_write);
        assert_eq!(k.tasks[4].frame.pc, 0x2000);
    }

    #[test]
    fn queued_peer_trap_precedes_signal_delivery() {
        let mut k = Kernel::new();
        k.start(&[[0, 0, 0], [1, 0, 0], [2, 0x4000, 0x9000], [3, 0x5000, 0x9000]], 0);
        k.current = 3;
        k.signal_call(SIGACTION, SIGUSR1 as u32, [0x2000, 0, 0, 0x3000]);
        k.current = 2;
        let (pid, peer) = k.ordinary_peer().unwrap();
        k.queue_signal(3, SIGUSR1).unwrap();
        k.interrupt_trap(k.tasks[2].frame);
        assert_eq!(k.selected_pid(), pid);
        // The peer has already executed an SVC. Its saved reply must be
        // installed before the pending handler captures the return PC.
        let selected = k.select_for_dispatch(false, &[(pid, 3)], super::super::no_user_write);
        assert_eq!(selected, &raw mut k.tasks[3].frame);
        assert_eq!(k.tasks[3].frame.pc, peer.pc);
        assert_ne!(k.tasks[3].signals.pending(), 0);
        let mut returned = peer;
        returned.pc += 4;
        returned.complete(dcpu32_os_abi::process::SCHED_YIELD, 0, [0; 4]);
        k.trap(returned, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!());
        k.current = 2;
        let handler = k.select_for_dispatch(true, &[], super::super::no_user_write);
        assert_eq!(handler, &raw mut k.tasks[3].frame);
        assert_eq!(k.tasks[3].frame.pc, 0x2000);
        k.signal_call(SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[3].frame.pc, peer.pc + 4);
    }

    #[test]
    fn queued_peer_sleep_observes_signal_already_waiting_at_trap() {
        let mut k = Kernel::new();
        k.start(&[[0, 0, 0], [1, 0, 0], [2, 0x4000, 0x9000], [3, 0x5000, 0x9000]], 0);
        k.current = 3;
        k.signal_call(SIGACTION, SIGUSR1 as u32, [0x2000, 0, 0, 0x3000]);
        k.queue_signal(3, SIGUSR1).unwrap();
        let pid = k.selected_pid();
        k.select_for_dispatch(false, &[(pid, 3)], super::super::no_user_write);
        let mut returned = k.tasks[3].frame;
        returned.pc += 4;
        returned.complete(dcpu32_os_abi::CLOCK_SLEEP_US, 0, [100, 0, 0, 0]);
        k.trap(returned, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!());
        assert_eq!(k.tasks[3].state, State::Ready);
        assert!(!k.sleeping());
        k.current = 3;
        // An old generation in this slot may not defer a new signal.
        let stale = pid + dcpu32_os_abi::MAX_TASKS as u32;
        k.select_for_dispatch(false, &[(stale, 3), (pid, 2)], super::super::no_user_write);
        assert_eq!(k.tasks[3].frame.pc, 0x2000);
        k.signal_call(SIGRETURN, 0, [0; 4]);
        assert_eq!(k.tasks[3].frame.pc, 0x5004);
        assert_eq!(k.tasks[3].frame.payload(), [EINTR, 100, 0, 0]);
    }

    #[test]
    fn signal_action_and_one_shot_reset_follow_the_process() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0, 0x9000], [0x3000, 0, 0x9000], [0x2000, 0, 0x9000]], 0);
        kernel.tasks[2].process_id = kernel.tasks[0].pid;
        let signal = SIGUSR1 as u32;
        let index = signal as usize - 1;
        let mask = signal_bit(SIGUSR2).unwrap();
        kernel.tasks[0].signals.replace_mask(mask);
        kernel.current = 0;
        kernel.signal_call(SIGACTION, signal, [0x2000, mask, SA_RESETHAND, 0x3000]);
        assert_eq!(kernel.tasks[1].signals.actions[index].handler, SIG_DFL);
        assert_eq!(kernel.tasks[2].signals.actions[index].handler, 0x2000);
        kernel.current = 2;
        kernel.tasks[2].signals.raise(SIGUSR1, SignalOrigin::KERNEL).unwrap();
        assert!(kernel.deliver_user_signal(&mut super::super::no_user_write));
        assert_eq!((kernel.tasks[2].frame.pc, kernel.tasks[2].frame.regs[LINK]), (0x2000, 0x3000));
        assert_eq!(kernel.tasks[0].signals.actions[index].handler, SIG_DFL);
        assert_eq!(kernel.tasks[0].signals.mask, mask);
        kernel.tasks[0].signals.raise(SIGUSR1, SignalOrigin::KERNEL).unwrap();
        kernel.signal_call(SIGACTION, signal, [SIG_QUERY, 0, 0, 0]);
        assert_ne!(kernel.tasks[0].signals.pending(), 0);
        kernel.signal_call(SIGACTION, signal, [SIG_IGN, 0, 0, 0]);
        assert_eq!(kernel.tasks[0].signals.pending(), 0);
    }

    #[test]
    fn a_worker_can_claim_process_signals_sent_while_all_threads_blocked_them() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0, 0x9000], [0x3000, 0, 0x9000], [0x2000, 0, 0x9000]], 0);
        let (leader, worker) = (0, 2);
        let process = kernel.tasks[leader].pid;
        kernel.tasks[worker].process_id = process;
        let ordinary = signal_bit(SIGUSR1).unwrap();
        let private = signal_bit(SIGUSR2).unwrap();
        let queued = signal_bit(SIGRTMIN).unwrap();
        let all = ordinary | private | queued;
        for slot in [leader, worker] {
            kernel.current = slot;
            kernel.signal_call(SIGMASK, SIG_BLOCK, [all, 1, 0, 0]);
        }
        kernel.current = leader;
        kernel.kill(process as i32, SIGUSR1, false);
        kernel.signal_thread(process, SIGUSR2).unwrap();
        kernel.send_queued_signal(process, SIGRTMIN, 41).unwrap();
        kernel.send_queued_signal(process, SIGRTMIN, 42).unwrap();
        assert_eq!(kernel.tasks[leader].signals.pending(), all);
        assert_eq!(kernel.tasks[worker].signals.pending(), 0);

        kernel.current = worker;
        kernel.signal_call(SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[worker].frame.payload()[0], ordinary | queued);
        for value in [41, 42] {
            kernel.wait_for_pending_signal(worker, queued, true, Ok(Some(0)));
            assert_eq!(kernel.tasks[worker].frame.payload()[..3], [SIGRTMIN as u32, SI_QUEUE as u32, process]);
            assert_eq!(kernel.tasks[worker].frame.regs[A], value);
        }
        kernel.wait_for_pending_signal(worker, private, false, Ok(Some(0)));
        assert_eq!(kernel.tasks[worker].frame.payload()[0], EAGAIN);
        kernel.signal_call(SIGMASK, SIG_UNBLOCK, [ordinary, 1, 0, 0]);
        assert_eq!(kernel.tasks[worker].signals.deliverable(), ordinary);
        assert_eq!(kernel.tasks[leader].signals.pending(), private);
    }

    #[test]
    fn queue_limit_follows_the_sending_process_across_tasks_and_receivers() {
        let mut kernel = Kernel::new();
        kernel.start(&[
            [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0], [0x5000, 0, 0], [0x2000, 0, 0],
        ], Default::default());
        let sibling = 4;
        let process = kernel.tasks[0].pid;
        kernel.tasks[sibling].process_id = process;
        let bit = signal_bit(SIGRTMIN).unwrap();
        for value in 0..SIGQUEUE_MAX {
            kernel.current = if value % 2 == 0 { sibling } else { 0 };
            let pid = 3 + (value & 1) as u32;
            assert_eq!(kernel.send_queued_signal(pid, SIGRTMIN, value as u32), Ok(()));
        }
        for slot in [0, sibling] {
            kernel.current = slot;
            assert_eq!(kernel.send_queued_signal(1, SIGRTMIN, 0), Err(EAGAIN));
        }
        let origin = kernel.tasks[2].accept_pending_signal(bit, true).unwrap();
        assert_eq!((origin.code, origin.pid, origin.status), (SI_QUEUE, process, 0));
        assert_eq!(kernel.send_queued_signal(1, SIGRTMIN, 0), Ok(()));
        kernel.kill(3, SIGUSR1, false);
        let origin = kernel.tasks[2].accept_pending_signal(signal_bit(SIGUSR1).unwrap(), true).unwrap();
        assert_eq!((origin.code, origin.pid), (SI_USER, process));
        kernel.current = 0;
        kernel.tasks[0].user_ids.real = 1001;
        kernel.tasks[0].user_ids.effective = 1001;
        assert_eq!(kernel.send_queued_signal(3, 0, 0), Err(EPERM));
    }

    #[test]
    fn thread_signal_checks_generation_and_process_and_targets_one_queue() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0, 0], [0x3000, 0, 0], [0x2000, 0, 0], [0x4000, 0, 0]], 0);
        kernel.tasks[2].process_id = 1;
        assert_eq!(kernel.signal_thread(4, 0), Err(ESRCH));
        assert_eq!(kernel.signal_thread(3 + dcpu32_os_abi::MAX_TASKS as u32, 0), Err(ESRCH));
        assert_eq!(kernel.signal_thread(3, -1), Err(EINVAL));
        assert_eq!(kernel.signal_thread(3, 0), Ok(()));
        assert_eq!(kernel.tasks[2].signals.pending(), 0);
        kernel.signal_thread(3, SIGUSR1).unwrap();
        assert_eq!(kernel.tasks[0].signals.pending(), 0);
        assert_eq!(kernel.tasks[2].signals.pending(), signal_bit(SIGUSR1).unwrap());
        kernel.signal_thread(3, SIGSTOP).unwrap();
        assert!(kernel.tasks[0].stopped && kernel.tasks[2].stopped);
        assert!(kernel.tasks[0].job_change.is_some() && kernel.tasks[2].job_change.is_none());
        kernel.queue_signal(2, SIGCONT).unwrap();
        assert!(!kernel.tasks[0].stopped && !kernel.tasks[2].stopped);
        assert_eq!(kernel.tasks[0].job_change, Some(super::super::ChildStatus::Continued));
    }

    #[test]
    fn alternate_stack_keeps_its_bounds_in_nested_and_forked_handlers() {
        let mut signals = Signals::EMPTY;
        let base = 0x8000;
        let size = MINSIGSTKSZ;
        let end = base + size;
        signals.alternate_stack(0x6000, 1, [base, size, 0, 0]).unwrap();
        signals.action(SIGUSR1, [0x2000, 0, SA_ONSTACK, 0x3000]).unwrap();
        signals.action(SIGUSR2, [0x4000, 0, SA_ONSTACK, 0x5000]).unwrap();
        signals.raise(SIGUSR1, SignalOrigin::KERNEL).unwrap();
        let mut user = Context { root: 0x1000, pc: 0x400000, ..Context::EMPTY };
        user.regs[SP] = 0x6000;
        let mut write = |root, address, data: &[u8]| {
            assert_eq!((root, address, data.len()), (0x1000, end - 16, 16));
            Ok(())
        };
        signals.deliver(&mut user, InterruptedCall::None, None, &mut write).unwrap();
        assert_eq!(user.regs[SP], end - 16);
        let mut child = signals.forked(0x9000);
        assert_eq!(child.alternate_stack(user.regs[SP], 0, [0; 4]), Ok([base, size, SS_ONSTACK as u32, 0]));
        assert_eq!(child.restore().unwrap().root, 0x9000);
        assert_eq!(child.alternate_stack(0x6000, 0, [0; 4]), Ok([base, size, 0, 0]));

        user.regs[SP] = base - 4;
        signals.raise(SIGUSR2, SignalOrigin::KERNEL).unwrap();
        assert_eq!(signals.deliver(&mut user, InterruptedCall::None, None, &mut super::super::no_user_write).err(),
            Some(SIGSEGV as u32));
    }

    #[test]
    fn delivery_restores_context_and_masks_and_rebases_child_frames() {
        let mut signals = Signals::EMPTY;
        let signal = signal_bit(SIGUSR1).unwrap();
        let other = signal_bit(SIGUSR2).unwrap();
        signals.action(SIGUSR1, [0x2000, other, SA_RESETHAND, 0x3000]).unwrap();
        signals.raise(SIGUSR1, SignalOrigin::KERNEL).unwrap();
        let mut context = Context { pc: 0x1010, root: 0x4000, ..Context::EMPTY };
        context.regs[SP] = 0x9100;
        signals.deliver(&mut context, InterruptedCall::None, None, &mut super::super::no_user_write).unwrap();
        assert_eq!((context.pc, context.regs[A], context.regs[SP]), (0x2000, SIGUSR1 as u32, 0x90f0));
        assert_eq!(context.regs[LINK], 0x3000);
        assert_eq!(signals.mask, signal | other);
        assert_eq!(signals.action(SIGUSR1, [SIG_QUERY, 0, 0, 0]).unwrap()[0], SIG_DFL);
        let mut child = signals.forked(0x7000);
        let resume = child.restore().unwrap();
        assert_eq!((resume.pc, resume.root, resume.regs[SP]), (0x1010, 0x7000, 0x9100));
        assert_eq!(child.mask, 0);
        assert_eq!(signals.restore().unwrap().root, 0x4000);
    }
}

impl Task {
    fn can_signal(&self, target: &Self, number: i32) -> bool {
        (number == SIGCONT && self.membership.same_session(target.membership))
            || self.capable(dcpu32_os_abi::capability::KILL) || self.user_ids.can_signal(target.user_ids)
    }

    fn accept_pending_signal(&mut self, set: u32, info: bool) -> Option<SignalOrigin> {
        let pending = self.signals.pending();
        let accepted = pending & set;
        if accepted == 0 || pending & KILL_BIT != 0 {
            return None;
        }
        let index = accepted.trailing_zeros();
        let origin = self.signals.take_pending(index as usize);
        let number = index + 1;
        if info {
            let pid = if origin.code == SI_TIMER { 0 } else { origin.pid };
            self.frame.complete(0, origin.status as u32, [number, origin.code as u32, pid, origin.uid]);
        } else {
            self.frame.complete(0, 0, [number, 0, 0, 0]);
        }
        self.state = State::Ready;
        Some(origin)
    }
}

impl Kernel {
    pub(super) fn seccomp_trap(&mut self, syscall: u32, data: u32,
        write: &mut impl FnMut(u32, u32, &[u8]) -> Result<(), u32>)
    {
        let task = &mut self.tasks[self.current];
        let index = SIGSYS as usize - 1;
        if task.signals.actions[index].handler <= SIG_IGN {
            return self.terminate(super::ChildStatus::Killed(SIGSYS));
        }
        let address = task.frame.pc.wrapping_sub(4);
        let origin = SignalOrigin { code: SYS_SECCOMP, pid: syscall, uid: dcpu32_os_abi::seccomp::AUDIT_ARCH_DCPU32, status: data as i32 };
        task.error(38); // Native return value if the handler returns.
        match task.signals.enter_handler(&mut task.frame, index, origin, address, None, write) {
            Ok(Some(signal)) => self.publish_sibling_action(self.current, signal),
            Ok(None) => (),
            Err(signal) => self.terminate(super::ChildStatus::Killed(signal as i32)),
        }
    }

    pub fn fault_trap(
        &mut self, frame: Context, fault: UserFault,
        mut write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) {
        let task = &mut self.tasks[self.current];
        task.frame = frame;
        match task.signals.deliver_fault(&mut task.frame, fault, &mut write) {
            Ok(Some(number)) => self.publish_sibling_action(self.current, number),
            Ok(None) => (),
            Err(signal) => self.terminate(super::ChildStatus::Killed(signal as i32)),
        }
        self.rotate();
    }

    pub(super) fn kill(&mut self, pid: i32, number: i32, exclude_caller: bool) {
        let caller = self.current;
        if number != 0 && signal_bit(number).is_none() {
            self.tasks[caller].error(EINVAL);
            return;
        }
        let source = &self.tasks[caller];
        let process = source.process_id;
        let origin = SignalOrigin::sender(source);
        let target = WaitTarget::new(pid, source);
        let mut result = Err(ESRCH);
        for slot in 0..self.tasks.len() {
            if self.is_service(slot) {
                continue;
            }
            let task = &self.tasks[slot];
            if !listed(task) || (exclude_caller && task.process_id == process) {
                continue;
            }
            let visible = self.visible_process_id(caller, task.pid);
            let matches = match target {
                WaitTarget::All => true,
                WaitTarget::Process(id) => visible == id,
                WaitTarget::Group(group) if pid == 0 => task.membership.group == group,
                WaitTarget::Group(group) => self.visible_job_id(caller, task.membership.group) == group,
            };
            if visible == 0 || !matches {
                continue;
            }
            if !self.tasks[caller].can_signal(task, number) {
                if result.is_err() {
                    result = Err(EPERM);
                }
                continue;
            }
            result = Ok(());
            if number != 0 && task.alive() {
                self.queue_process_signal(slot, number, 0, origin).expect("validated signal");
            }
        }
        if self.deferred_interrupts != 0 {
            self.wake_posix_receiver();
        }
        match result {
            Ok(()) => self.tasks[caller].frame.complete(0, 0, [0; 4]),
            Err(errno) => self.tasks[caller].error(errno),
        }
    }

    pub(super) fn queue_signal(&mut self, slot: usize, number: i32) -> Result<(), u32> {
        self.queue_signal_from(slot, number, SignalOrigin::KERNEL)
    }

    pub(super) fn live_recipient(&self, slot: usize) -> usize {
        let task = &self.tasks[slot];
        if task.pid == task.process_id && matches!(task.state, State::ThreadExited(_)) {
            if let Some(sibling) = self.tasks[..self.slot_end].iter()
                .position(|other| other.process_id == task.process_id && other.thread_alive()) {
                return sibling;
            }
        }
        slot
    }

    pub(super) fn move_process_signals(&mut self, from: usize, to: usize) -> bool {
        self.move_matching_process_signals(from, to, u32::MAX)
    }

    fn move_matching_process_signals(&mut self, from: usize, to: usize, mask: u32) -> bool {
        let [source, target] = self.tasks.get_disjoint_mut([from, to]).expect("different task slots");
        let source = &mut source.signals;
        let target = &mut target.signals;
        let moved = (source.process_pending | source.queued.mask) & mask != 0;
        let mut pending = source.process_pending & mask & !target.process_pending;
        source.process_pending &= !mask;
        target.process_pending |= pending;
        while pending != 0 {
            let index = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            target.process_origins[index] = source.process_origins[index];
        }
        if source.queued.mask & mask != 0 {
            source.queued.retain(|event| {
                if event.bit & mask == 0 {
                    return true;
                }
                target.queued.push(event.bit, event.origin, event.sender_endpoint);
                false
            });
        }
        moved
    }

    fn claim_blocked_process_signals(&mut self, slot: usize, mask: u32) {
        if mask == 0 {
            return;
        }
        let process = self.tasks[slot].process_id;
        for source in 0..self.slot_end {
            let task = &self.tasks[source];
            if source == slot || task.process_id != process {
                continue;
            }
            let waiting = match task.state {
                State::WaitingSignal(SignalWait::Accept { set, .. }) => set,
                _ => 0,
            };
            let claimable = mask & task.signals.mask & !waiting
                & (task.signals.process_pending | task.signals.queued.mask);
            if claimable != 0 {
                self.move_matching_process_signals(source, slot, claimable);
            }
        }
    }

    fn pending_for_thread(&self, slot: usize) -> u32 {
        let task = &self.tasks[slot];
        let pending = self.tasks[..self.slot_end].iter()
            .filter(|member| member.process_id == task.process_id)
            .fold(task.signals.pending(), |pending, member| pending
                | member.signals.process_pending | member.signals.queued.mask);
        pending & task.signals.mask
    }

    fn signal_thread(&mut self, id: u32, number: i32) -> Result<(), u32> {
        if number != 0 && signal_bit(number).is_none() {
            return Err(EINVAL);
        }
        let source = &self.tasks[self.current];
        let slot = super::task_slot(id).filter(|&slot| {
            let target = &self.tasks[slot];
            target.pid == id && target.process_id == source.process_id && target.thread_alive()
        }).ok_or(ESRCH)?;
        if number == 0 { return Ok(()); }
        self.queue_signal_from(slot, number, SignalOrigin::sender(source))
    }

    pub(super) fn pidfd_signal_info(
        &mut self, caller: usize, target: u32, number: u32, address: u32,
        transfer: &mut impl FnMut(super::BufferOperation<'_>) -> Result<(), u32>,
    ) {
        let mut bytes = [0; SIGINFO_BYTES as usize];
        if let Err(errno) = transfer(super::BufferOperation::ReadUser {
            root: self.tasks[caller].frame.root, address, output: &mut bytes,
        }) { return self.tasks[caller].error(errno); }
        let word = |at| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        if word(0) != number { return self.tasks[caller].error(EINVAL); }
        let code = word(4) as i32;
        let source = &self.tasks[caller];
        let sender = self.visible_process_id(caller, source.process_id);
        if code >= 0 && target != sender { return self.tasks[caller].error(EPERM); }
        if !matches!(code, SI_QUEUE | SI_USER) || word(8) != 0 { return self.tasks[caller].error(95); }
        if word(12) != sender || word(16) != source.user_ids.real { return self.tasks[caller].error(EPERM); }
        if code == SI_USER { self.kill(target as i32, number as i32, false); }
        else { self.signal_call(SIGQUEUE, target, [number, word(28), 0, 0]); }
    }

    fn send_queued_signal(&mut self, pid: u32, number: i32, value: u32) -> Result<(), u32> {
        let bit = if number == 0 { 0 } else { signal_bit(number).ok_or(EINVAL)? };
        let pid = self.resolve_process_id(self.current, pid).ok_or(ESRCH)?;
        let slot = self.process_slot(pid).ok_or(ESRCH)?;
        let source = &self.tasks[self.current];
        let target = &self.tasks[slot];
        if !source.can_signal(target, number) {
            return Err(EPERM);
        }
        if bit == 0 || !target.alive() {
            return Ok(());
        }
        if number != SIGSTOP && target.signals.accepts(number, bit) {
            let outstanding: usize = self.tasks.iter().filter(|task| task.alive())
                .map(|task| task.signals.queued.from_sender(source.process_id)).sum();
            if self.process_queue_slots(pid) >= SIGQUEUE_MAX || outstanding >= SIGQUEUE_MAX {
                return Err(EAGAIN);
            }
        }
        let origin = SignalOrigin { code: SI_QUEUE, status: value as i32, ..SignalOrigin::sender(source) };
        self.queue_signal_from(slot, number, origin)
    }

    fn process_queue_slots(&self, pid: u32) -> usize {
        self.tasks[..self.slot_end].iter().filter(|t| t.process_id == pid)
            .map(|t| t.signals.queued.userspace_slots()).sum()
    }

    fn aio_signal(&mut self, operation: u32, value: u32) -> Result<(), u32> {
        let source = &self.tasks[self.current];
        let pid = source.process_id;
        let leader = self.process_slot(pid).ok_or(ESRCH)?;
        if operation == 0 {
            if self.process_queue_slots(pid) >= SIGQUEUE_MAX {
                return Err(EAGAIN);
            }
            self.tasks[leader].signals.queued.aio_reserved += 1;
            return Ok(());
        }
        let bit = if operation == u32::MAX {
            0
        } else {
            signal_bit(operation as i32).ok_or(EINVAL)?
        };
        let origin = SignalOrigin { code: SI_ASYNCIO, status: value as i32, ..SignalOrigin::sender(source) };
        let reserved = &mut self.tasks[leader].signals.queued.aio_reserved;
        *reserved = reserved.checked_sub(1).ok_or(EINVAL)?;
        if bit == 0 {
            return Ok(());
        }
        let recipient = self.process_signal_recipient(leader, bit, 0);
        self.queue_signal_from(recipient, operation as i32, origin)
    }

    pub(super) fn queue_process_signal(
        &mut self, leader: usize, number: i32, excluded_waiters: TaskMask, origin: SignalOrigin,
    ) -> Result<(), u32> {
        let bit = signal_bit(number).ok_or(EINVAL)?;
        let recipient = self.process_signal_recipient(leader, bit, excluded_waiters);
        self.queue_signal_scoped(recipient, number, origin, true)
    }

    fn process_signal_recipient(&self, leader: usize, bit: u32, excluded_waiters: TaskMask) -> usize {
        let pid = self.tasks[leader].process_id;
        self.tasks[..self.slot_end].iter().enumerate().find(|&(slot, task)| {
            excluded_waiters & (1 << slot) == 0 && task.process_id == pid && task.thread_alive()
                && matches!(task.state, State::WaitingSignal(SignalWait::Accept { set, .. }) if set & bit != 0)
        }).map(|(slot, _)| slot).or_else(|| {
            self.tasks[..self.slot_end].iter().position(|task| {
                task.process_id == pid && task.thread_alive() && task.signals.mask & bit == 0
            })
        }).unwrap_or(leader)
    }

    pub(super) fn service_signal(&mut self, pid: u32, [operation, value, source, uid]: [u32; 4]) {
        let result = (|| {
            let slot = self.process_slot(pid).filter(|&slot| self.tasks[slot].alive()).ok_or(ESRCH)?;
            if operation == 0 {
                if self.process_queue_slots(pid) >= SIGQUEUE_MAX {
                    return Err(EAGAIN);
                }
                self.tasks[slot].signals.queued.reserved += 1;
                return Ok(());
            }
            let queue = &mut self.tasks[slot].signals.queued;
            if queue.reserved == 0 || (operation != u32::MAX && signal_bit(operation as i32).is_none()) {
                return Err(EINVAL);
            }
            queue.reserved -= 1;
            if operation != u32::MAX {
                let origin = SignalOrigin { code: SI_MESGQ, pid: source, uid, status: value as i32 };
                self.queue_signal_from(slot, operation as i32, origin)?;
            }
            Ok(())
        })();
        let service = &mut self.tasks[self.current];
        match result {
            Ok(()) => service.frame.complete(0, 0, [0; 4]),
            Err(errno) => service.error(errno),
        }
    }

    pub(super) fn queue_signal_from(&mut self, slot: usize, number: i32, origin: SignalOrigin) -> Result<(), u32> {
        self.queue_signal_scoped(slot, number, origin, false)
    }

    fn queue_signal_scoped(&mut self, slot: usize, number: i32, mut origin: SignalOrigin, process: bool) -> Result<(), u32> {
        let slot = self.live_recipient(slot);
        let sender_endpoint = origin.pid;
        // Timer notifications carry the timer identifier in this field.
        if matches!(origin.code, SI_USER | SI_QUEUE | SI_MESGQ | SI_ASYNCIO) {
            origin.pid = self.visible_process_id(slot, sender_endpoint);
        }
        let bit = signal_bit(number).ok_or(EINVAL)?;
        if matches!(origin.code, SI_USER | SI_QUEUE)
            && self.tasks[self.tasks[slot].leader_slot()].pid_path.is_private_init(self.tasks[slot].process_id)
            && self.tasks[slot].signals.actions[number as usize - 1].handler <= SIG_IGN
            && !(origin.pid == 0 && matches!(number, SIGKILL | SIGSTOP))
        {
            return Ok(());
        }
        if matches!(number, SIGSTOP | SIGTSTP | SIGTTIN | SIGTTOU | SIGCONT) {
            let discard = if number == SIGCONT { JOB_STOP_BITS } else { CONT_BIT };
            let process = self.tasks[slot].process_id;
            for member in &mut self.tasks[..self.slot_end] {
                if member.process_id == process && member.alive() {
                    member.signals.discard_pending(discard);
                }
            }
        }
        match number {
            SIGSTOP => {
                self.set_stopped(slot, Some(SIGSTOP));
                return Ok(());
            }
            SIGCONT => self.set_stopped(slot, None),
            // A stopped process can be killed without a continue report.
            SIGKILL => self.tasks[slot].stopped = false,
            _ => (),
        }
        let signals = &mut self.tasks[slot].signals;
        if matches!(origin.code, SI_QUEUE | SI_TIMER | SI_MESGQ | SI_ASYNCIO) {
            if signals.accepts(number, bit) {
                signals.queued.push(bit, origin, sender_endpoint);
            }
        } else if process {
            signals.raise_scoped(number, origin, true)?;
        } else {
            signals.raise(number, origin)?;
        }
        self.interrupt_for_signal(slot);
        Ok(())
    }

    fn apply_default_stop(&mut self, slot: usize) -> bool {
        let task = &self.tasks[slot];
        let ready = task.signals.deliverable();
        if task.stopped || ready & JOB_STOP_BITS == 0 || ready & KILL_BIT != 0 {
            return false;
        }
        let mut defaults = JOB_STOPS.into_iter().filter(|&signal| {
            ready & (1 << (signal - 1)) != 0 && task.signals.actions[signal as usize - 1].handler == SIG_DFL
        });
        let Some(signal) = defaults.next() else { return false; };
        if self.orphaned_group(task.membership) {
            let mask = defaults.fold(1 << (signal - 1), |bits, other| bits | (1 << (other - 1)));
            self.tasks[slot].signals.discard_pending(mask);
            return false;
        }
        self.tasks[slot].signals.discard_pending(1 << (signal - 1));
        self.set_stopped(slot, Some(signal));
        true
    }

    pub(super) fn interrupt_for_signal(&mut self, slot: usize) {
        // A default stop leaves waitpid and deferred I/O attached. A caught
        // job-control signal uses the normal interruption and restart rules.
        if self.apply_default_stop(slot) {
            return;
        }
        let task = &mut self.tasks[slot];
        if !task.stopped && task.signals.deliverable() != 0 {
            match task.state {
                State::Sending if task.signals.exchange_mask.is_some() => {
                    let index = self.pending[..self.pending_count].iter().position(|&queued| queued == slot)
                        .expect("sending task is queued");
                    self.remove_pending(index);
                    self.tasks[slot].error(RESTART_DEFERRED);
                }
                State::WaitingJoin(_) => {
                    // Resume the join syscall when the handler returns, including without SA_RESTART.
                    task.frame.pc = task.frame.pc.wrapping_sub(4);
                    task.state = State::Ready;
                }
                State::WaitingChild(..) | State::SeccompWait { .. } => {
                    task.interrupted = InterruptedCall::Wait;
                    task.state = State::Ready;
                }
                State::Sleeping => self.interrupt_sleep(slot),
                State::WaitingWord(_) => self.finish_word_wait(slot, EINTR),
                State::WaitingTimer(_) => task.error(EINTR),
                State::DeferredReply { .. } => self.deferred_interrupts |= 1 << slot,
                _ => (),
            }
        }
    }

    fn publish_sibling_action(&mut self, slot: usize, number: i32) {
        let group = self.tasks[self.tasks[slot].leader_slot()].sighand_group;
        let action = self.tasks[slot].signals.actions[number as usize - 1];
        for index in 0..self.slot_end {
            let sibling = &self.tasks[index];
            if index != slot && (sibling.alive() || sibling.state == State::ForkPending)
                && self.tasks[sibling.leader_slot()].sighand_group == group {
                self.tasks[index].signals.install_action(number, action);
            }
        }
    }

    pub(super) fn signal_call(&mut self, op: u32, number: u32, words: [u32; 4]) {
        let current = self.current;
        let task = &mut self.tasks[current];
        let result = match op {
            SIGACTION => {
                let previous = task.signals.action(number as i32, words);
                if previous.is_ok() && words[0] != SIG_QUERY {
                    self.publish_sibling_action(current, number as i32);
                }
                previous
            }
            SIGALTSTACK => task.signals.alternate_stack(task.frame.regs[SP], number, words),
            SIGMASK => task.signals.set_mask(number, words[0], words[1]).map(|old| {
                let unblocked = old & !self.tasks[current].signals.mask;
                self.claim_blocked_process_signals(current, unblocked);
                [old, 0, 0, 0]
            }),
            SIGPENDING => Ok([self.pending_for_thread(current), 0, 0, 0]),
            THREAD_KILL => self.signal_thread(number, words[0] as i32).map(|()| [0; 4]),
            SIGQUEUE => self.send_queued_signal(number, words[0] as i32, words[1]).map(|()| [0; 4]),
            AIO_SIGNAL => self.aio_signal(number, words[0]).map(|()| [0; 4]),
            SIGRAISE => {
                let origin = SignalOrigin::sender(task);
                self.queue_signal_from(current, number as i32, origin).map(|()| [0; 4])
            }
            SIGRETURN => {
                let old_mask = task.signals.mask;
                match task.signals.restore() {
                    Ok(context) => {
                        task.frame = context;
                        let unblocked = old_mask & !task.signals.mask;
                        self.claim_blocked_process_signals(current, unblocked);
                        return;
                    }
                    Err(errno) => Err(errno),
                }
            }
            _ => unreachable!(),
        };
        if matches!(op, SIGRAISE | SIGQUEUE | THREAD_KILL | AIO_SIGNAL) && self.deferred_interrupts != 0 {
            self.wake_posix_receiver();
        }
        let task = &mut self.tasks[current];
        match result {
            Ok(words) => task.frame.complete(0, 0, words),
            Err(errno) => task.error(errno),
        }
    }

    pub(super) fn suspend_for_signal(&mut self, slot: usize, replace: u32, mask: u32) {
        if self.take_cancellation(slot) {
            return self.tasks[slot].error(dcpu32_os_abi::process::CANCEL_PENDING);
        }
        let task = &mut self.tasks[slot];
        let old_mask = task.signals.mask;
        match replace {
            0 => (),
            1 => {
                task.signals.replace_mask(mask);
            }
            _ => return task.error(EINVAL),
        }
        let unblocked = old_mask & !task.signals.mask;
        task.state = State::WaitingSignal(SignalWait::Suspend(old_mask));
        self.claim_blocked_process_signals(slot, unblocked);
    }

    /// The POSIX broker may inspect a caller's blocked signals while servicing its fd.
    pub(super) fn signal_fd(&mut self, pid: u32, mask: u32, consume: u32) {
        let Some(slot) = dcpu32_os_abi::task_slot(pid)
            .filter(|&s| self.tasks[s].pid == pid && !self.is_service(s))
        else {
            return self.tasks[super::SERVER].error(ESRCH);
        };
        if consume > 1 {
            return self.tasks[super::SERVER].error(EINVAL);
        }
        let signals = &mut self.tasks[slot].signals;
        let set = signals.pending() & signals.mask & mask & BLOCKABLE_SIGNALS;
        if set == 0 {
            return self.tasks[super::SERVER].frame.complete(0, 0, [0; 4]);
        }
        let index = set.trailing_zeros() as usize;
        let bit = 1 << index;
        let origin = if consume != 0 {
            signals.take_pending(index)
        } else if signals.pending & bit != 0 {
            signals.origins[index]
        } else if signals.process_pending & bit != 0 {
            signals.process_origins[index]
        } else {
            signals.queued.entries[..signals.queued.len]
                .iter()
                .find(|e| e.bit == bit)
                .unwrap()
                .origin
        };
        if consume != 0 {
            self.record_timer_delivery(slot, origin);
        }
        self.tasks[super::SERVER].frame.complete(
            0,
            origin.status as u32,
            [index as u32 + 1, origin.code as u32, origin.pid, origin.uid],
        );
    }

    pub(super) fn wait_for_pending_signal(
        &mut self, slot: usize, set: u32, info: bool, timeout: Result<Option<u64>, u32>,
    ) {
        if self.take_cancellation(slot) {
            return self.tasks[slot].error(dcpu32_os_abi::process::CANCEL_PENDING);
        }
        if set & !self.tasks[slot].signals.mask != 0 {
            return self.tasks[slot].error(EINVAL);
        }
        self.claim_blocked_process_signals(slot, set);
        let task = &mut self.tasks[slot];
        if let Some(origin) = task.accept_pending_signal(set, info) {
            self.record_timer_delivery(slot, origin);
            return;
        }
        let duration = match timeout {
            Err(errno) => return task.error(errno),
            Ok(Some(0)) => return task.error(EAGAIN),
            Ok(duration) => duration,
        };
        task.state = State::WaitingSignal(SignalWait::Accept { set, info });
        if let Some(duration) = duration {
            self.start_delay(slot, duration);
        }
    }

    pub(super) fn finish_signal_wait(&mut self, slot: usize, set: u32, info: bool, empty_error: u32) {
        self.clear_delay(slot);
        let task = &mut self.tasks[slot];
        if let Some(origin) = task.accept_pending_signal(set, info) {
            self.record_timer_delivery(slot, origin);
        } else {
            let errno = if task.signals.deliverable() != 0 { EINTR } else { empty_error };
            task.error(errno);
        }
    }

    pub(super) fn restore_suspended_mask(&mut self, slot: usize) {
        let task = &mut self.tasks[slot];
        if let State::WaitingSignal(SignalWait::Suspend(mask)) = task.state {
            task.signals.replace_mask(mask);
        }
    }

    fn replace_exchange_mask_and_claim(&mut self, slot: usize, mask: u32) {
        let signals = &mut self.tasks[slot].signals;
        let old_mask = signals.mask;
        signals.replace_mask(mask);
        let unblocked = old_mask & !signals.mask;
        self.claim_blocked_process_signals(slot, unblocked);
    }

    pub(super) fn restore_exchange_mask(&mut self, slot: usize) {
        if let Some(mask) = self.tasks[slot].signals.exchange_mask.take() {
            self.replace_exchange_mask_and_claim(slot, mask);
        }
    }

    pub(super) fn mask_exchange(&mut self, slot: usize, mask: u32) {
        let signals = &mut self.tasks[slot].signals;
        signals.exchange_mask = Some(signals.mask);
        self.replace_exchange_mask_and_claim(slot, mask);
        self.interrupt_for_signal(slot);
    }

    pub(super) fn deliver_user_signal(
        &mut self, write: &mut impl FnMut(u32, u32, &[u8]) -> Result<(), u32>,
    ) -> bool {
        let slot = self.current;
        let exchange_mask = if self.tasks[slot].signals.exchange_mask.is_some() {
            if self.apply_default_stop(slot) {
                return false;
            }
            let task = &mut self.tasks[slot];
            let original = task.signals.exchange_mask.take().unwrap();
            if task.signals.deliverable() != 0 {
                // If readiness and a caught signal coincide, report the interruption.
                task.interrupted = InterruptedCall::Deferred { restart: false };
                Some(original)
            } else {
                // Any signal made deliverable by restoration is outside the wait.
                task.interrupted = InterruptedCall::None;
                self.replace_exchange_mask_and_claim(slot, original);
                None
            }
        } else {
            None
        };
        let pending = self.tasks[slot].signals.pending();
        if pending == 0 {
            // SIGCONT can discard the pending stop after the retry was queued.
            if !matches!(self.tasks[slot].interrupted, InterruptedCall::None) {
                self.tasks[slot].interrupted = InterruptedCall::None;
            }
            return true;
        }
        if pending & JOB_STOP_BITS != 0 && exchange_mask.is_none() && self.apply_default_stop(slot) {
            return false;
        }
        let task = &mut self.tasks[slot];
        let saved_mask = match task.state {
            State::WaitingSignal(wait) if !wait.ready(&task.signals) => return false,
            State::WaitingSignal(SignalWait::Suspend(mask)) => {
                task.error(EINTR);
                Some(mask)
            }
            State::WaitingSignal(SignalWait::Accept { set, info }) => {
                self.finish_signal_wait(slot, set, info, EINTR);
                None
            }
            _ => exchange_mask,
        };
        let task = &mut self.tasks[slot];
        let interrupted = core::mem::replace(&mut task.interrupted, InterruptedCall::None);
        match task.signals.deliver(&mut task.frame, interrupted, saved_mask, write) {
            Ok(Some((origin, reset))) => {
                if let Some(number) = reset {
                    self.publish_sibling_action(slot, number);
                }
                self.record_timer_delivery(slot, origin);
            }
            Ok(None) => (),
            Err(signal) => {
                self.terminate(super::ChildStatus::Killed(signal as i32));
                return false;
            }
        }
        true
    }
}
