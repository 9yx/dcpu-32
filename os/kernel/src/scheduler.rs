//! Round-robin dispatch and synchronous IPC for boot clients and the POSIX server.
//! A pending call occupies its caller's saved registers until the receiver
//! consumes it; a delivered call blocks the caller until reply or peer death.
use core::ptr;
use dcpu32_os_abi::{task_slot, BootTask, MAX_TASKS, SERVER_PID, SERVER_SLOT as SERVER};

#[cfg(test)]
const CLIENT: usize = 0;
const A: usize = 0;
const B: usize = 1;
const EX: usize = 11;
const SP: usize = 15;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Context {
    pub regs: [u32; 16],
    pub pc: u32,
    pub root: u32,
}

// Offsets used by the trap entry and return assembly.
const _: () = assert!(core::mem::offset_of!(Context, pc) == 64);
const _: () = assert!(core::mem::offset_of!(Context, root) == 68);
const _: () = assert!(core::mem::size_of::<Context>() == 72);

impl Context {
    const EMPTY: Self = Self {
        regs: [0; 16],
        pc: 0,
        root: 0,
    };

    fn complete(&mut self, status: u32, sender: u32, payload: [u32; 4]) {
        self.regs[EX] = status;
        self.regs[A] = sender;
        self.regs[B..B + 4].copy_from_slice(&payload);
    }

    fn payload(&self) -> [u32; 4] {
        [
            self.regs[B],
            self.regs[B + 1],
            self.regs[B + 2],
            self.regs[B + 3],
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Ready,
    Sending,
    Receiving,
    AwaitingReply,
    WaitingForUart,
    Dead,
}

#[derive(Clone, Copy)]
struct Task {
    frame: Context,
    state: State,
}

impl Task {
    const EMPTY: Self = Self {
        frame: Context::EMPTY,
        state: State::Dead,
    };

    fn fail(&mut self) {
        self.frame.complete(u32::MAX, 0, [0; 4]);
        self.state = State::Ready;
    }
}

pub struct Kernel {
    tasks: [Task; MAX_TASKS],
    current: usize,
    pending: [usize; MAX_TASKS],
    pending_count: usize,
    reply_owner: Option<usize>,
}

impl Kernel {
    pub const fn new() -> Self {
        Self {
            tasks: [Task::EMPTY; MAX_TASKS],
            current: 0,
            pending: [0; MAX_TASKS],
            pending_count: 0,
            reply_owner: None,
        }
    }

    pub fn start(&mut self, entries: &[BootTask]) {
        *self = Self::new();
        for (task, &[root, pc, sp]) in self.tasks.iter_mut().zip(entries) {
            *task = Task {
                frame: Context { pc, root, ..Context::EMPTY },
                state: State::Ready,
            };
            task.frame.regs[SP] = sp;
        }
    }

    pub fn selected(&mut self) -> *mut Context {
        if self.tasks[self.current].state == State::Ready {
            &mut self.tasks[self.current].frame
        } else {
            ptr::null_mut()
        }
    }

    pub fn trap(&mut self, frame: Context, cause: u32) {
        self.tasks[self.current].frame = frame;
        match cause {
            1 => self.syscall(),
            // An externally interrupted task stays runnable with its saved PC.
            0x8000_0000 => {}
            _ => self.terminate(),
        }
        self.rotate();
    }

    fn rotate(&mut self) {
        for step in 1..=MAX_TASKS {
            let slot = (self.current + step) % MAX_TASKS;
            if self.tasks[slot].state == State::Ready {
                self.current = slot;
                break;
            }
        }
    }

    pub fn waiting_for_uart(&self) -> bool {
        self.tasks[SERVER].state == State::WaitingForUart
    }

    pub fn uart_ready(&mut self) {
        if self.waiting_for_uart() {
            self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
            self.tasks[SERVER].state = State::Ready;
            if self.tasks[self.current].state != State::Ready {
                self.rotate();
            }
        }
    }

    fn clients_alive(&self) -> bool {
        self.tasks.iter().enumerate().any(|(slot, task)| slot != SERVER && task.state != State::Dead)
    }

    fn terminate(&mut self) {
        self.tasks[self.current].state = State::Dead;
        if self.current == SERVER {
            self.reply_owner = None;
            self.pending_count = 0;
            for task in &mut self.tasks {
                if matches!(task.state, State::Sending | State::AwaitingReply) {
                    task.fail();
                }
            }
        } else if self.tasks[SERVER].state == State::Receiving && !self.clients_alive() {
            self.tasks[SERVER].fail();
        }
    }

    fn deliver(&mut self, caller: usize) {
        let words = self.tasks[caller].frame.payload();
        self.tasks[SERVER].frame.complete(0, caller as u32 + 1, words);
        self.tasks[SERVER].state = State::Ready;
        self.tasks[caller].state = State::AwaitingReply;
        self.reply_owner = Some(caller);
    }

    fn call(&mut self, caller: usize) {
        match self.tasks[SERVER].state {
            State::Dead => self.tasks[caller].fail(),
            State::Receiving => self.deliver(caller),
            _ => {
                // Each queued caller is asleep, so it cannot enqueue twice.
                self.pending[self.pending_count] = caller;
                self.pending_count += 1;
                self.tasks[caller].state = State::Sending;
            }
        }
    }

    fn receive(&mut self) {
        if self.reply_owner.is_some() {
            self.tasks[SERVER].fail();
        } else if self.pending_count != 0 {
            let caller = self.pending[0];
            self.pending.copy_within(1..self.pending_count, 0);
            self.pending_count -= 1;
            self.deliver(caller);
        } else if self.clients_alive() {
            self.tasks[SERVER].state = State::Receiving;
        } else {
            self.tasks[SERVER].fail();
        }
    }

    fn reply(&mut self, pid: u32, words: [u32; 4]) {
        let Some(slot) = task_slot(pid).filter(|&slot| self.reply_owner == Some(slot)) else {
            self.tasks[SERVER].fail();
            return;
        };
        self.reply_owner = None;
        self.tasks[slot].frame.complete(0, SERVER_PID, words);
        self.tasks[slot].state = State::Ready;
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    fn syscall(&mut self) {
        let frame = self.tasks[self.current].frame;
        match (frame.regs[EX], self.current) {
            (0, _) => self.terminate(),
            (1, caller) if caller != SERVER && frame.regs[A] == SERVER_PID => self.call(caller),
            (2, SERVER) => self.receive(),
            (3, SERVER) => self.reply(frame.regs[A], frame.payload()),
            (4, SERVER) if self.reply_owner.is_some() => {
                self.tasks[SERVER].state = State::WaitingForUart;
            }
            _ => self.tasks[self.current].fail(),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn boot() -> Kernel {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0x400000, 0x7000], [0x3000, 0x400000, 0x8000]]);
        kernel
    }

    fn syscall(kernel: &mut Kernel, operation: u32, address: u32, words: [u32; 4]) {
        let mut frame = kernel.tasks[kernel.current].frame;
        frame.complete(operation, address, words);
        frame.pc += 4;
        kernel.trap(frame, 1);
    }

    fn boot_four() -> Kernel {
        let mut kernel = boot();
        kernel.start(&[
            [0x2000, 0x400000, 0x7000],
            [0x3000, 0x400000, 0x8000],
            [0x4000, 0x400000, 0x9000],
            [0x5000, 0x400000, 0xa000],
        ]);
        kernel
    }

    #[test]
    fn calls_queue_during_uart_wait_and_replies_follow_fifo() {
        let mut kernel = boot_four();
        syscall(&mut kernel, 1, SERVER_PID, [1; 4]);
        syscall(&mut kernel, 2, 0, [0; 4]); // server receives client 1
        kernel.current = SERVER;
        syscall(&mut kernel, 4, 0, [0; 4]); // server waits for UART
        syscall(&mut kernel, 1, SERVER_PID, [3; 4]); // client 3 queues
        syscall(&mut kernel, 1, SERVER_PID, [4; 4]); // client 4 queues

        assert!(kernel.selected().is_null());
        kernel.uart_ready();
        assert!(!kernel.selected().is_null());
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        syscall(&mut kernel, 3, 3, [0; 4]); // cannot reply to a queued client
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.reply_owner, Some(0));
        syscall(&mut kernel, 3, 1, [1; 4]);

        for pid in [3, 4] {
            kernel.current = SERVER;
            syscall(&mut kernel, 2, 0, [0; 4]);
            assert_eq!(kernel.tasks[SERVER].frame.regs[A], pid);
            assert_eq!(kernel.tasks[SERVER].frame.payload(), [pid; 4]);
            kernel.current = SERVER;
            syscall(&mut kernel, 3, pid, [pid; 4]);
        }
        assert_eq!(kernel.pending_count, 0);
        assert_eq!(kernel.reply_owner, None);
    }

    #[test]
    fn server_death_releases_all_queued_callers_and_reply_owner() {
        let mut kernel = boot_four();
        syscall(&mut kernel, 1, SERVER_PID, [1; 4]);
        syscall(&mut kernel, 2, 0, [0; 4]);
        syscall(&mut kernel, 1, SERVER_PID, [3; 4]);
        syscall(&mut kernel, 1, SERVER_PID, [4; 4]);
        syscall(&mut kernel, 0, 0, [0; 4]);
        for slot in [0, 2, 3] {
            assert_eq!(kernel.tasks[slot].state, State::Ready);
            assert_eq!(kernel.tasks[slot].frame.regs[EX], u32::MAX);
        }
        assert_eq!(kernel.tasks[SERVER].state, State::Dead);
    }

    #[test]
    fn call_reply_works_in_both_rendezvous_orders() {
        for server_first in [true, false] {
            let mut kernel = boot();
            if server_first {
                kernel.current = SERVER;
                syscall(&mut kernel, 2, 99, [88; 4]);
                assert_eq!(kernel.current, CLIENT);
                assert_eq!(kernel.tasks[SERVER].state, State::Receiving);
            }
            syscall(&mut kernel, 1, 2, [1, 2, 3, 4]);
            assert_eq!(kernel.current, SERVER);
            if !server_first {
                assert_eq!(kernel.tasks[CLIENT].state, State::Sending);
                syscall(&mut kernel, 2, 99, [88; 4]);
            }
            assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
            let received = kernel.tasks[SERVER].frame;
            assert_eq!((received.regs[EX], received.regs[A]), (0, 1));
            assert_eq!(received.payload(), [1, 2, 3, 4]);
            assert_eq!(received.regs[SP], 0x8000);
            assert_eq!(received.root, 0x3000);
            // An invalid reply or premature receive leaves the outstanding call intact.
            for (op, dest) in [(3, 2), (2, 0)] {
                syscall(&mut kernel, op, dest, [0; 4]);
                assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
                assert_eq!(kernel.tasks[CLIENT].state, State::AwaitingReply);
            }
            syscall(&mut kernel, 3, 1, [8, 7, 6, 5]);
            assert_eq!(kernel.current, CLIENT);
            let reply = kernel.tasks[CLIENT].frame;
            assert_eq!((reply.regs[EX], reply.regs[A]), (0, 2));
            assert_eq!(reply.payload(), [8, 7, 6, 5]);
            assert_eq!(
                (reply.pc, reply.root, reply.regs[SP]),
                (0x400004, 0x2000, 0x7000)
            );
        }
    }

    #[test]
    fn peer_fault_wakes_receiver_and_subsequent_receive_fails() {
        let mut kernel = boot();
        kernel.current = SERVER;
        syscall(&mut kernel, 2, 0, [0; 4]);
        let fault = kernel.tasks[CLIENT].frame;
        kernel.trap(fault, 9);
        assert_eq!(kernel.current, SERVER);
        assert_eq!(kernel.tasks[CLIENT].state, State::Dead);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        syscall(&mut kernel, 2, 0, [77; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], u32::MAX);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [0; 4]);
        syscall(&mut kernel, 0, 0, [0; 4]);
        assert!(kernel.selected().is_null());
    }

    #[test]
    fn server_death_wakes_pending_call_before_or_after_receive() {
        for receive in [false, true] {
            let mut kernel = boot();
            syscall(&mut kernel, 1, 2, [12; 4]);
            if receive {
                syscall(&mut kernel, 2, 0, [0; 4]);
            }
            syscall(&mut kernel, 0, 0, [0; 4]);
            assert_eq!(kernel.current, CLIENT);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
            syscall(&mut kernel, 1, 2, [99; 4]);
            assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], u32::MAX);
        }
    }

    #[test]
    fn roles_and_destinations_do_not_confer_reply_rights() {
        for (task, op, dest) in [
            (CLIENT, 1, 1),
            (CLIENT, 2, 0),
            (CLIENT, 3, 1),
            (CLIENT, 4, 0),
            (SERVER, 1, 2),
            (SERVER, 3, 1),
            (SERVER, 4, 0),
            (CLIENT, 99, 1),
        ] {
            let mut kernel = boot();
            kernel.current = task;
            syscall(&mut kernel, op, dest, [99; 4]);
            assert_eq!(kernel.tasks[task].frame.regs[EX], u32::MAX);
            assert_eq!(kernel.tasks[task].state, State::Ready);
            assert_eq!(kernel.tasks[1 - task].frame.payload(), [0; 4]);
        }
    }
}
