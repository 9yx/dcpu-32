//! Round-robin dispatch and synchronous IPC for boot clients and the POSIX server.
//! A pending call occupies its caller's saved registers until the receiver
//! consumes it; a delivered call blocks the caller until reply or peer death.
use core::ptr;
use dcpu32_os_abi::{
    task_slot, BootTask, FORK_CALLER, MAX_TASKS, SERVER_PID, SERVER_SLOT as SERVER, WAITPID,
    WNOHANG,
};

#[cfg(test)]
const CLIENT: usize = 0;
const A: usize = 0;
const B: usize = 1;
const EX: usize = 11;
const SP: usize = 15;
const ANY_CHILD: u32 = u32::MAX;
const ECHILD: u32 = 10;
const EAGAIN: u32 = 11;
const EINVAL: u32 = 22;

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
    WaitingChild(u32),
    ForkPending,
    Zombie(u32),
    Dead,
}

#[derive(Clone, Copy)]
struct Task {
    frame: Context,
    state: State,
    pid: u32,
    parent: u32,
}

impl Task {
    const EMPTY: Self = Self {
        frame: Context::EMPTY,
        state: State::Dead,
        pid: 0,
        parent: 0,
    };

    fn fail(&mut self) {
        self.error(0);
    }

    fn error(&mut self, errno: u32) {
        self.frame.complete(u32::MAX, 0, [errno, 0, 0, 0]);
        self.state = State::Ready;
    }

    fn release(&mut self) {
        // Retain the last PID so no later occupant acquires a stale identity.
        *self = Self {
            pid: self.pid,
            ..Self::EMPTY
        };
    }

    fn alive(&self) -> bool {
        !matches!(
            self.state,
            State::Dead | State::Zombie(_) | State::ForkPending
        )
    }
}

pub struct Kernel {
    tasks: [Task; MAX_TASKS],
    current: usize,
    pending: [usize; MAX_TASKS],
    pending_count: usize,
    reply_owner: Option<usize>,
    pending_child: Option<usize>,
}

impl Kernel {
    pub const fn new() -> Self {
        Self {
            tasks: [Task::EMPTY; MAX_TASKS],
            current: 0,
            pending: [0; MAX_TASKS],
            pending_count: 0,
            reply_owner: None,
            pending_child: None,
        }
    }

    pub fn start(&mut self, entries: &[BootTask]) {
        *self = Self::new();
        for (slot, (task, &[root, pc, sp])) in self.tasks.iter_mut().zip(entries).enumerate() {
            *task = Task {
                frame: Context {
                    pc,
                    root,
                    ..Context::EMPTY
                },
                state: State::Ready,
                pid: slot as u32 + 1,
                parent: 0,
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

    pub fn trap(
        &mut self,
        frame: Context,
        cause: u32,
        copy: impl FnMut(u32, usize) -> Result<u32, u32>,
    ) {
        self.tasks[self.current].frame = frame;
        match cause {
            1 => self.syscall(copy),
            // An externally interrupted task stays runnable with its saved PC.
            0x8000_0000 => {}
            2 | 3 => self.terminate(4), // SIGILL (illegal or privileged instruction)
            4..=6 | 10..=12 => self.terminate(7), // SIGBUS (alignment or bus fault)
            _ => self.terminate(11),    // SIGSEGV (unmapped or inaccessible user page)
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
        self.tasks
            .iter()
            .enumerate()
            .any(|(slot, task)| slot != SERVER && task.alive())
    }

    fn terminate(&mut self, status: u32) {
        let dead = self.current;
        let pid = self.tasks[dead].pid;
        let adopter = if dead != 0 && self.tasks[0].alive() {
            1
        } else {
            0
        };
        for task in &mut self.tasks {
            if task.parent == pid {
                if matches!(task.state, State::Zombie(_)) {
                    task.release();
                } else {
                    task.parent = adopter;
                }
            }
        }
        let parent = self.tasks[dead].parent;
        if let Some(slot) =
            task_slot(parent).filter(|&i| self.tasks[i].pid == parent && self.tasks[i].alive())
        {
            self.tasks[dead].state = State::Zombie(status);
            if matches!(self.tasks[slot].state, State::WaitingChild(want) if want == ANY_CHILD || want == pid)
            {
                self.reap(slot, dead, status);
            }
        } else {
            self.tasks[dead].release();
        }

        if dead == SERVER {
            self.reply_owner = None;
            self.pending_count = 0;
            if let Some(slot) = self.pending_child.take() {
                self.tasks[slot].release();
            }
            for task in &mut self.tasks {
                if matches!(task.state, State::Sending | State::AwaitingReply) {
                    task.fail();
                }
            }
        } else if self.tasks[SERVER].state == State::Receiving && !self.clients_alive() {
            self.tasks[SERVER].fail();
        }
    }

    fn reap(&mut self, parent: usize, child: usize, status: u32) {
        let pid = self.tasks[child].pid;
        self.tasks[child].release();
        self.tasks[parent].frame.complete(0, 0, [pid, status, 0, 0]);
        self.tasks[parent].state = State::Ready;
    }

    fn waitpid(&mut self, want: u32, options: u32) {
        let parent = self.current;
        if options & !WNOHANG != 0 || (want != ANY_CHILD && (want == 0 || want > i32::MAX as u32)) {
            self.tasks[parent].error(EINVAL);
            return;
        }
        let mut children = false;
        for (slot, task) in self.tasks.iter().enumerate() {
            if task.parent != self.tasks[parent].pid
                || (want != ANY_CHILD && want != task.pid)
                || matches!(task.state, State::Dead | State::ForkPending)
            {
                continue;
            }
            if let State::Zombie(status) = task.state {
                self.reap(parent, slot, status);
                return;
            }
            children = true;
        }
        if !children {
            self.tasks[parent].error(ECHILD);
        } else if options & WNOHANG != 0 {
            self.tasks[parent].frame.complete(0, 0, [0; 4]);
        } else {
            self.tasks[parent].state = State::WaitingChild(want);
        }
    }

    fn fork_caller(&mut self, mut copy: impl FnMut(u32, usize) -> Result<u32, u32>) {
        let Some(parent) = self.reply_owner else {
            self.tasks[SERVER].error(EINVAL);
            return;
        };
        if self.tasks[SERVER].frame.regs[A] != self.tasks[parent].pid {
            self.tasks[SERVER].error(EINVAL);
            return;
        }
        if self.pending_child.is_some() {
            self.tasks[SERVER].error(EAGAIN);
            return;
        }
        // Slots 0 and 1 retain the fixed identities of init and its endpoint.
        let free = self.tasks.iter().enumerate().skip(2).find(|(_, task)| {
            task.state == State::Dead && task.pid <= i32::MAX as u32 - MAX_TASKS as u32
        });
        let Some((slot, old)) = free else {
            self.tasks[SERVER].error(EAGAIN);
            return;
        };
        let pid = if old.pid == 0 {
            slot as u32 + 1
        } else {
            old.pid + MAX_TASKS as u32
        };
        let mut frame = self.tasks[parent].frame;
        frame.root = match copy(frame.root, slot) {
            Ok(root) => root,
            Err(errno) => {
                self.tasks[SERVER].error(errno);
                return;
            }
        };
        frame.complete(0, SERVER_PID, [0; 4]);
        self.tasks[slot] = Task {
            pid,
            parent: self.tasks[parent].pid,
            frame,
            state: State::ForkPending,
        };
        self.pending_child = Some(slot);
        self.tasks[SERVER].frame.complete(0, 0, [pid, 0, 0, 0]);
    }

    fn deliver(&mut self, caller: usize) {
        let words = self.tasks[caller].frame.payload();
        self.tasks[SERVER]
            .frame
            .complete(0, self.tasks[caller].pid, words);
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

    fn reply(&mut self, pid: u32, mut words: [u32; 4]) {
        let Some(slot) = task_slot(pid)
            .filter(|&slot| self.reply_owner == Some(slot) && self.tasks[slot].pid == pid)
        else {
            self.tasks[SERVER].fail();
            return;
        };
        self.reply_owner = None;
        if let Some(child) = self.pending_child.take() {
            if words[0] == 0 && words[1] == self.tasks[child].pid {
                self.tasks[child].state = State::Ready;
            } else {
                self.tasks[child].release();
                if words[0] == 0 {
                    words = [EINVAL, 0, 0, 0];
                }
            }
        }
        self.tasks[slot].frame.complete(0, SERVER_PID, words);
        self.tasks[slot].state = State::Ready;
        self.tasks[SERVER].frame.complete(0, 0, [0; 4]);
    }

    fn syscall(&mut self, copy: impl FnMut(u32, usize) -> Result<u32, u32>) {
        let frame = self.tasks[self.current].frame;
        match (frame.regs[EX], self.current) {
            (0, _) => self.terminate((frame.regs[A] & 255) << 8),
            (1, caller) if caller != SERVER && frame.regs[A] == SERVER_PID => self.call(caller),
            (2, SERVER) => self.receive(),
            (3, SERVER) => self.reply(frame.regs[A], frame.payload()),
            (4, SERVER) if self.reply_owner.is_some() => {
                self.tasks[SERVER].state = State::WaitingForUart;
            }
            (FORK_CALLER, SERVER) => self.fork_caller(copy),
            (WAITPID, caller) if caller != SERVER => self.waitpid(frame.regs[A], frame.regs[B]),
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
        kernel.trap(frame, 1, |_, slot| Ok((slot as u32 + 1) << 12));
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
        kernel.trap(fault, 9, |_, _| unreachable!());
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

    fn run(kernel: &mut Kernel, slot: usize, op: u32, a: u32, words: [u32; 4]) {
        assert_eq!(kernel.tasks[slot].state, State::Ready);
        kernel.current = slot;
        syscall(kernel, op, a, words);
    }

    fn prepare(kernel: &mut Kernel, parent: usize) -> (usize, u32) {
        run(kernel, parent, 1, SERVER_PID, [77; 4]);
        run(kernel, SERVER, 2, 0, [0; 4]);
        let owner = kernel.tasks[parent].pid;
        assert_eq!(kernel.tasks[SERVER].frame.regs[A], owner);
        run(kernel, SERVER, FORK_CALLER, owner, [0; 4]);
        let pid = kernel.tasks[SERVER].frame.regs[B];
        assert_eq!(kernel.tasks[SERVER].frame.regs[EX], 0);
        let slot = task_slot(pid).unwrap();
        assert_eq!(kernel.tasks[slot].state, State::ForkPending);
        assert_eq!(kernel.tasks[slot].frame.payload(), [0; 4]);
        assert_eq!(
            kernel.tasks[slot].frame.regs[SP],
            kernel.tasks[parent].frame.regs[SP]
        );
        assert_eq!(kernel.tasks[slot].frame.pc, kernel.tasks[parent].frame.pc);
        assert_ne!(
            kernel.tasks[slot].frame.root,
            kernel.tasks[parent].frame.root
        );
        (slot, pid)
    }

    fn fork(kernel: &mut Kernel, parent: usize) -> (usize, u32) {
        let (slot, child) = prepare(kernel, parent);
        let pid = kernel.tasks[parent].pid;
        run(kernel, SERVER, 3, pid, [0, child, 0, 0]);
        assert_eq!(kernel.tasks[slot].state, State::Ready);
        (slot, child)
    }

    #[test]
    fn wait_blocks_and_reaps_child_once_and_slot_reuse_changes_pid() {
        let mut k = boot();
        let (slot, child) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, WAITPID, child, [WNOHANG, 0, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [0; 4]);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        assert_eq!(k.tasks[CLIENT].state, State::WaitingChild(child));
        run(&mut k, slot, 0, 0x12a, [0; 4]);
        assert_eq!(k.tasks[CLIENT].state, State::Ready);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [child, 42 << 8, 0, 0]);
        run(&mut k, CLIENT, WAITPID, child, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], ECHILD);
        let (new_slot, next) = fork(&mut k, CLIENT);
        assert_eq!(slot, new_slot);
        assert_eq!(next, child + MAX_TASKS as u32);
        run(&mut k, slot, 1, SERVER_PID, [12; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[A], next);
        run(&mut k, SERVER, FORK_CALLER, child, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[EX], u32::MAX);
        run(&mut k, SERVER, 3, child, [0; 4]);
        assert_eq!(k.tasks[slot].state, State::AwaitingReply);
        run(&mut k, SERVER, 3, next, [0; 4]);
        k.current = slot;
        k.trap(k.tasks[slot].frame, 9, |_, _| unreachable!());
        assert_eq!(k.tasks[slot].state, State::Zombie(11));
        run(&mut k, CLIENT, WAITPID, ANY_CHILD, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [next, 11, 0, 0]);
        assert_eq!(k.tasks[slot].state, State::Dead);
    }

    #[test]
    fn fork_rollback_on_clone_error_bad_reply_or_server_death() {
        let mut k = boot();
        run(&mut k, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        k.current = SERVER;
        let mut frame = k.tasks[SERVER].frame;
        frame.complete(FORK_CALLER, 1, [0; 4]);
        k.trap(frame, 1, |root, slot| {
            assert_eq!((root, slot), (0x2000, 2));
            Err(12)
        });
        assert_eq!(k.pending_child, None);
        assert_eq!(k.tasks[SERVER].frame.regs[B], 12);
        run(&mut k, SERVER, FORK_CALLER, 1, [0; 4]);
        let first = k.tasks[SERVER].frame.regs[B];
        run(&mut k, SERVER, 3, 1, [0, first + 1, 0, 0]);
        assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
        assert_eq!(k.tasks[2].state, State::Dead);
        let (slot, second) = prepare(&mut k, CLIENT);
        assert_ne!(first, second);
        run(&mut k, SERVER, 0, 0, [0; 4]);
        assert_eq!(k.tasks[slot].state, State::Dead);
        assert_eq!(k.tasks[CLIENT].frame.regs[EX], u32::MAX);
    }

    #[test]
    fn orphan_adoption_and_parentless_cleanup() {
        let mut k = boot();
        let (child, _) = fork(&mut k, CLIENT);
        let (grandchild, grand_pid) = fork(&mut k, child);
        let (zombie, _) = fork(&mut k, child);
        run(&mut k, zombie, 0, 1, [0; 4]);
        run(&mut k, child, 0, 2, [0; 4]);
        assert_eq!(k.tasks[zombie].state, State::Dead);
        assert_eq!(k.tasks[grandchild].parent, 1);
        run(&mut k, CLIENT, WAITPID, grand_pid, [0; 4]);
        run(&mut k, grandchild, 0, 3, [0; 4]);
        assert_eq!(k.tasks[CLIENT].frame.payload(), [grand_pid, 3 << 8, 0, 0]);
        let (last, _) = fork(&mut k, CLIENT);
        run(&mut k, CLIENT, 0, 0, [0; 4]);
        assert_eq!(k.tasks[last].parent, 0);
        run(&mut k, last, 0, 0, [0; 4]);
        assert_eq!(k.tasks[last].state, State::Dead);
    }

    #[test]
    fn no_task_slots_and_invalid_wait_arguments() {
        let mut k = boot();
        for _ in 2..MAX_TASKS {
            fork(&mut k, CLIENT);
        }
        run(&mut k, CLIENT, 1, SERVER_PID, [77; 4]);
        run(&mut k, SERVER, 2, 0, [0; 4]);
        run(&mut k, SERVER, FORK_CALLER, 1, [0; 4]);
        assert_eq!(k.tasks[SERVER].frame.regs[B], EAGAIN);
        run(&mut k, SERVER, 3, 1, [EAGAIN, 0, 0, 0]);
        for (pid, options) in [(0, 0), (u32::MAX - 1, 0), (ANY_CHILD, 2)] {
            run(&mut k, CLIENT, WAITPID, pid, [options, 0, 0, 0]);
            assert_eq!(k.tasks[CLIENT].frame.regs[B], EINVAL);
        }
    }
}
