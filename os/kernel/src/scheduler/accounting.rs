//! CPU accounting uses board samples supplied at trap and dispatch boundaries.
use super::{process::visible_to, Kernel, State};
use dcpu32_os_abi::{signal::{SIGKILL, SIGXCPU}, CLK_TCK, CPU_CLOCK_THREAD, CPU_LIMIT_SET, RLIM_INFINITY, RUSAGE_CHILDREN, RUSAGE_SELF};

const EPERM: u32 = 1;
const ESRCH: u32 = 3;
const EINVAL: u32 = 22;
const EOVERFLOW: u32 = 75;
const MICROS_PER_TICK: u64 = 1_000_000 / CLK_TCK as u64;

#[derive(Clone, Copy)]
pub(super) struct CpuTimes {
    user: u64,
    system: u64,
    children_user: u64,
    children_system: u64,
    minor_faults: u32,
    child_minor_faults: u32,
    limit: CpuLimit,
}

impl CpuTimes {
    pub const ZERO: Self = Self {
        user: 0, system: 0, children_user: 0, children_system: 0,
        minor_faults: 0, child_minor_faults: 0,
        limit: CpuLimit { soft: RLIM_INFINITY, hard: RLIM_INFINITY, warned: false },
    };

    pub fn forked(self) -> Self {
        Self { limit: CpuLimit { warned: false, ..self.limit }, ..Self::ZERO }
    }

    pub(super) fn counters(self) -> [u64; 4] {
        [self.user, self.system, self.children_user, self.children_system]
    }

    pub(super) fn faults(self) -> [u32; 2] {
        [self.minor_faults, self.child_minor_faults]
    }

    pub(super) fn limit_quantum(&self, quantum: u32) -> u32 {
        let seconds = if self.limit.warned { self.limit.hard } else { self.limit.soft };
        if seconds == RLIM_INFINITY { return quantum; }
        let deadline = u64::from(seconds) * 1_000_000;
        // Already crossed limits are enforced at the trap boundary. Keep
        // a service running long enough to finish a pending client reply.
        match deadline.checked_sub(self.total_us()) {
            Some(left) if left > 0 => left.min(u64::from(quantum)) as u32,
            _ => quantum,
        }
    }

    pub(super) fn total_us(self) -> u64 {
        self.user.saturating_add(self.system)
    }

    pub(super) fn has_cpu_limit(&self) -> bool {
        self.limit.soft != RLIM_INFINITY
    }
}

#[derive(Clone, Copy)]
struct CpuLimit {
    soft: u32,
    hard: u32,
    warned: bool,
}

#[derive(Clone, Copy)]
pub(super) enum SystemCharge {
    UserSlice(usize),
    Process { leader: usize, thread: usize, charge_thread_clock: bool, sporadic_user_us: Option<u32> },
    ReapedChildOf(usize),
}

impl Kernel {
    pub fn account_minor_fault(&mut self) {
        let leader = self.tasks[self.current].leader_slot();
        let times = &mut self.tasks[leader].cpu_times;
        times.minor_faults = times.minor_faults.saturating_add(1);
    }

    // The hardware timer interrupts user dispatch after at most one quantum.
    // Each boundary interval is shorter than one wrap of the low timer word.
    pub fn account_dispatch(&mut self, now: u32) {
        self.dispatched_at = now;
    }

    /// Resolve service CPU to the client of the POSIX server or its backend.
    pub(super) fn service_client(&self, running: usize) -> Option<usize> {
        self.calls.owner(running).map(|owner| self.calls.owner(owner).unwrap_or(owner))
    }

    pub fn account_trap(&mut self, now: u32, syscall: bool) {
        self.begin_trap(Some(now.wrapping_sub(self.dispatched_at)), syscall);
    }

    /// The coordinator already charged both workers when they joined.
    /// Only kernel work starts here, even for a delayed peer return.
    pub fn account_joined_trap(&mut self, syscall: bool) {
        self.begin_trap(None, syscall);
    }

    pub(super) fn charge_execution(&mut self, running: usize, thread: usize, service: bool,
                                    user_us: u32, defer_sporadic: bool) {
        let elapsed = u64::from(user_us);
        self.charge_slice(running, user_us);
        if !defer_sporadic { self.charge_sporadic(thread, elapsed); }
        self.charge_totals(thread, service, elapsed);
    }

    pub(super) fn charge_totals(&mut self, thread: usize, service: bool, elapsed: u64) {
        let bill = self.tasks[thread].leader_slot();
        self.groups.charge(self.tasks[bill].cgroup, elapsed);
        self.tasks[thread].thread_cpu_us = self.tasks[thread].thread_cpu_us.saturating_add(elapsed);
        let times = &mut self.tasks[bill].cpu_times;
        let charged = if service { &mut times.system } else { &mut times.user };
        *charged = charged.saturating_add(elapsed);
    }

    fn begin_trap(&mut self, elapsed: Option<u32>, syscall: bool) {
        let running = self.current;
        // POSIX and its backend can both serve the same client.
        let client = self.service_cpu_client(running);
        let thread = client.unwrap_or(running);
        let bill = self.tasks[thread].leader_slot();
        let defer_sporadic = syscall && self.tasks[thread].scheduling.has_active_sporadic_budget();
        if let Some(user_us) = elapsed {
            self.charge_execution(running, thread, client.is_some(), user_us, defer_sporadic);
        }
        if syscall {
            self.tasks[running].scheduling.end_ordinary_slice();
            // The first syscall after a cooperative slice can itself be
            // sigtimedwait. Publish user-time expirations before it polls.
            if self.timers.has_cpu_deadlines(bill) {
                self.expire_cpu_timers(bill);
            }
        }
        let times = &self.tasks[bill].cpu_times;
        self.system_charge = if syscall {
            Some(SystemCharge::Process {
                leader: bill,
                thread,
                charge_thread_clock: true,
                sporadic_user_us: defer_sporadic.then_some(elapsed.unwrap_or(0)),
            })
        } else if times.limit.soft != RLIM_INFINITY || self.timers.has_cpu_deadlines(bill) {
            Some(SystemCharge::UserSlice(bill))
        } else {
            None
        };
    }

    pub fn has_sporadic_syscall_charge(&self) -> bool {
        matches!(self.system_charge, Some(SystemCharge::Process { sporadic_user_us: Some(_), .. }))
    }

    pub(super) fn discard_replaced_sporadic_charge(&mut self, slot: usize) {
        if let Some(SystemCharge::Process { thread, sporadic_user_us, .. }) = &mut self.system_charge {
            if *thread == slot {
                *sporadic_user_us = None;
            }
        }
    }

    pub(super) fn reset_exec_thread_clock(&mut self, slot: usize) {
        self.tasks[slot].thread_cpu_us = 0;
        // The reply trap still belongs to the old image. Its process CPU
        // time and any active scheduling budget must still be charged.
        if let Some(SystemCharge::Process { thread, charge_thread_clock, .. }) = &mut self.system_charge {
            if *thread == slot {
                *charge_thread_clock = false;
            }
        }
    }

    pub fn account_kernel(&mut self, entered: u32, now: u64) {
        let Some(charge) = self.system_charge.take() else {
            return;
        };
        let elapsed = u64::from((now as u32).wrapping_sub(entered));
        let sporadic = if let SystemCharge::Process { thread, charge_thread_clock, sporadic_user_us, .. } = charge {
            let task = &mut self.tasks[thread];
            if charge_thread_clock && task.thread_alive() {
                task.thread_cpu_us = task.thread_cpu_us.saturating_add(elapsed);
            }
            sporadic_user_us.map(|user_us| (thread, u64::from(user_us) + elapsed))
        } else {
            None
        };
        let (slot, system, charge_child) = match charge {
            SystemCharge::UserSlice(slot) => (slot, false, false),
            SystemCharge::Process { leader, .. } => (leader, true, false),
            SystemCharge::ReapedChildOf(slot) => (slot, true, true),
        };
        if system{self.groups.charge(self.tasks[slot].cgroup,elapsed);}
        let task = &mut self.tasks[slot];
        if system && task.state != State::Dead {
            let time = &mut task.cpu_times;
            let charged = if charge_child { &mut time.children_system } else { &mut time.system };
            *charged = charged.saturating_add(elapsed);
        }
        if let Some((thread, executed)) = sporadic {
            self.finish_sporadic_syscall(thread, executed, now);
        }
        if !charge_child && self.tasks[slot].alive() {
            if self.tasks[slot].cpu_times.limit.soft != RLIM_INFINITY {
                self.check_cpu_limit(slot);
            }
            if self.timers.has_cpu_deadlines(slot) {
                self.expire_cpu_timers(slot);
                if !self.tasks[self.current].runnable() {
                    self.rotate();
                }
            }
        }
    }

    fn check_cpu_limit(&mut self, slot: usize) {
        let times = &mut self.tasks[slot].cpu_times;
        let limit = &mut times.limit;
        let used = times.user.saturating_add(times.system);
        let notify = !limit.warned && used >= u64::from(limit.soft) * 1_000_000;
        let kill = limit.hard != RLIM_INFINITY && used >= u64::from(limit.hard) * 1_000_000;
        if !notify && !kill {
            return;
        }
        if notify {
            limit.warned = true;
            self.queue_signal(slot, SIGXCPU).expect("SIGXCPU is valid");
        }
        if kill {
            let process = self.tasks[slot].pid;
            let target = if self.tasks[slot].runnable() { slot } else {
                self.tasks[..self.slot_end].iter().position(|t| t.process_id == process && t.runnable()).unwrap_or(slot)
            };
            self.queue_signal(target, SIGKILL).expect("SIGKILL is valid");
        }
        if !self.tasks[self.current].runnable() {
            self.rotate();
        }
    }

    pub(super) fn cpu_limit_call(&mut self, slot: usize, op: u32, soft: u32, hard: u32) {
        let owner = self.tasks[slot].leader_slot();
        let limit = self.tasks[owner].cpu_times.limit;
        if op == CPU_LIMIT_SET {
            if soft > hard {
                return self.tasks[slot].error(EINVAL);
            }
            if hard > limit.hard && !self.tasks[slot].capable(dcpu32_os_abi::capability::SYS_RESOURCE) {
                return self.tasks[slot].error(EPERM);
            }
            self.tasks[owner].cpu_times.limit = CpuLimit { soft, hard, warned: soft == limit.soft && limit.warned };
        }
        let limit = self.tasks[owner].cpu_times.limit;
        self.tasks[slot].frame.complete(0, 0, [limit.soft, limit.hard, 0, 0]);
    }

    pub(super) fn account_reap(&mut self, parent: usize, child: usize) {
        let parent = self.tasks[parent].leader_slot();
        let child_times = self.tasks[child].cpu_times;
        let parent_times = &mut self.tasks[parent].cpu_times;
        parent_times.child_minor_faults = parent_times.child_minor_faults
            .saturating_add(child_times.minor_faults).saturating_add(child_times.child_minor_faults);
        parent_times.children_user = parent_times.children_user
            .saturating_add(child_times.user).saturating_add(child_times.children_user);
        parent_times.children_system = parent_times.children_system
            .saturating_add(child_times.system).saturating_add(child_times.children_system);
        if matches!(self.system_charge, Some(SystemCharge::Process { leader: slot, .. } | SystemCharge::ReapedChildOf(slot)) if slot == child) {
            self.system_charge = Some(SystemCharge::ReapedChildOf(parent));
        }
    }

    pub(super) fn times_reply(&mut self, slot: usize) {
        let times = self.tasks[self.tasks[slot].leader_slot()].cpu_times;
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
        let times = self.tasks[self.tasks[slot].leader_slot()].cpu_times;
        let task = &mut self.tasks[slot];
        let (user, system) = match who {
            RUSAGE_SELF => (times.user, times.system),
            RUSAGE_CHILDREN => (times.children_user, times.children_system),
            _ => return task.error(EINVAL),
        };
        task.frame.complete(0, 0, [user as u32, (user >> 32) as u32, system as u32, (system >> 32) as u32]);
    }

    pub(super) fn cpu_clock_target(&self, caller: usize, pid: u32) -> Result<usize, u32> {
        let target = if pid == 0 { self.tasks[caller].leader_slot() } else { self.visible_process_slot(caller, pid).ok_or(ESRCH)? };
        if !visible_to(&self.tasks[target], &self.tasks[caller]) {
            return Err(EPERM);
        }
        Ok(target)
    }

    pub(super) fn cpu_clock_reply(&mut self, caller: usize, id: u32, kind: u32) {
        let target = match kind {
            0 => self.cpu_clock_target(caller, id),
            CPU_CLOCK_THREAD if id == 0 => Ok(caller),
            CPU_CLOCK_THREAD => self.join_target(caller, id).and_then(|slot| {
                self.tasks[slot].thread_alive().then_some(slot).ok_or(ESRCH)
            }),
            _ => Err(EINVAL),
        };
        let target = match target {
            Ok(target) => target,
            Err(error) => return self.tasks[caller].error(error),
        };
        let task = &self.tasks[target];
        let id = if kind == CPU_CLOCK_THREAD { task.pid } else { self.visible_process_id(caller, task.pid) };
        let micros = if kind == CPU_CLOCK_THREAD { task.thread_cpu_us } else { task.cpu_times.total_us() };
        self.tasks[caller].frame.complete(0, 0, [micros as u32, (micros >> 32) as u32, id, 0]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{A, ARCHIVE_SLOT, B, CLIENT, SERVER};
    use dcpu32_os_abi::signal::{signal_bit, SIGMASK, SIGPENDING, SIG_BLOCK};

    #[test]
    fn joined_workers_charge_overlapping_intervals_before_either_trap() {
        let mut k = Kernel::new();
        k.start(&[[0,0,0], [1,0,0], [2,0,0], [3,0,0]], 0);
        k.current = 2;
        k.account_dispatch(100);
        // CPU 1 ran [110, 150), CPU 4 ran [120, 200). Both workers
        // detached before the coordinator saw the first trap at 300.
        let (_, mut first) = k.prepare_worker(3, 2).unwrap();
        let (_, mut second) = k.prepare_worker(4, 3).unwrap();
        first.finish(150 - 110, false);
        second.finish(200 - 120, false);
        assert!(k.commit_worker(3, 2, 1, second).is_none());
        k.commit_worker(4, 3, 4, second).unwrap();
        k.commit_worker(3, 2, 1, first).unwrap();
        assert_eq!(k.tasks[2].thread_cpu_us, 40);
        assert_eq!(k.tasks[3].thread_cpu_us, 80);
        k.account_joined_trap(true);
        k.account_kernel(300, 307);
        k.current = 3;
        k.account_dispatch(500);
        k.account_joined_trap(true);
        k.account_kernel(510, 513);
        for (slot, user, system) in [(2, 40, 7), (3, 80, 3)] {
            assert_eq!(k.tasks[slot].cpu_times.counters(), [user, system, 0, 0]);
            assert_eq!(k.tasks[slot].thread_cpu_us, user + system);
        }
    }

    #[test]
    fn limits_include_backend_cpu_and_changing_soft_limit_cannot_delay_hard_limit() {
        let mut kernel = Kernel::new();
        kernel.start(
            &[[0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0], [0x5000, 0, 0]],
            dcpu32_os_abi::BOOT_ARCHIVE,
        );
        kernel.cpu_limit_call(CLIENT, CPU_LIMIT_SET, 1, 2);
        let soft_bit = signal_bit(SIGXCPU).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [soft_bit, 1, 0, 0]);
        kernel.calls.bind(ARCHIVE_SLOT, SERVER);
        kernel.calls.bind(SERVER, CLIENT);
        kernel.current = ARCHIVE_SLOT;
        kernel.account_dispatch(0);
        kernel.account_trap(999_999, true);
        assert_eq!(kernel.timer_delay(), 1);
        kernel.current = CLIENT;
        kernel.signal_call(SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 0);
        kernel.account_kernel(999_999, 1_000_000);
        kernel.signal_call(SIGPENDING, 0, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], soft_bit);

        assert_eq!(kernel.timer_delay(), 10_000);
        kernel.cpu_limit_call(CLIENT, CPU_LIMIT_SET, 0, 2);
        kernel.current = ARCHIVE_SLOT;
        kernel.account_dispatch(1_000_000);
        kernel.account_trap(2_000_000, false);
        kernel.account_kernel(2_000_000, 2_000_000);
        kernel.tasks[CLIENT].parent = 4;
        kernel.current = CLIENT;
        kernel.selected(|_, _, _| unreachable!());
        assert_eq!(kernel.tasks[CLIENT].state, State::Zombie(super::super::ChildStatus::Killed(SIGKILL)));
    }

    #[test]
    fn backend_work_is_charged_to_its_waiting_client() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], dcpu32_os_abi::BOOT_ARCHIVE);
        kernel.calls.bind(ARCHIVE_SLOT, SERVER);
        kernel.calls.bind(SERVER, CLIENT);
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
            kernel.start(&[[0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], 0);
            let child = 2;
            kernel.tasks[child].parent = 1;
            kernel.tasks[child].cpu_times.children_user = MICROS_PER_TICK;
            kernel.tasks[child].cpu_times.child_minor_faults = 2;
            if parent_waiting {
                kernel.waitpid(3, 0);
            }
            kernel.current = child;
            kernel.account_minor_fault();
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
                assert_eq!(kernel.tasks[CLIENT].cpu_times.faults(), [0, 0]);
                kernel.waitpid(3, 0);
            }
            assert_eq!(kernel.tasks[CLIENT].cpu_times.faults(), [0, 3]);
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
