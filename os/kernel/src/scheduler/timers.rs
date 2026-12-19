//! Process timers driven by wall clocks or by charged process and thread CPU time.
use super::{signal::SignalOrigin, task_slot, Kernel, State, EAGAIN, EINVAL, ESRCH, MAX_TASKS};
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::signal::{signal_bit, SIGALRM, SI_TIMER};
use dcpu32_os_abi::{
    CLOCK_PROCESS_CPUTIME_ID, CLOCK_THREAD_CPUTIME_ID, SIGEV_DEFAULT, SIGEV_NONE, SIGEV_SIGNAL,
    SIGEV_THREAD, TIMER_CREATE, TIMER_DELETE, TIMER_GETOVERRUN, TIMER_GETTIME, TIMER_MAX,
    TIMER_SET_ABSOLUTE, TIMER_SET_RELATIVE, TIMER_WAIT,
};

const SYSTEM_TIMERS: usize = 64;
const ENOTSUP: u32 = 95;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Clock {
    Monotonic,
    Realtime,
    Cpu,
    ThreadCpu(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    None,
    Signal { number: i32, value: u32 },
    Thread,
}

impl Clock {
    fn is_cpu(self) -> bool {
        matches!(self, Self::Cpu | Self::ThreadCpu(_))
    }
}

#[derive(Clone, Copy)]
struct Timer {
    id: u32,
    owner: usize,
    clock: Clock,
    absolute_realtime: bool,
    notice: Notice,
    thread_pending: bool,
    deadline: u64,
    period: u64,
    pending_overruns: u64,
    last_overruns: u32,
}

impl Timer {
    const EMPTY: Self = Self {
        id: 0, owner: 0, clock: Clock::Monotonic, absolute_realtime: false,
        notice: Notice::None, thread_pending: false,
        deadline: 0, period: 0, pending_overruns: 0, last_overruns: 0,
    };

    fn time(self, monotonic: u64, realtime: u64, cpu: u64) -> u64 {
        match self.clock {
            Clock::Cpu | Clock::ThreadCpu(_) => cpu,
            Clock::Realtime if self.absolute_realtime => realtime,
            _ => monotonic,
        }
    }

    fn remaining(self, monotonic: u64, realtime: u64, cpu: u64) -> u64 {
        self.deadline.saturating_sub(self.time(monotonic, realtime, cpu))
    }

    fn advance(&mut self, now: u64) -> u64 {
        if self.period == 0 {
            self.deadline = 0;
            return 1;
        }
        let late = now - self.deadline;
        self.deadline = now.checked_add(self.period - late % self.period).unwrap_or(0);
        (late / self.period).saturating_add(1)
    }
}

pub(super) struct Timers {
    entries: [Timer; SYSTEM_TIMERS],
    next_id: u32,
    armed: u64,
    cpu_armed: u64,
    owned: [u64; MAX_TASKS],
    thread_cursor: [u8; MAX_TASKS],
}

impl Timers {
    pub(super) const EMPTY: Self = Self {
        entries: [Timer::EMPTY; SYSTEM_TIMERS], next_id: 0, armed: 0, cpu_armed: 0, owned: [0; MAX_TASKS],
        thread_cursor: [0; MAX_TASKS],
    };

    fn index(&self, owner: usize, id: u32) -> Result<usize, u32> {
        if id == 0 {
            return Err(EINVAL);
        }
        let mut owned = self.owned[owner];
        while owned != 0 {
            let index = owned.trailing_zeros() as usize;
            if self.entries[index].id == id {
                return Ok(index);
            }
            owned &= owned - 1;
        }
        Err(EINVAL)
    }

    fn thread_timers(&self, owner: usize) -> u64 {
        let mut owned = self.owned[owner];
        let mut timers = 0;
        while owned != 0 {
            let index = owned.trailing_zeros() as usize;
            owned &= owned - 1;
            if self.entries[index].notice == Notice::Thread {
                timers |= 1 << index;
            }
        }
        timers
    }

    fn create(&mut self, owner: usize, clock: Clock, [notify, signal, value, _]: [u32; 4]) -> Result<u32, u32> {
        if self.owned[owner].count_ones() as usize >= TIMER_MAX {
            return Err(EAGAIN);
        }
        let id = self.next_id.checked_add(1).ok_or(EAGAIN)?;
        let notice = match notify {
            SIGEV_NONE => Notice::None,
            SIGEV_DEFAULT => Notice::Signal { number: SIGALRM, value: id },
            SIGEV_SIGNAL if signal_bit(signal as i32).is_some() => Notice::Signal { number: signal as i32, value },
            SIGEV_THREAD => Notice::Thread,
            _ => return Err(EINVAL),
        };
        let index = self.entries.iter().position(|timer| timer.id == 0).ok_or(EAGAIN)?;
        self.entries[index] = Timer { id, owner, clock, notice, ..Timer::EMPTY };
        self.owned[owner] |= 1 << index;
        self.next_id = id;
        Ok(id)
    }

    fn remove(&mut self, index: usize) {
        self.owned[self.entries[index].owner] &= !(1 << index);
        self.entries[index].id = 0;
        self.disarm(index);
    }

    fn disarm(&mut self, index: usize) {
        self.armed &= !(1 << index);
        self.cpu_armed &= !(1 << index);
    }

    pub(super) fn has_deadlines(&self) -> bool {
        self.armed != 0
    }

    pub(super) fn has_cpu_deadlines(&self, owner: usize) -> bool {
        self.cpu_armed & self.owned[owner] != 0
    }

    pub(super) fn delay(&self, monotonic: u64, realtime: u64, mut delay: u64) -> u64 {
        let mut armed = self.armed;
        while armed != 0 {
            let index = armed.trailing_zeros() as usize;
            armed &= armed - 1;
            delay = delay.min(self.entries[index].remaining(monotonic, realtime, 0));
        }
        delay
    }
}

impl Kernel {
    fn timer_clock(&self, caller: usize, clock: i32) -> Result<Clock, u32> {
        let owner = self.tasks[caller].leader_slot();
        match clock {
            0 => Ok(Clock::Realtime),
            1 => Ok(Clock::Monotonic),
            CLOCK_PROCESS_CPUTIME_ID => Ok(Clock::Cpu),
            clock if clock < 0 => {
                let target = self.cpu_clock_target(caller, clock.unsigned_abs())
                    .map_err(|error| if error == ESRCH { EINVAL } else { error })?;
                if target == owner { Ok(Clock::Cpu) } else { Err(ENOTSUP) }
            }
            CLOCK_THREAD_CPUTIME_ID => Ok(Clock::ThreadCpu(self.tasks[caller].pid)),
            clock if clock > CLOCK_THREAD_CPUTIME_ID => {
                let id = (clock - CLOCK_THREAD_CPUTIME_ID) as u32;
                let slot = self.join_target(caller, id).map_err(|_| EINVAL)?;
                self.tasks[slot].thread_alive().then_some(Clock::ThreadCpu(id)).ok_or(EINVAL)
            }
            _ => Err(EINVAL),
        }
    }

    /// Only clocks charged by this dispatch can advance. A pending
    /// notification coalesces overruns at the next accounting boundary.
    pub(super) fn cpu_timer_quantum(&self, thread: usize, limit: u32) -> u32 {
        let task = &self.tasks[thread];
        if !task.thread_alive() { return limit; }
        let owner = task.leader_slot();
        let process = &self.tasks[owner];
        let mut left = process.cpu_times.limit_quantum(limit);
        let mut armed = self.timers.cpu_armed & self.timers.owned[owner];
        while armed != 0 {
            let timer = self.timers.entries[armed.trailing_zeros() as usize];
            armed &= armed - 1;
            let used = match timer.clock {
                Clock::Cpu => process.cpu_times.total_us(),
                Clock::ThreadCpu(pid) if pid == task.pid => task.thread_cpu_us,
                _ => continue,
            };
            if timer.notice == Notice::None || timer.thread_pending { continue; }
            let remaining = timer.deadline.saturating_sub(used).max(1);
            if remaining < u64::from(left) && !self.timer_signal_pending(owner, timer.id) {
                left = remaining as u32;
            }
        }
        left
    }

    fn timer_signal_pending(&self, owner: usize, id: u32) -> bool {
        self.tasks[..self.slot_end].iter().any(|task|
            task.process_id == self.tasks[owner].process_id && task.thread_alive() && task.signals.has_timer(id))
    }

    fn timer_cpu_time(&self, timer: Timer) -> Option<u64> {
        match timer.clock {
            Clock::Cpu => Some(self.tasks[timer.owner].cpu_times.total_us()),
            Clock::ThreadCpu(id) => {
                let task = &self.tasks[task_slot(id)?];
                (task.pid == id && task.thread_alive()).then_some(task.thread_cpu_us)
            }
            _ => Some(0),
        }
    }

    pub(super) fn timer_call(&mut self, caller: usize, op: u32, selector: u32, words: [u32; 4]) {
        let owner = self.tasks[caller].leader_slot();
        if self.timers.has_cpu_deadlines(owner) {
            self.expire_cpu_timers(owner);
        }
        if op == TIMER_WAIT {
            return self.wait_timer(caller, owner, selector);
        }
        let result = if op == TIMER_CREATE {
            self.timer_clock(caller, selector as i32)
                .and_then(|clock| self.timers.create(owner, clock, words))
                .map(|id| [id, 0, 0, 0])
        } else {
            self.timers.index(owner, selector).and_then(|index| self.update_timer(owner, index, op, words))
        };
        match result {
            Ok(words) => self.tasks[caller].frame.complete(0, 0, words),
            Err(errno) => self.tasks[caller].error(errno),
        }
    }

    fn timer_waiter(&self, owner: usize, id: u32) -> Option<usize> {
        let process = self.tasks[owner].pid;
        self.tasks[..self.slot_end].iter().position(|task| {
            task.process_id == process && task.state == State::WaitingTimer(id)
        })
    }

    fn wait_timer(&mut self, caller: usize, owner: usize, id: u32) {
        let timers = if id == 0 {
            self.timers.thread_timers(owner)
        } else {
            match self.timers.index(owner, id) {
                Ok(index) if self.timers.entries[index].notice == Notice::Thread => 1 << index,
                _ => 0,
            }
        };
        if timers == 0 || self.timer_waiter(owner, id).is_some() {
            return self.tasks[caller].error(EINVAL);
        }
        let cursor = self.timers.thread_cursor[owner] as u32;
        let mut candidates = timers.rotate_right(cursor);
        while candidates != 0 {
            let index = ((candidates.trailing_zeros() + cursor) as usize) % SYSTEM_TIMERS;
            candidates &= candidates - 1;
            if self.timers.entries[index].thread_pending {
                return self.deliver_thread_timer(index, caller);
            }
        }
        self.tasks[caller].state = State::WaitingTimer(id);
    }

    fn deliver_thread_timer(&mut self, index: usize, caller: usize) {
        let timer = &mut self.timers.entries[index];
        timer.thread_pending = false;
        timer.last_overruns = timer.pending_overruns.min(i32::MAX as u64) as u32;
        self.timers.thread_cursor[timer.owner] = ((index + 1) % SYSTEM_TIMERS) as u8;
        self.tasks[caller].frame.complete(0, 0, [timer.id, 0, 0, 0]);
        self.tasks[caller].state = State::Ready;
    }

    fn remove_timer(&mut self, owner: usize, index: usize) {
        let id = self.timers.entries[index].id;
        self.timers.remove(index);
        self.discard_timer_signal(owner, id);
        if let Some(waiter) = self.timer_waiter(owner, id) {
            self.tasks[waiter].error(EINVAL);
        }
        if let Some(waiter) = self.timer_waiter(owner, 0) {
            if self.timers.thread_timers(owner) == 0 {
                self.tasks[waiter].error(EINVAL);
            }
        }
    }

    fn update_timer(&mut self, owner: usize, index: usize, op: u32, words: [u32; 4]) -> Result<[u32; 4], u32> {
        let timer = self.timers.entries[index];
        match op {
            TIMER_DELETE => {
                self.remove_timer(owner, index);
                return Ok([0; 4]);
            }
            TIMER_GETOVERRUN => return Ok([timer.last_overruns, 0, 0, 0]),
            _ => (),
        }
        let cpu = self.timer_cpu_time(timer);
        let remaining = cpu.map_or(0, |cpu| timer.remaining(self.clock_elapsed, self.realtime, cpu));
        let previous = [remaining as u32, (remaining >> 32) as u32, timer.period as u32, (timer.period >> 32) as u32];
        if op == TIMER_GETTIME {
            return Ok(previous);
        }
        let [lo, hi, period_lo, period_hi] = words;
        let value = u64::from(lo) | (u64::from(hi) << 32);
        if value != 0 && cpu.is_none() {
            return Err(EINVAL);
        }
        let deadline = match op {
            TIMER_SET_RELATIVE if value != 0 => {
                let now = if timer.clock.is_cpu() { cpu.unwrap_or(0) } else { self.clock_elapsed };
                now.checked_add(value).ok_or(EINVAL)?
            },
            TIMER_SET_RELATIVE | TIMER_SET_ABSOLUTE => value,
            _ => return Err(EINVAL),
        };
        let timer = &mut self.timers.entries[index];
        timer.deadline = deadline;
        timer.absolute_realtime = op == TIMER_SET_ABSOLUTE && timer.clock == Clock::Realtime;
        timer.period = u64::from(period_lo) | (u64::from(period_hi) << 32);
        if deadline == 0 {
            self.timers.disarm(index);
        } else if timer.clock.is_cpu() {
            self.timers.cpu_armed |= 1 << index;
            self.expire_cpu_timers(owner);
        } else {
            self.timers.armed |= 1 << index;
            self.expire_timers(self.clock_elapsed, self.realtime, Some(owner));
        }
        Ok(previous)
    }

    fn discard_timer_signal(&mut self, owner: usize, id: u32) {
        let process = self.tasks[owner].process_id;
        for task in &mut self.tasks[..self.slot_end] {
            if task.process_id == process { task.signals.discard_timer(id); }
        }
    }

    pub(super) fn delete_task_timers(&mut self, owner: usize) {
        while self.timers.owned[owner] != 0 {
            let index = self.timers.owned[owner].trailing_zeros() as usize;
            self.remove_timer(owner, index);
        }
    }

    pub(super) fn stop_thread_timers(&mut self, slot: usize) {
        let owner = self.tasks[slot].leader_slot();
        let mut armed = self.timers.cpu_armed & self.timers.owned[owner];
        if armed == 0 {
            return;
        }
        self.expire_cpu_timers(owner);
        armed &= self.timers.cpu_armed;
        let clock = Clock::ThreadCpu(self.tasks[slot].pid);
        while armed != 0 {
            let index = armed.trailing_zeros() as usize;
            armed &= armed - 1;
            if self.timers.entries[index].clock == clock {
                self.timers.entries[index].deadline = 0;
                self.timers.disarm(index);
            }
        }
    }

    pub(super) fn expire_timers(&mut self, monotonic: u64, realtime: u64, owner: Option<usize>) {
        let mask = owner.map_or(u64::MAX, |owner| self.timers.owned[owner]);
        self.expire_armed_timers(self.timers.armed & mask, monotonic, realtime, 0, 0);
    }

    pub(super) fn expire_timers_before_wait(
        &mut self, monotonic: u64, realtime: u64, owner: usize, wait_duration: u64, unvisited: TaskMask,
    ) {
        let armed = self.timers.armed & self.timers.owned[owner];
        self.expire_armed_timers(armed, monotonic, realtime, wait_duration, unvisited);
    }

    pub(super) fn expire_cpu_timers(&mut self, owner: usize) {
        self.expire_armed_timers(self.timers.cpu_armed & self.timers.owned[owner], 0, 0, 0, 0);
    }

    fn expire_armed_timers(
        &mut self, mut armed: u64, monotonic: u64, realtime: u64, horizon: u64, unvisited: TaskMask,
    ) {
        let mut notified = false;
        while armed != 0 {
            let index = armed.trailing_zeros() as usize;
            armed &= armed - 1;
            let Some(cpu) = self.timer_cpu_time(self.timers.entries[index]) else {
                self.timers.entries[index].deadline = 0;
                self.timers.disarm(index);
                continue;
            };
            let timer = &mut self.timers.entries[index];
            let now = timer.time(monotonic, realtime, cpu);
            if now < timer.deadline {
                continue;
            }
            let expiration = horizon.saturating_sub(now - timer.deadline);
            let count = timer.advance(now);
            if timer.deadline == 0 {
                self.timers.armed &= !(1 << index);
                self.timers.cpu_armed &= !(1 << index);
            }
            let (owner, id) = (timer.owner, timer.id);
            let (signal, value) = match timer.notice {
                Notice::None => continue,
                Notice::Signal { number, value } => (number, value),
                Notice::Thread => {
                    timer.pending_overruns = if timer.thread_pending {
                        timer.pending_overruns.saturating_add(count)
                    } else {
                        count - 1
                    };
                    timer.thread_pending = true;
                    if let Some(waiter) = self.timer_waiter(owner, id).or_else(|| self.timer_waiter(owner, 0)) {
                        self.deliver_thread_timer(index, waiter);
                    }
                    continue;
                }
            };
            if self.timer_signal_pending(owner, id) {
                let timer = &mut self.timers.entries[index];
                timer.pending_overruns = timer.pending_overruns.saturating_add(count);
            } else {
                self.timers.entries[index].pending_overruns = count - 1;
                let origin = SignalOrigin { code: SI_TIMER, pid: id, uid: 0, status: value as i32 };
                let excluded = self.waits_expiring_before(unvisited, expiration);
                self.queue_process_signal(owner, signal, excluded, origin).expect("validated timer signal");
                notified = true;
            }
        }
        if notified && self.deferred_interrupts != 0 {
            self.wake_posix_receiver();
        }
    }

    pub(super) fn record_timer_delivery(&mut self, owner: usize, origin: SignalOrigin) {
        if origin.code == SI_TIMER {
            if let Ok(index) = self.timers.index(self.tasks[owner].leader_slot(), origin.pid) {
                let timer = &mut self.timers.entries[index];
                timer.last_overruns = timer.pending_overruns.min(i32::MAX as u64) as u32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::{ARCHIVE_SLOT, B, CLIENT, EX, SERVER};
    use dcpu32_os_abi::signal::{SIGMASK, SIGRTMIN, SIG_BLOCK};

    #[test]
    fn thread_notification_coalesces_until_delivery_and_delete_wakes_waiter() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], dcpu32_os_abi::BOOT_ARCHIVE);
        let worker = 3;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].pid;

        kernel.timer_call(CLIENT, TIMER_CREATE, 1, [SIGEV_THREAD, 0, 0, 0]);
        let id = kernel.tasks[CLIENT].frame.regs[B];
        kernel.timer_call(SERVER, TIMER_WAIT, id, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        kernel.timer_call(CLIENT, TIMER_SET_RELATIVE, id, [10, 0, 10, 0]);
        kernel.timer_call(worker, TIMER_WAIT, id, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::WaitingTimer(id));
        kernel.expire_timers(30, 30, None);
        assert_eq!(kernel.tasks[worker].state, State::Ready);
        kernel.timer_call(CLIENT, TIMER_GETOVERRUN, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 2);

        kernel.expire_timers(40, 40, None);
        kernel.expire_timers(60, 60, None);
        kernel.timer_call(worker, TIMER_WAIT, id, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::Ready);
        kernel.timer_call(CLIENT, TIMER_GETOVERRUN, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], 2);
        kernel.timer_call(worker, TIMER_WAIT, id, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::WaitingTimer(id));
        kernel.timer_call(CLIENT, TIMER_DELETE, id, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::Ready);
        assert_eq!(kernel.tasks[worker].frame.regs[B], EINVAL);
    }

    #[test]
    fn wait_any_returns_owned_timer_ids_in_rotation_and_wakes_on_last_delete() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], dcpu32_os_abi::BOOT_ARCHIVE);
        let worker = 3;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].pid;

        let mut ids = [0; 2];
        for id in &mut ids {
            kernel.timer_call(CLIENT, TIMER_CREATE, 1, [SIGEV_THREAD, 0, 0, 0]);
            *id = kernel.tasks[CLIENT].frame.regs[B];
            kernel.timer_call(CLIENT, TIMER_SET_RELATIVE, *id, [10, 0, 10, 0]);
        }
        kernel.timer_call(SERVER, TIMER_WAIT, 0, [0; 4]);
        assert_eq!(kernel.tasks[SERVER].frame.regs[B], EINVAL);
        kernel.timer_call(worker, TIMER_WAIT, 0, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::WaitingTimer(0));
        kernel.expire_timers(10, 10, None);
        assert_eq!(kernel.tasks[worker].frame.regs[B], ids[0]);
        kernel.expire_timers(20, 20, None);
        for id in [ids[1], ids[0]] {
            kernel.timer_call(worker, TIMER_WAIT, 0, [0; 4]);
            assert_eq!(kernel.tasks[worker].frame.regs[B], id);
        }
        kernel.timer_call(worker, TIMER_WAIT, 0, [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::WaitingTimer(0));
        kernel.timer_call(CLIENT, TIMER_DELETE, ids[0], [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::WaitingTimer(0));
        kernel.timer_call(CLIENT, TIMER_DELETE, ids[1], [0; 4]);
        assert_eq!(kernel.tasks[worker].state, State::Ready);
        assert_eq!(kernel.tasks[worker].frame.regs[B], EINVAL);
    }

    #[test]
    fn joined_cpu_expiration_is_visible_to_the_first_signal_wait() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0]], 0);
        kernel.current = 2;
        let bit = signal_bit(SIGRTMIN).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.timer_call(2, TIMER_CREATE, CLOCK_PROCESS_CPUTIME_ID as u32, [SIGEV_SIGNAL, SIGRTMIN as u32, 41, 0]);
        let id = kernel.tasks[2].frame.regs[B];
        kernel.timer_call(2, TIMER_SET_RELATIVE, id, [100, 0, 0, 0]);
        let pid = kernel.selected_pid();
        let (timer, mut run) = kernel.prepare_worker(pid, 0x3000).unwrap();
        assert_eq!(timer.deadline(0), 100);
        run.finish(40, false);
        assert_eq!(run.resume(timer, 200).unwrap().deadline(200), 260);
        run.finish(70, false);
        kernel.commit_worker(pid, 0x3000, 1, run).unwrap();
        kernel.account_joined_trap(true);
        kernel.wait_for_pending_signal(2, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[2].frame.payload()[..2], [SIGRTMIN as u32, SI_TIMER as u32]);
        kernel.account_kernel(200, 201);
        assert!(!kernel.tasks[2].signals.has_timer(id));
    }

    #[test]
    fn thread_timer_counts_only_its_clock_and_notifies_the_process() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]], dcpu32_os_abi::BOOT_ARCHIVE);
        let worker = 3;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].pid;
        let bit = signal_bit(SIGRTMIN).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.timer_call(worker, TIMER_CREATE, CLOCK_THREAD_CPUTIME_ID as u32, [SIGEV_SIGNAL, SIGRTMIN as u32, 42, 0]);
        let id = kernel.tasks[worker].frame.regs[B];
        kernel.timer_call(CLIENT, TIMER_SET_RELATIVE, id, [100, 0, 0, 0]);

        kernel.current = CLIENT;
        assert_eq!(kernel.timer_delay(), 10_000);
        kernel.account_dispatch(0);
        kernel.account_trap(200, false);
        kernel.account_kernel(200, 200);
        kernel.timer_call(CLIENT, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [100, 0, 0, 0]);

        kernel.current = worker;
        assert_eq!(kernel.timer_delay(), 100);
        kernel.account_dispatch(200);
        kernel.account_trap(280, true);
        kernel.account_kernel(280, 300);
        assert!(kernel.tasks[worker].signals.has_timer(id));
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.wait_for_pending_signal(CLIENT, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[..2], [SIGRTMIN as u32, SI_TIMER as u32]);
        kernel.timer_call(CLIENT, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0; 4]);
    }

    #[test]
    fn cpu_timer_counts_billed_execution_and_excludes_wall_time() {
        let mut kernel = Kernel::new();
        kernel.start(
            &[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0]],
            dcpu32_os_abi::BOOT_ARCHIVE,
        );
        let bit = signal_bit(SIGRTMIN).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        let worker = 3;
        kernel.tasks[worker].process_id = kernel.tasks[CLIENT].pid;
        kernel.tasks[worker].frame.root = kernel.tasks[CLIENT].frame.root;
        kernel.current = worker;
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.current = CLIENT;
        kernel.timer_call(worker, TIMER_CREATE, CLOCK_PROCESS_CPUTIME_ID as u32, [SIGEV_SIGNAL, SIGRTMIN as u32, 42, 0]);
        let id = kernel.tasks[worker].frame.regs[B];
        kernel.timer_call(CLIENT, TIMER_SET_RELATIVE, id, [1000, 0, 1000, 0]);
        assert!(!kernel.has_deadlines());
        kernel.sample_clock(50_000);
        assert_eq!(kernel.idle_deadline(), 50_000 + u64::from(u32::MAX));
        assert_eq!(kernel.timer_deadline(60_000), 61_000);
        kernel.timer_call(CLIENT, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [1000, 0, 1000, 0]);

        kernel.current = worker;
        kernel.account_dispatch(50_000);
        kernel.account_trap(50_500, false);
        kernel.account_kernel(50_500, 50_500);
        kernel.timer_call(CLIENT, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [500, 0, 1000, 0]);
        kernel.wait_for_pending_signal(CLIENT, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], EAGAIN);

        kernel.calls.bind(ARCHIVE_SLOT, SERVER);
        kernel.calls.bind(SERVER, worker);
        kernel.current = ARCHIVE_SLOT;
        assert_eq!(kernel.timer_delay(), 500);
        kernel.account_dispatch(50_500);
        kernel.account_trap(54_000, true);
        kernel.account_kernel(54_000, 55_000);
        kernel.timer_call(CLIENT, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [1000, 0, 1000, 0]);
        assert_eq!(kernel.timer_delay(), 10_000); // A blocked signal is already queued.
        kernel.wait_for_pending_signal(CLIENT, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[..2], [SIGRTMIN as u32, SI_TIMER as u32]);
        kernel.timer_call(worker, TIMER_GETOVERRUN, id, [0; 4]);
        assert_eq!(kernel.tasks[worker].frame.regs[B], 4);
        kernel.cpu_clock_reply(worker, 0, 0);
        assert_eq!(kernel.tasks[worker].frame.payload(), [5000, 0, 1, 0]);
        let thread_id = kernel.tasks[worker].pid;
        let thread_clock = dcpu32_os_abi::CPU_CLOCK_THREAD;
        kernel.cpu_clock_reply(CLIENT, thread_id, thread_clock);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [5000, 0, thread_id, 0]);
        kernel.cpu_clock_reply(CLIENT, 0, thread_clock);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [0, 0, kernel.tasks[CLIENT].pid, 0]);
        kernel.cpu_clock_reply(CLIENT, thread_id + dcpu32_os_abi::MAX_TASKS as u32, thread_clock);
        assert_eq!(kernel.tasks[CLIENT].frame.regs[B], ESRCH);
        kernel.usage_reply(CLIENT, dcpu32_os_abi::RUSAGE_SELF);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [500, 0, 4500, 0]);
        kernel.cpu_limit_call(worker, dcpu32_os_abi::CPU_LIMIT_SET, 2, 4);
        kernel.cpu_limit_call(CLIENT, dcpu32_os_abi::CPU_LIMIT_GET, 0, 0);
        assert_eq!(kernel.tasks[CLIENT].frame.payload(), [2, 4, 0, 0]);
    }

    #[test]
    fn timer_signal_reaches_a_worker_waiting_at_expiration() {
        let mut kernel = Kernel::new();
        kernel.start(&[
            [0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0],
        ], Default::default());
        let (leader, later, earlier) = (0, 2, 3);
        let bit = signal_bit(SIGRTMIN).unwrap();
        for slot in [leader, later, earlier] {
            kernel.tasks[slot].process_id = kernel.tasks[leader].pid;
            kernel.current = slot;
            kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        }
        kernel.timer_call(leader, TIMER_CREATE, 1, [SIGEV_SIGNAL, SIGRTMIN as u32, 42, 0]);
        let id = kernel.tasks[leader].frame.regs[B];
        kernel.timer_call(leader, TIMER_SET_RELATIVE, id, [1000, 0, 0, 0]);

        // The scheduler visits the later timeout first in a single clock sample.
        kernel.wait_for_pending_signal(later, bit, true, Ok(Some(1001)));
        kernel.wait_for_pending_signal(earlier, bit, true, Ok(Some(999)));
        kernel.sample_clock(1010);
        assert_eq!(kernel.tasks[later].frame.payload(), [SIGRTMIN as u32, SI_TIMER as u32, 0, 0]);
        assert_eq!(kernel.tasks[earlier].frame.regs[B], EAGAIN);
        assert_eq!(kernel.sleeping, 0);
        kernel.wait_for_pending_signal(leader, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[leader].frame.regs[B], EAGAIN);
    }

    #[test]
    fn late_sample_preserves_phase_and_one_notification() {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0]], Default::default());
        let bit = signal_bit(SIGRTMIN).unwrap();
        kernel.signal_call(SIGMASK, SIG_BLOCK, [bit, 1, 0, 0]);
        kernel.timer_call(0, TIMER_CREATE, 1, [SIGEV_SIGNAL, SIGRTMIN as u32, 42, 0]);
        let id = kernel.tasks[0].frame.regs[B];
        assert_eq!(kernel.tasks[0].frame.regs[EX], 0);
        kernel.timer_call(0, TIMER_SET_RELATIVE, id, [1000, 0, 1000, 0]);
        kernel.sample_clock(5500);
        kernel.timer_call(0, TIMER_GETTIME, id, [0; 4]);
        assert_eq!(kernel.tasks[0].frame.payload(), [500, 0, 1000, 0]);
        kernel.wait_for_pending_signal(0, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[0].frame.payload(), [SIGRTMIN as u32, SI_TIMER as u32, 0, 0]);
        kernel.timer_call(0, TIMER_GETOVERRUN, id, [0; 4]);
        assert_eq!(kernel.tasks[0].frame.regs[B], 4);
        kernel.wait_for_pending_signal(0, bit, true, Ok(Some(0)));
        assert_eq!(kernel.tasks[0].frame.regs[B], EAGAIN);
    }
}
