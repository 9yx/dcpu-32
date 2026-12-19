//! Clock and deadline policy. The board adapter supplies the epoch and timer samples.
use super::{Context, Kernel, Receive, SignalWait, State, B, EAGAIN, EINVAL, EPERM, EX, GRAPHICS_SLOT, SERVER};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_SPORADIC};
use dcpu32_os_abi::{
    signal::{SIGALRM, SIGWAIT_INFO}, ALARM, CLOCK_MONOTONIC_US, CLOCK_SET_REALTIME_US, CLOCK_SLEEP_US,
    network_slot, process::SNAPSHOT, BOOT_GRAPHICS, FORK_CALLER, PROCESS_CPU_CLOCK, PROCESS_TIMES, RECEIVE_DEADLINE, RECEIVE_EVENT,
    sync::{NO_DEADLINE, RELEASE_WORD, WAIT_WORD, WAIT_WORD_RELEASE, WAKE_WORD},
    RECEIVE_REALTIME_DEADLINE, TIMER_CREATE, TIMER_GETOVERRUN, TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE,
};

const EINTR: u32 = 4;
const MICROS_PER_SECOND: u64 = 1_000_000;
const QUANTUM_US: u32 = 10_000;

pub(super) fn quantum_us(nice: i8) -> u32 {
    QUANTUM_US.wrapping_add_signed(-400 * i32::from(nice))
}

/// Immutable timing decision handed to a CPU before it starts running.
/// CPU time starts at user dispatch, wall time at the last clock sample.
#[derive(Clone, Copy)]
pub struct DispatchTimer {
    sample: u64,
    delay: u32,
    quantum: u32,
}

impl DispatchTimer {
    pub fn deadline(self, dispatch_at: u64) -> u64 {
        let latency = dispatch_at.wrapping_sub(self.sample);
        let budget = latency.saturating_add(u64::from(self.quantum));
        self.sample.wrapping_add(budget.min(u64::from(self.delay)))
    }
}

impl Context {
    pub fn clock_call(&self) -> bool {
        matches!(self.regs[EX], dcpu32_os_abi::cgroup::CALL | CLOCK_MONOTONIC_US..=CLOCK_SET_REALTIME_US | ALARM | PROCESS_CPU_CLOCK | PROCESS_TIMES | FORK_CALLER | SNAPSHOT)
            || (TIMER_CREATE..=TIMER_GETOVERRUN).contains(&self.regs[EX])
            || (self.regs[EX] == SCHEDULING_INFO && self.payload()[1] == SCHED_SPORADIC as u32)
            || self.timed_receive() || self.timed_signal_wait() || self.timed_word_wait()
    }

    pub fn changes_timer(&self) -> bool {
        matches!(self.regs[EX], dcpu32_os_abi::cgroup::CALL | CLOCK_SLEEP_US | CLOCK_SET_REALTIME_US | ALARM | TIMER_SET_RELATIVE | TIMER_SET_ABSOLUTE)
            || self.timed_receive() || self.timed_signal_wait() || self.timed_word_wait()
            || matches!(self.regs[EX], WAKE_WORD | RELEASE_WORD)
    }

    fn timed_receive(&self) -> bool {
        matches!(self.regs[EX], RECEIVE_EVENT | dcpu32_os_abi::process::RECEIVE_PROCESS_EVENT)
            && self.regs[B] & (RECEIVE_DEADLINE | RECEIVE_REALTIME_DEADLINE) != 0
    }

    fn timed_signal_wait(&self) -> bool {
        self.regs[EX] == SIGWAIT_INFO && self.payload()[2] == 1
    }

    fn timed_word_wait(&self) -> bool {
        self.regs[EX] == WAIT_WORD_RELEASE
            || (self.regs[EX] == WAIT_WORD && self.regs[super::C] != NO_DEADLINE)
    }
}

impl Kernel {
    pub fn init_realtime(&mut self, unix_micros: u64) {
        self.realtime = unix_micros;
        for task in &mut self.tasks[..self.slot_end] {
            task.started_realtime_us = unix_micros;
        }
    }

    pub fn sleeping(&self) -> bool {
        self.sleeping != 0 || self.timers.has_deadlines()
    }

    pub fn has_deadlines(&self) -> bool {
        self.groups.deadline(self.clock_elapsed).is_some() || self.sleeping() || self.alarming != 0
            || self.event_wait().is_some() || self.backend_waits().into_iter().any(|wait| wait.is_some())
            || self.has_sporadic()
    }

    fn event_wait(&self) -> Option<Receive> {
        match self.tasks[SERVER].state {
            State::Receiving(mode @ Receive::Events { .. })
                if self.event_deadline.is_some() || self.event_realtime_deadline.is_some() => Some(mode),
            _ => None,
        }
    }

    fn backend_waits(&self) -> [Option<(usize, u64)>; 2] {
        [
            network_slot(self.services),
            (self.services & BOOT_GRAPHICS != 0).then_some(GRAPHICS_SLOT),
        ].map(|slot| {
            let slot = slot?;
            match self.tasks[slot].state {
                State::Receiving(Receive::Until(deadline)) => Some((slot, deadline)),
                _ => None,
            }
        })
    }

    pub fn select_after_idle(&mut self, write: impl FnMut(u32, u32, &[u8]) -> Result<(), u32>) -> *mut Context {
        self.select_for_dispatch(true, &[], write)
    }

    #[inline(never)]
    pub fn sample_clock(&mut self, raw: u64) {
        let elapsed = raw.wrapping_sub(self.clock_raw);
        self.clock_elapsed = self.clock_elapsed.saturating_add(elapsed);
        self.clock_raw = raw;
        self.groups.refresh(self.clock_elapsed);
        self.realtime = self.realtime.saturating_add(elapsed);
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            let before = self.sleep_time[slot];
            if self.realtime_sleeping & (1 << slot) == 0 {
                self.sleep_time[slot] = self.sleep_time[slot].saturating_sub(elapsed);
            }
            if self.delay_for(slot) == 0 {
                if let State::WaitingSignal(SignalWait::Accept { set, info }) = self.tasks[slot].state {
                    // An alarm due no later than the wait must be seen even
                    // when one clock sample crosses both deadlines.
                    let leader = self.tasks[slot].leader_slot();
                    if self.alarming & (1 << leader) != 0 && self.alarm_time[leader] <= before {
                        self.fire_alarm(leader, sleep);
                    }
                    let past_deadline = elapsed.saturating_sub(before);
                    self.expire_timers_before_wait(
                        self.clock_elapsed.saturating_sub(past_deadline),
                        self.realtime.saturating_sub(past_deadline),
                        leader,
                        before,
                        sleep,
                    );
                    self.finish_signal_wait(slot, set, info, EAGAIN);
                } else if matches!(self.tasks[slot].state, State::WaitingWord(_)) {
                    self.finish_word_wait(slot, super::word_wait::ETIMEDOUT);
                } else {
                    self.finish_sleep(slot, 0, 0);
                }
            }
        }
        self.expire_timers(self.clock_elapsed, self.realtime, None);
        let mut alarms = self.alarming;
        while alarms != 0 {
            let slot = alarms.trailing_zeros() as usize;
            alarms &= alarms - 1;
            self.alarm_time[slot] = self.alarm_time[slot].saturating_sub(elapsed);
            if self.alarm_time[slot] == 0 {
                self.fire_alarm(slot, 0);
            }
        }
        if self.event_delay() == Some(0) {
            if let Some(mode) = self.event_wait() {
                self.receive(SERVER, mode);
            }
        }
        for (slot, deadline) in self.backend_waits().into_iter().flatten() {
            if deadline <= self.clock_elapsed {
                self.receive(slot, Receive::Until(deadline));
            }
        }
    }

    pub(super) fn waits_expiring_before(&self, mut unsampled_waits: TaskMask, deadline: u64) -> TaskMask {
        // The unvisited slots still hold their pre-sample wait durations.
        let mut expired = 0;
        while unsampled_waits != 0 {
            let slot = unsampled_waits.trailing_zeros() as usize;
            unsampled_waits &= unsampled_waits - 1;
            if self.sleep_time[slot] < deadline {
                expired |= 1 << slot;
            }
        }
        expired
    }

    fn fire_alarm(&mut self, leader: usize, unsampled_waits: TaskMask) {
        self.alarming &= !(1 << leader);
        let excluded = self.waits_expiring_before(unsampled_waits, self.alarm_time[leader]);
        self.queue_process_signal(leader, SIGALRM, excluded, super::signal::SignalOrigin::KERNEL)
            .expect("valid alarm signal");
        if self.deferred_interrupts != 0 {
            self.wake_posix_receiver();
        }
    }

    pub fn dispatch_quantum(&self) -> u32 {
        let task = &self.tasks[self.current];
        let limit = task.scheduling.dispatch_limit(task.nice);
        let thread = self.service_cpu_client(self.current).unwrap_or(self.current);
        let limit = self.tasks[thread].scheduling.limit_to_sporadic_budget(limit);
        self.cpu_timer_quantum(thread, self.group_quantum(limit))
    }

    fn dispatch_timer(&self, quantum: u32) -> DispatchTimer {
        DispatchTimer { sample: self.clock_raw, delay: self.next_delay(u32::MAX), quantum }
    }

    /// The coordinator has admitted an ordinary batch. Check ownership
    /// again before exporting a budget, without switching the queue head.
    pub fn worker_timer(&self, pid: u32, root: u32) -> Option<DispatchTimer> {
        let slot = super::task_slot(pid)?;
        if !self.owns_trap(pid, root) || self.is_service(slot) || !self.eligible(slot)
            || self.groups.timed() || self.has_sporadic() || self.realtime_candidates() != 0 {
            return None;
        }
        let task = &self.tasks[slot];
        let limit = task.scheduling.dispatch_limit(task.nice);
        Some(self.dispatch_timer(self.cpu_timer_quantum(slot, limit)))
    }

    /// CPU budget starts at dispatch. Wall-clock waits still count from
    /// the last sample, including time spent handling the previous trap.
    pub fn timer_deadline(&self, dispatch_at: u64) -> u64 {
        self.dispatch_timer(self.dispatch_quantum()).deadline(dispatch_at)
    }

    /// No running thread needs a quantum in idle. Bound the interval to
    /// the same 32-bit microsecond range as the active timer.
    pub fn idle_deadline(&self) -> u64 {
        self.clock_raw.wrapping_add(u64::from(self.next_delay(u32::MAX)))
    }

    pub fn timer_delay(&self) -> u32 {
        self.next_delay(self.dispatch_quantum())
    }

    fn next_delay(&self, limit: u32) -> u32 {
        let mut delay = u64::from(limit);
        if let Some(replenishment) = self.sporadic_delay() {
            delay = delay.min(replenishment);
        }
        if let Some(deadline)=self.groups.deadline(self.clock_elapsed){delay=delay.min(deadline)}
        let mut sleep = self.sleeping;
        while sleep != 0 {
            let slot = sleep.trailing_zeros() as usize;
            sleep &= sleep - 1;
            delay = delay.min(self.delay_for(slot));
        }
        let mut alarms = self.alarming;
        while alarms != 0 {
            let slot = alarms.trailing_zeros() as usize;
            alarms &= alarms - 1;
            delay = delay.min(self.alarm_time[slot]);
        }
        if let Some(event_delay) = self.event_delay() {
            delay = delay.min(event_delay);
        }
        for (_, deadline) in self.backend_waits().into_iter().flatten() {
            delay = delay.min(deadline.saturating_sub(self.clock_elapsed));
        }
        self.timers.delay(self.clock_elapsed, self.realtime, delay) as u32
    }

    fn event_delay(&self) -> Option<u64> {
        self.event_wait()?;
        let monotonic = self.event_deadline.map(|deadline| deadline.saturating_sub(self.clock_elapsed));
        monotonic.into_iter()
            .chain(self.event_realtime_deadline.map(|deadline| deadline.saturating_sub(self.realtime)))
            .min()
    }

    fn delay_for(&self, slot: usize) -> u64 {
        let target = self.sleep_time[slot];
        if self.realtime_sleeping & (1 << slot) != 0 {
            target.saturating_sub(self.realtime)
        } else {
            target
        }
    }

    pub(super) fn clock_reply(&mut self, slot: usize, now: u64) {
        self.tasks[slot].frame.complete(0, 0, [now as u32, (now >> 32) as u32, 0, 0]);
    }

    pub(super) fn realtime_change_reply(&mut self, slot: usize) {
        let (before, after) = self.last_realtime_change.unwrap_or_default();
        self.tasks[slot].frame.complete(0, u32::from(self.last_realtime_change.is_some()), [
            before as u32, (before >> 32) as u32, after as u32, (after >> 32) as u32,
        ]);
    }

    pub(super) fn set_realtime(&mut self, slot: usize, lo: u32, hi: u32) {
        if !self.tasks[slot].capable(dcpu32_os_abi::capability::SYS_TIME) {
            return self.tasks[slot].error(EPERM);
        }
        let next = u64::from(lo) | (u64::from(hi) << 32);
        if self.realtime != next {
            self.last_realtime_change = Some((self.realtime, next));
            self.realtime = next;
            self.realtime_generation = self.realtime_generation.wrapping_add(1);
            self.realtime_step_pending = true;
            self.wake_posix_receiver();
        }
        self.sample_clock(self.clock_raw);
        self.tasks[slot].frame.complete(0, 0, [0; 4]);
    }

    pub(super) fn set_alarm(&mut self, slot: usize, seconds: u32) {
        let leader = self.tasks[slot].leader_slot();
        let bit = 1 << leader;
        let previous = if self.alarming & bit == 0 {
            0
        } else {
            self.alarm_time[leader].div_ceil(MICROS_PER_SECOND) as u32
        };
        if seconds == 0 {
            self.alarming &= !bit;
        } else {
            self.alarming |= bit;
            self.alarm_time[leader] = u64::from(seconds) * MICROS_PER_SECOND;
        }
        self.tasks[slot].frame.complete(0, 0, [previous, 0, 0, 0]);
    }

    pub(super) fn sleep(&mut self, slot: usize, flags: u32, lo: u32, hi: u32) {
        if self.take_cancellation(slot) {
            return self.tasks[slot].error(dcpu32_os_abi::process::CANCEL_PENDING);
        }
        let value = u64::from(lo) | (u64::from(hi) << 32);
        let duration = match flags {
            0 => value,
            1 => value.saturating_sub(self.clock_elapsed),
            2 => value.saturating_sub(self.realtime),
            _ => return self.tasks[slot].error(EINVAL),
        };
        if duration == 0 {
            self.tasks[slot].frame.complete(0, 0, [0; 4]);
            return;
        }
        let delay = if flags == 2 {
            self.realtime_sleeping |= 1 << slot;
            value
        } else {
            duration
        };
        self.start_delay(slot, delay);
        self.tasks[slot].state = State::Sleeping;
    }

    pub(super) fn start_delay(&mut self, slot: usize, value: u64) {
        self.sleeping |= 1 << slot;
        self.sleep_time[slot] = value;
    }

    pub(super) fn clear_delay(&mut self, slot: usize) {
        self.sleeping &= !(1 << slot);
        self.realtime_sleeping &= !(1 << slot);
    }

    pub(super) fn interrupt_sleep(&mut self, slot: usize) {
        let remaining = self.delay_for(slot);
        self.finish_sleep(slot, EINTR, remaining);
    }

    fn finish_sleep(&mut self, slot: usize, errno: u32, remaining: u64) {
        self.clear_delay(slot);
        let status = if errno == 0 { 0 } else { u32::MAX };
        let task = &mut self.tasks[slot];
        task.frame.complete(status, 0, [errno, remaining as u32, (remaining >> 32) as u32, 0]);
        task.state = State::Ready;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dcpu32_os_abi::signal::{signal_bit, SIG_BLOCK, SIGMASK, SI_KERNEL};

    #[test]
    fn workers_share_one_alarm_and_receivers_are_selected_at_its_deadline() {
        let set = signal_bit(SIGALRM).unwrap();
        let mut kernel = Kernel::new();
        kernel.start(&[
            [0x2000, 0x400000, 0xa000], [0x3000, 0x400000, 0xb000],
            [0x2000, 0x400000, 0xc000], [0x2000, 0x400000, 0xd000],
        ], 0);
        let (leader, later, earlier) = (0, 2, 3);
        for slot in [leader, later, earlier] {
            kernel.tasks[slot].process_id = kernel.tasks[leader].pid;
            kernel.current = slot;
            kernel.signal_call(SIGMASK, SIG_BLOCK, [set, 1, 0, 0]);
        }
        kernel.set_alarm(later, 2);
        kernel.set_alarm(earlier, 1);
        assert_eq!(kernel.tasks[earlier].frame.payload()[0], 2);
        assert_eq!(kernel.alarming, 1 << leader);

        // Visit the later deadline first when one sample crosses both waits.
        kernel.wait_for_pending_signal(later, set, true, Ok(Some(1_000_001)));
        kernel.wait_for_pending_signal(earlier, set, true, Ok(Some(999_999)));
        kernel.sample_clock(1_000_010);
        assert_eq!(kernel.tasks[later].frame.payload(), [SIGALRM as u32, SI_KERNEL as u32, 0, 0]);
        assert_eq!(kernel.tasks[earlier].frame.payload()[0], EAGAIN);
        assert_eq!(kernel.alarming, 0);
        assert_eq!(kernel.sleeping, 0);
    }

    #[test]
    fn one_clock_sample_resolves_signal_and_timeout_in_deadline_order() {
        let set = signal_bit(SIGALRM).unwrap();
        for (duration, signal_first) in [(999_999, false), (1_000_000, true), (1_000_001, true)] {
            let mut kernel = Kernel::new();
            kernel.start(&[[0x2000, 0x400000, 0xa000], [0x3000, 0x400000, 0xb000]], 0);
            let slot = kernel.current;
            kernel.signal_call(SIGMASK, SIG_BLOCK, [set, 1, 0, 0]);
            kernel.set_alarm(slot, 1);
            kernel.wait_for_pending_signal(slot, set, true, Ok(Some(duration)));
            kernel.sample_clock(1_000_010);
            let task = &kernel.tasks[slot];
            assert_eq!(task.state, State::Ready);
            assert_eq!(kernel.sleeping, 0);
            if !signal_first {
                assert_eq!(task.frame.regs[EX], u32::MAX);
                assert_eq!(task.frame.payload()[0], EAGAIN);
                kernel.wait_for_pending_signal(slot, set, true, Ok(Some(0)));
            }
            let frame = kernel.tasks[slot].frame;
            assert_eq!(frame.regs[EX], 0);
            assert_eq!(frame.payload(), [SIGALRM as u32, SI_KERNEL as u32, 0, 0]);
            kernel.wait_for_pending_signal(slot, set, true, Ok(Some(0)));
            assert_eq!(kernel.tasks[slot].frame.payload()[0], EAGAIN);
        }
    }
}
