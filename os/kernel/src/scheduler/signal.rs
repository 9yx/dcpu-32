//! Signal dispositions and delivery at the boundary of user execution.
use super::{Context, Kernel, State, A, EINVAL, SP};
use dcpu32_os_abi::signal::*;

const LINK: usize = 14;
const STACK_ALIGNMENT: u32 = 16;
const ARGUMENT_HOME_BYTES: u32 = 16;
const NESTING: usize = 8;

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

impl Saved {
    const EMPTY: Self = Self { context: Context::EMPTY, mask: 0 };
}

#[derive(Clone, Copy)]
pub(super) struct Signals {
    actions: [Action; SIGNALS],
    frames: [Saved; NESTING],
    depth: usize,
    mask: u32,
    pending: u32,
}

impl Signals {
    pub(super) const EMPTY: Self = Self {
        actions: [Action::DEFAULT; SIGNALS], frames: [Saved::EMPTY; NESTING],
        depth: 0, mask: 0, pending: 0,
    };

    pub(super) fn forked(mut self, root: u32) -> Self {
        // A child created in a handler returns through its own copied stack.
        for frame in &mut self.frames[..self.depth] {
            frame.context.root = root;
        }
        self.pending = 0;
        self
    }

    pub(super) fn exec(&mut self) {
        for action in &mut self.actions {
            if action.handler != SIG_IGN {
                *action = Action::DEFAULT;
            }
        }
        self.depth = 0;
    }

    fn action(&mut self, number: i32, [handler, mask, flags, trampoline]: [u32; 4]) -> Result<[u32; 4], u32> {
        let bit = signal_bit(number).ok_or(EINVAL)?;
        let slot = &mut self.actions[number as usize - 1];
        let previous = [slot.handler, slot.mask, slot.flags, 0];
        if handler == SIG_QUERY {
            return Ok(previous);
        }
        if number == SIGKILL || flags & !(SA_NODEFER | SA_RESETHAND | SA_RESTART) != 0 {
            return Err(EINVAL);
        }
        if handler > SIG_IGN && (handler & 3 != 0 || trampoline == 0 || trampoline & 3 != 0) {
            return Err(EINVAL);
        }
        *slot = Action { handler, mask: mask & BLOCKABLE_SIGNALS, flags, trampoline };
        if handler == SIG_IGN {
            self.pending &= !bit;
        }
        Ok(previous)
    }

    fn set_mask(&mut self, how: u32, mask: u32, update: u32) -> Result<u32, u32> {
        let previous = self.mask;
        if update != 0 {
            let mask = mask & BLOCKABLE_SIGNALS;
            self.mask = match how {
                SIG_BLOCK => previous | mask,
                SIG_UNBLOCK => previous & !mask,
                SIG_SETMASK => mask,
                _ => return Err(EINVAL),
            };
        }
        Ok(previous)
    }

    pub(super) fn raise(&mut self, number: i32) -> Result<(), u32> {
        let bit = signal_bit(number).ok_or(EINVAL)?;
        if self.actions[number as usize - 1].handler != SIG_IGN {
            self.pending |= bit;
        }
        Ok(())
    }

    fn restore(&mut self) -> Result<Context, u32> {
        self.depth = self.depth.checked_sub(1).ok_or(EINVAL)?;
        let saved = self.frames[self.depth];
        self.mask = saved.mask;
        Ok(saved.context)
    }

    fn deliver(&mut self, user: &mut Context) -> Result<(), u32> {
        let ready = self.pending & !self.mask;
        if ready == 0 {
            return Ok(());
        }
        let index = ready.trailing_zeros() as usize;
        let bit = 1 << index;
        self.pending &= !bit;
        let action = self.actions[index];
        if action.handler == SIG_DFL {
            return Err(index as u32 + 1);
        }
        let stack = (user.regs[SP] & !(STACK_ALIGNMENT - 1))
            .checked_sub(ARGUMENT_HOME_BYTES).ok_or(SIGSEGV as u32)?;
        let frame = self.frames.get_mut(self.depth).ok_or(SIGSEGV as u32)?;
        *frame = Saved { context: *user, mask: self.mask };
        self.depth += 1;
        self.mask |= action.mask;
        if action.flags & SA_NODEFER == 0 {
            self.mask |= bit;
        }
        if action.flags & SA_RESETHAND != 0 && !matches!(index as i32 + 1, SIGILL | SIGTRAP) {
            self.actions[index] = Action::DEFAULT;
        }
        user.pc = action.handler;
        user.regs[SP] = stack;
        user.regs[A] = index as u32 + 1;
        user.regs[LINK] = action.trampoline;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_restores_context_and_masks_and_rebases_child_frames() {
        let mut signals = Signals::EMPTY;
        let signal = signal_bit(SIGUSR1).unwrap();
        let other = signal_bit(SIGUSR2).unwrap();
        signals.action(SIGUSR1, [0x2000, other, SA_RESETHAND, 0x3000]).unwrap();
        signals.raise(SIGUSR1).unwrap();
        let mut context = Context { pc: 0x1010, root: 0x4000, ..Context::EMPTY };
        context.regs[SP] = 0x9100;
        signals.deliver(&mut context).unwrap();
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

impl Kernel {
    pub(super) fn signal_call(&mut self, op: u32, number: u32, words: [u32; 4]) {
        let task = &mut self.tasks[self.current];
        let result = match op {
            SIGACTION => task.signals.action(number as i32, words),
            SIGMASK => task.signals.set_mask(number, words[0], words[1]).map(|old| [old, 0, 0, 0]),
            SIGPENDING => Ok([task.signals.pending & task.signals.mask, 0, 0, 0]),
            SIGRAISE => task.signals.raise(number as i32).map(|()| [0; 4]),
            SIGRETURN => match task.signals.restore() {
                Ok(context) => {
                    task.frame = context;
                    return;
                }
                Err(errno) => Err(errno),
            },
            _ => unreachable!(),
        };
        match result {
            Ok(words) => task.frame.complete(0, 0, words),
            Err(errno) => task.error(errno),
        }
    }

    pub(super) fn deliver_user_signal(&mut self) {
        let task = &mut self.tasks[self.current];
        if task.state == State::Ready && task.signals.pending != 0 {
            if let Err(signal) = task.signals.deliver(&mut task.frame) {
                self.terminate(signal);
            }
        }
    }
}
