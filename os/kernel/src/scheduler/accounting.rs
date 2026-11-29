//! CPU accounting uses board samples supplied at trap and dispatch boundaries.
use super::{Kernel, State};
use dcpu32_os_abi::{CLK_TCK, RUSAGE_CHILDREN, RUSAGE_SELF};

const EINVAL: u32 = 22;
const EOVERFLOW: u32 = 75;
const MICROS_PER_TICK: u64 = 1_000_000 / CLK_TCK as u64;

#[derive(Clone, Copy)]
pub(super) struct CpuTimes {
    user: u64,
    system: u64,
    children_user: u64,
    children_system: u64,
}

impl CpuTimes {
    pub const ZERO: Self = Self { user: 0, system: 0, children_user: 0, children_system: 0 };
}

#[derive(Clone, Copy)]
pub(super) enum SystemCharge {
    Process(usize),
    ReapedChildOf(usize),
}

impl Kernel {
    // The hardware timer interrupts user dispatch after at most one quantum.
    // Each boundary interval is shorter than one wrap of the low timer word.
    pub fn account_dispatch(&mut self, now: u32) {
        self.dispatched_at = now;
    }

    pub fn account_trap(&mut self, now: u32, syscall: bool) {
        let running = self.current;
        // POSIX and its backend can both serve the same client.
        let client = self.reply_owner[running].map(|owner| self.reply_owner[owner].unwrap_or(owner));
        let bill = client.unwrap_or(running);
        let times = &mut self.tasks[bill].cpu_times;
        let charged = if client.is_some() { &mut times.system } else { &mut times.user };
        *charged = charged.saturating_add(u64::from(now.wrapping_sub(self.dispatched_at)));
        self.system_charge = syscall.then_some(SystemCharge::Process(bill));
    }

    pub fn account_kernel(&mut self, entered: u32, now: u32) {
        let Some(charge) = self.system_charge.take() else {
            return;
        };
        let (slot, charge_child) = match charge {
            SystemCharge::Process(slot) => (slot, false),
            SystemCharge::ReapedChildOf(slot) => (slot, true),
        };
        let task = &mut self.tasks[slot];
        if task.state != State::Dead {
            let time = &mut task.cpu_times;
            let charged = if charge_child { &mut time.children_system } else { &mut time.system };
            *charged = charged.saturating_add(u64::from(now.wrapping_sub(entered)));
        }
    }

    pub(super) fn account_reap(&mut self, parent: usize, child: usize) {
        let child_times = self.tasks[child].cpu_times;
        let parent_times = &mut self.tasks[parent].cpu_times;
        parent_times.children_user = parent_times.children_user
            .saturating_add(child_times.user).saturating_add(child_times.children_user);
        parent_times.children_system = parent_times.children_system
            .saturating_add(child_times.system).saturating_add(child_times.children_system);
        if matches!(self.system_charge, Some(SystemCharge::Process(slot) | SystemCharge::ReapedChildOf(slot)) if slot == child) {
            self.system_charge = Some(SystemCharge::ReapedChildOf(parent));
        }
    }

    pub(super) fn times_reply(&mut self, slot: usize) {
        let times = self.tasks[slot].cpu_times;
        let ticks = [
            times.user, times.system, times.children_user, times.children_system, self.clock_elapsed,
        ].map(|micros| micros / MICROS_PER_TICK);
        if ticks.iter().any(|&tick| tick > i32::MAX as u64) {
            return self.tasks[slot].error(EOVERFLOW);
        }
        let [user, system, children_user, children_system, elapsed] = ticks.map(|tick| tick as u32);
        self.tasks[slot].frame.complete(0, elapsed, [user, system, children_user, children_system]);
    }

    pub(super) fn usage_reply(&mut self, slot: usize, who: i32) {
        let task = &mut self.tasks[slot];
        let times = task.cpu_times;
        let (user, system) = match who {
            RUSAGE_SELF => (times.user, times.system),
            RUSAGE_CHILDREN => (times.children_user, times.children_system),
            _ => return task.error(EINVAL),
        };
        task.frame.complete(0, 0, [user as u32, (user >> 32) as u32, system as u32, (system >> 32) as u32]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{A, ARCHIVE_SLOT, B, CLIENT, SERVER};

    #[test]
    fn backend_work_is_charged_to_its_waiting_client() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], true);
        kernel.reply_owner[ARCHIVE_SLOT] = Some(SERVER);
        kernel.reply_owner[SERVER] = Some(CLIENT);
        kernel.current = ARCHIVE_SLOT;
        kernel.account_dispatch(u32::MAX - 4_999);
        kernel.account_trap(5_000, true); // The low word wrapped during the slice.
        kernel.account_kernel(5_000, 15_000);
        kernel.sample_clock(30_000);
        kernel.times_reply(CLIENT);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 2, 0, 0]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[A], 3);

        kernel.sample_clock((i32::MAX as u64 + 1) * MICROS_PER_TICK);
        kernel.times_reply(CLIENT);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EOVERFLOW);
        kernel.tasks[CLIENT].cpu_times.user = u64::from(u32::MAX) + 8;
        kernel.usage_reply(CLIENT, RUSAGE_SELF);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [7, 1, 20_000, 0]);
    }

    #[test]
    fn child_cpu_time_is_reported_once_at_wait_including_the_exit_trap() {
        for parent_waiting in [false, true] {
            let mut kernel = Kernel::new();
            kernel.start(&[[0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], false);
            let child = 2;
            kernel.tasks[child].parent = 1;
            kernel.tasks[child].cpu_times.children_user = MICROS_PER_TICK;
            if parent_waiting {
                kernel.waitpid(3, 0);
            }
            kernel.current = child;
            kernel.account_dispatch(0);
            kernel.account_trap(10_000, true);
            kernel.terminate(super::super::ChildStatus::Exited(0));
            kernel.account_kernel(10_000, 20_000);
            kernel.current = CLIENT;
            if !parent_waiting {
                use dcpu32_os_abi::{P_PID, WEXITED, WNOWAIT};
                kernel.waitid(P_PID, 3, WEXITED | WNOWAIT);
                assert_eq!(kernel.tasks[CLIENT].frame.payload(), [3, dcpu32_os_abi::signal::CLD_EXITED, 0, 0]);
                kernel.times_reply(CLIENT);
                assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0; 4]);
                kernel.usage_reply(CLIENT, RUSAGE_CHILDREN);
                assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0; 4]);
                kernel.waitpid(3, 0);
            }
            assert_eq!(kernel.tasks[CLIENT].frame.payload()[0], 3);
            kernel.times_reply(CLIENT);
            assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 0, 2, 1]);
            kernel.usage_reply(CLIENT, RUSAGE_CHILDREN);
            assert_eq!(kernel.tasks[CLIENT].frame.payload(), [20_000, 0, 10_000, 0]);
            kernel.waitpid(3, 0);
            kernel.times_reply(CLIENT);
            assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 0, 2, 1]);
        }
    }
}
