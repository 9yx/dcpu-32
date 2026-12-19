//! POSIX realtime run order and priority inheritance for synchronous IPC.
use super::{backend_enabled, backend_slots, Kernel, SERVER, SERVER_PID, State};
use super::sporadic::SporadicBudget;
use dcpu32_os_abi::process::TaskMask;
use dcpu32_os_abi::process::{SporadicParams, SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_RT_MAX, SCHED_SPORADIC};

const RR_QUANTUM_US: u32 = 10_000;

#[derive(Clone, Copy)]
pub(super) struct Scheduling {
    pub policy: i32,
    pub priority: u8,
    order: i64,
    pub(super) slice_used: u32,
    sporadic: Option<(u8, SporadicBudget)>,
}

impl Scheduling {
    /// Return true when the current dispatch interval is exhausted.
    pub(super) fn charge_interval(used: &mut u32, elapsed: u32, interval: u32) -> bool {
        *used = used.saturating_add(elapsed);
        if *used < interval { return false; }
        *used = 0;
        true
    }

    pub const NORMAL: Self = Self { policy: SCHED_OTHER, priority: 0, order: 0, slice_used: 0, sporadic: None };

    pub fn new(policy: i32, priority: i32) -> Option<Self> {
        match (policy, priority) {
            (SCHED_OTHER, 0) => Some(Self::NORMAL),
            (SCHED_FIFO | SCHED_RR, 1..=SCHED_RT_MAX) => {
                Some(Self { policy, priority: priority as u8, ..Self::NORMAL })
            }
            _ => None,
        }
    }

    pub fn sporadic(priority: i32, params: SporadicParams) -> Option<Self> {
        if !(1..=SCHED_RT_MAX).contains(&priority) || params.low_priority == 0 || params.low_priority >= priority as u32 {
            return None;
        }
        let budget = SporadicBudget::new(params.budget_us, params.period_us, params.max_replenishments as usize)?;
        Some(Self { policy: SCHED_SPORADIC, priority: priority as u8, sporadic: Some((params.low_priority as u8, budget)), ..Self::NORMAL })
    }

    pub fn sporadic_params(&self) -> Option<SporadicParams> {
        let (low, budget) = self.sporadic.as_ref()?;
        let (budget_us, period_us, max_replenishments) = budget.parameters();
        Some(SporadicParams {
            low_priority: u32::from(*low), budget_us, period_us, max_replenishments: max_replenishments as u32,
        })
    }

    // Ordinary synchronous calls voluntarily end a dispatch. RR retains
    // its POSIX queue position and budget until yield, block or expiry.
    pub fn end_ordinary_slice(&mut self) {
        if self.policy == SCHED_OTHER {
            self.slice_used = 0;
        }
    }

    pub fn assigned_priority(&self) -> u8 {
        match self.sporadic.as_ref() {
            Some((low, budget)) if budget.nominal_capacity() == 0 => *low,
            _ => self.priority,
        }
    }

    pub fn has_active_sporadic_budget(&self) -> bool {
        self.sporadic.as_ref().is_some_and(|(_, budget)| budget.active_capacity() != 0)
    }

    pub fn with_sporadic_priority(mut self, priority: i32) -> Option<Self> {
        let (low, _) = self.sporadic.as_ref()?;
        if !(i32::from(*low) + 1..=SCHED_RT_MAX).contains(&priority) {
            return None;
        }
        self.priority = priority as u8;
        Some(self)
    }

    pub fn inherited(mut self) -> Self {
        if let Some((_, budget)) = self.sporadic.as_mut() {
            budget.reset();
        }
        Self { order: 0, slice_used: 0, ..self }
    }

    pub fn interval(&self, nice: i8) -> u32 {
        match self.policy {
            SCHED_RR => RR_QUANTUM_US,
            SCHED_FIFO | SCHED_SPORADIC => 0,
            _ => super::clock::quantum_us(nice),
        }
    }

    pub fn dispatch_limit(&self, nice: i8) -> u32 {
        if matches!(self.policy, SCHED_RR | SCHED_OTHER) {
            // A nice change can shorten the interval while we are off CPU.
            return self.interval(nice).saturating_sub(self.slice_used).max(1);
        }
        self.limit_to_sporadic_budget(super::clock::quantum_us(nice))
    }

    pub fn limit_to_sporadic_budget(&self, quantum: u32) -> u32 {
        match self.sporadic.as_ref().map(|(_, budget)| budget.active_capacity()) {
            Some(capacity) if capacity != 0 => u64::from(quantum).min(capacity) as u32,
            _ => quantum,
        }
    }
}

pub(super) struct RealtimeQueue {
    tasks: TaskMask,
    sporadic: TaskMask,
    broker_admission: Option<usize>,
    broker_deferred: Option<u32>,
    head: i64,
    tail: i64,
}

impl RealtimeQueue {
    pub const EMPTY: Self = Self { tasks: 0, sporadic: 0, broker_admission: None, broker_deferred: None, head: 0, tail: 0 };
}

type Rank = (u8, core::cmp::Reverse<i64>);

impl Kernel {
    pub(super) fn highest_deferred_priority(&self, candidates: TaskMask) -> TaskMask {
        let (_, inherited) = self.inherited_mutex_priorities();
        let mut candidates = candidates & !self.deferred_interrupts;
        let mut selected = 0;
        let mut priority = 0;
        while candidates != 0 {
            let slot = candidates.trailing_zeros() as usize;
            let bit = 1 << slot;
            candidates &= !bit;
            let Some(task) = self.tasks.get(slot) else { break };
            if matches!(task.state, State::DeferredReply { .. }) {
                let effective = self.mutex_priority_floor(slot).max(inherited[slot]);
                if effective > priority {
                    priority = effective;
                    selected = 0;
                }
                if effective == priority {
                    selected |= bit;
                }
            }
        }
        selected
    }

    pub(super) fn set_scheduling(&mut self, slot: usize, scheduling: Scheduling, change_priority_only: bool) {
        let old = self.tasks[slot].scheduling;
        if change_priority_only && old.priority == scheduling.priority {
            return;
        }
        let old_priority = old.assigned_priority();
        let new_priority = scheduling.assigned_priority();
        let preserve_order = (change_priority_only && old_priority == new_priority) || (old_priority != new_priority && {
            let (_, inherited) = self.inherited_mutex_priorities();
            self.mutex_priority_floor(slot).max(inherited[slot]) > old_priority
        });
        let scheduling = if preserve_order {
            Scheduling { order: old.order, ..scheduling }
        } else {
            scheduling
        };
        if !change_priority_only {
            self.discard_replaced_sporadic_charge(slot);
        }
        self.tasks[slot].scheduling = scheduling;
        self.track_sporadic(slot);
        if scheduling.priority == 0 {
            self.realtime_queue.tasks &= !(1 << slot);
            return;
        }
        self.realtime_queue.tasks |= 1 << slot;
        if !preserve_order && self.tasks[slot].runnable() {
            if change_priority_only && new_priority < old_priority {
                self.realtime_queue.head -= 1;
                self.tasks[slot].scheduling.order = self.realtime_queue.head;
            } else {
                self.realtime_tail(slot);
            }
        }
        if scheduling.sporadic.is_some() && self.sporadic_execution_ready(slot) {
            if let Some((_, budget)) = self.tasks[slot].scheduling.sporadic.as_mut() {
                budget.activate(self.clock_elapsed);
            }
        }
    }

    pub(super) fn track_inherited_scheduling(&mut self, slot: usize) {
        self.track_sporadic(slot);
        if self.tasks[slot].scheduling.priority != 0 {
            self.realtime_queue.tasks |= 1 << slot;
        }
    }

    fn track_sporadic(&mut self, slot: usize) {
        self.realtime_queue.sporadic &= !(1 << slot);
        if self.tasks[slot].scheduling.sporadic.is_some() {
            self.realtime_queue.sporadic |= 1 << slot;
        }
    }

    pub fn has_sporadic(&self) -> bool {
        self.realtime_queue.sporadic != 0
    }

    pub(super) fn sporadic_delay(&self) -> Option<u64> {
        let mut pending = self.realtime_queue.sporadic;
        let mut earliest = None;
        while pending != 0 {
            let slot = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if let Some(deadline) = self.tasks[slot].scheduling.sporadic.as_ref()
                .and_then(|(_, budget)| budget.next_replenishment())
            {
                let delay = deadline.saturating_sub(self.clock_elapsed);
                earliest = Some(earliest.map_or(delay, |current: u64| current.min(delay)));
            }
        }
        earliest
    }

    fn queued_for_broker(&self, slot: usize) -> bool {
        let task = &self.tasks[slot];
        !task.stopped && task.state == State::Sending && task.frame.call_target() == SERVER_PID
            && self.calls.pending().contains(&slot)
    }

    // Admission conveys a scheduling budget only. Reply ownership is
    // established by deliver() when the broker accepts the request.
    pub(super) fn sporadic_admission(&self) -> Option<usize> {
        self.realtime_queue.broker_admission.filter(|&slot| {
            self.calls.owner(SERVER).is_none() && self.deferred_client().is_none() && self.queued_for_broker(slot)
        })
    }

    fn ready_deferred_slot(&self, caller: u32) -> Option<usize> {
        super::task_slot(caller).filter(|&slot| {
            let task = &self.tasks[slot];
            task.pid == caller && !task.stopped && self.deferred_interrupts & (1 << slot) == 0
                && matches!(task.state, State::DeferredReply { .. })
        })
    }

    fn deferred_client(&self) -> Option<usize> {
        self.realtime_queue.broker_deferred.and_then(|pid| self.ready_deferred_slot(pid))
    }

    fn deferred_cpu_client(&self) -> Option<usize> {
        self.deferred_client().filter(|&slot| self.tasks[slot].scheduling.policy == SCHED_SPORADIC)
    }

    pub(super) fn set_deferred_cpu_client(&mut self, caller: u32) -> bool {
        if caller == 0 {
            self.realtime_queue.broker_deferred = None;
            return true;
        }
        if self.calls.owner(SERVER).is_some() || self.deferred_client().is_some() {
            return false;
        }
        if self.ready_deferred_slot(caller).is_none() {
            return false;
        }
        // Keep the selection if the blocked client changes scheduling policy.
        self.realtime_queue.broker_deferred = Some(caller);
        true
    }

    pub(super) fn finish_deferred_cpu_client(&mut self, caller: u32) {
        if self.realtime_queue.broker_deferred == Some(caller) {
            self.realtime_queue.broker_deferred = None;
        }
    }

    fn broker_queued_at(&self, executor: usize) -> bool {
        let broker = &self.tasks[SERVER];
        broker.state == State::Sending && broker.frame.call_target() == self.tasks[executor].pid
            && backend_enabled(self.services, executor) && self.calls.pending().contains(&SERVER)
    }

    pub(super) fn service_cpu_client(&self, executor: usize) -> Option<usize> {
        match self.service_client(executor) {
            Some(SERVER) => self.deferred_cpu_client().or(Some(SERVER)),
            Some(client) => Some(client),
            None if executor == SERVER => self.deferred_cpu_client().or_else(|| self.sporadic_admission()),
            None if self.broker_queued_at(executor) => self.calls.owner(SERVER)
                .or_else(|| self.deferred_cpu_client())
                .filter(|&slot| self.tasks[slot].scheduling.policy == SCHED_SPORADIC),
            None => None,
        }
    }

    fn sporadic_execution_ready(&self, slot: usize) -> bool {
        let task = &self.tasks[slot];
        task.runnable()
            || (self.calls.owner(SERVER).is_none() && self.deferred_client().is_none() && self.tasks[SERVER].runnable()
                && self.queued_for_broker(slot))
            || (!task.stopped && matches!(task.state, State::AwaitingReply | State::DeferredReply { .. })
                && backend_slots(self.services).chain([SERVER]).any(|executor| {
                    self.tasks[executor].runnable() && self.service_cpu_client(executor) == Some(slot)
                }))
    }

    fn refresh_sporadic(&mut self) {
        let mut pending = self.realtime_queue.sporadic;
        while pending != 0 {
            let slot = pending.trailing_zeros() as usize;
            pending &= pending - 1;
            if !self.tasks[slot].thread_alive() {
                self.realtime_queue.sporadic &= !(1 << slot);
                continue;
            }
            let runnable = self.sporadic_execution_ready(slot);
            let scheduling = &mut self.tasks[slot].scheduling;
            let Some((_, budget)) = scheduling.sporadic.as_mut() else { continue };
            if !runnable {
                budget.end_activation();
            }
            let promoted = budget.replenish(self.clock_elapsed);
            if runnable && (promoted || scheduling.order == 0) {
                self.realtime_tail(slot);
            }
        }
    }

    pub(super) fn realtime_tail(&mut self, slot: usize) {
        if self.mutex_priority_floor(slot) != 0 {
            self.realtime_queue.tail += 1;
            let activate = self.tasks[slot].scheduling.sporadic.is_some() && self.sporadic_execution_ready(slot);
            let scheduling = &mut self.tasks[slot].scheduling;
            scheduling.order = self.realtime_queue.tail;
            scheduling.slice_used = 0;
            if activate {
                if let Some((_, budget)) = scheduling.sporadic.as_mut() {
                    budget.activate(self.clock_elapsed);
                }
            }
        }
    }

    pub(super) fn charge_sporadic(&mut self, slot: usize, elapsed: u64) {
        let scheduling = &mut self.tasks[slot].scheduling;
        if let Some((_, budget)) = scheduling.sporadic.as_mut() {
            if budget.charge(elapsed) {
                self.realtime_tail(slot);
            }
        }
    }

    pub(super) fn finish_sporadic_syscall(&mut self, slot: usize, elapsed: u64, now: u64) {
        let mut blocked = false;
        if self.tasks[slot].thread_alive() {
            self.charge_sporadic(slot, elapsed);
            // End the activation before advancing the clock, which can wake
            // a thread whose blocking syscall has already passed its deadline.
            if !self.sporadic_execution_ready(slot) {
                if let Some((_, budget)) = self.tasks[slot].scheduling.sporadic.as_mut() {
                    budget.end_activation();
                    blocked = true;
                }
            }
        }
        self.sample_clock(now);
        if blocked && self.sporadic_execution_ready(slot) {
            self.realtime_tail(slot);
        }
        self.rotate();
    }

    pub(super) fn charge_slice(&mut self, slot: usize, elapsed: u32) {
        let task = &mut self.tasks[slot];
        let scheduling = &mut task.scheduling;
        if matches!(scheduling.policy, SCHED_RR | SCHED_OTHER) {
            let interval = scheduling.interval(task.nice);
            if Scheduling::charge_interval(&mut scheduling.slice_used, elapsed, interval)
                && scheduling.policy == SCHED_RR {
                self.realtime_tail(slot);
            }
        }
    }

    fn rank(&self, slot: usize, inherited: u8) -> Rank {
        let scheduling = &self.tasks[slot].scheduling;
        (self.mutex_priority_floor(slot).max(inherited), core::cmp::Reverse(scheduling.order))
    }

    pub(super) fn realtime_candidates(&self) -> TaskMask {
        self.realtime_queue.tasks | self.priority_ceiling.active()
    }

    pub(super) fn realtime_next(&mut self) -> Option<usize> {
        self.realtime_queue.broker_admission = None;
        if self.has_sporadic() {
            self.refresh_sporadic();
        }
        let mut remaining = self.realtime_candidates();
        if remaining == 0 {
            return None;
        }
        let (boosted, inherited) = self.inherited_mutex_priorities();
        remaining |= boosted;
        let mut best = ((0, core::cmp::Reverse(0)), None);
        let mut service_rank = (0, core::cmp::Reverse(0));
        let mut admission = None;
        let active_client = self.calls.owner(SERVER).or_else(|| self.deferred_client());
        let active_sporadic = active_client.is_some_and(|slot| self.tasks[slot].scheduling.policy == SCHED_SPORADIC);
        while remaining != 0 {
            let slot = remaining.trailing_zeros() as usize;
            remaining &= remaining - 1;
            let task = &self.tasks[slot];
            if task.scheduling.priority == 0 || !task.thread_alive() {
                self.realtime_queue.tasks &= !(1 << slot);
            }
            if !task.thread_alive() || self.mutex_priority_floor(slot).max(inherited[slot]) == 0 {
                continue;
            }
            if task.runnable() {
                if task.scheduling.order == 0 && self.mutex_priority_floor(slot) != 0 {
                    self.realtime_tail(slot);
                }
                if !self.eligible(slot) {
                    continue;
                }
                let rank = self.rank(slot, inherited[slot]);
                if rank > best.0 {
                    best = (rank, Some(slot));
                }
            } else {
                // Capture the position for IPC donation before requeuing on wake.
                let waiting = matches!(task.state, State::DeferredReply { .. })
                    || (task.state == State::Sending && self.calls.pending().contains(&slot));
                // An active sporadic reservation follows the reply owner.
                // A bystander's priority must not lift work billed to another client.
                let different_reservation = active_client.is_some()
                    && (active_sporadic || task.scheduling.policy == SCHED_SPORADIC);
                if !task.stopped && (active_client == Some(slot) || (waiting && !different_reservation)) {
                    let queued_sporadic = active_client.is_none() && task.scheduling.policy == SCHED_SPORADIC
                        && self.queued_for_broker(slot);
                    let rank = self.rank(slot, inherited[slot]);
                    if rank > service_rank && (!queued_sporadic || self.tasks[SERVER].runnable()) {
                        service_rank = rank;
                        admission = queued_sporadic.then_some(slot);
                    }
                }
                if task.scheduling.sporadic.is_none() || !self.sporadic_execution_ready(slot) {
                    self.tasks[slot].scheduling.order = 0;
                }
            }
        }
        if service_rank > best.0 {
            if let Some(slot) = admission {
                self.realtime_queue.broker_admission = Some(slot);
                return Some(SERVER);
            }
            // Complete the active transaction before entering the next receive.
            // A backend receives the same rank while serving the POSIX endpoint.
            for slot in backend_slots(self.services).chain([SERVER]) {
                if self.tasks[slot].runnable()
                    && (slot == SERVER || self.calls.owner(slot) == Some(SERVER) || self.broker_queued_at(slot))
                {
                    return Some(slot);
                }
            }
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduler::{A, ARCHIVE_SLOT, CLIENT};
    use dcpu32_os_abi::BOOT_ARCHIVE;

    fn boot() -> Kernel {
        let mut kernel = Kernel::new();
        kernel.start(&[[0x1000, 0, 0], [0x2000, 0, 0], [0x3000, 0, 0], [0x4000, 0, 0], [0x5000, 0, 0]], BOOT_ARCHIVE);
        kernel
    }

    #[test]
    fn fifo_retains_queue_position_across_preemption_and_yields_to_peer() {
        let mut k = boot();
        let peer = 3;
        let high = 4;
        for slot in [CLIENT, peer] {
            k.set_scheduling(slot, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        }
        assert_eq!(k.realtime_next(), Some(CLIENT));
        k.set_scheduling(high, Scheduling::new(SCHED_FIFO, 11).unwrap(), false);
        assert_eq!(k.realtime_next(), Some(high));
        k.tasks[high].state = State::Sleeping;
        assert_eq!(k.realtime_next(), Some(CLIENT));
        k.realtime_tail(CLIENT);
        assert_eq!(k.realtime_next(), Some(peer));
        k.set_scheduling(CLIENT, Scheduling::new(SCHED_FIFO, 11).unwrap(), true);
        k.set_scheduling(CLIENT, Scheduling::new(SCHED_FIFO, 10).unwrap(), true);
        assert_eq!(k.realtime_next(), Some(CLIENT));
    }

    #[test]
    fn ordinary_preemption_preserves_only_the_unspent_cpu_budget() {
        let mut k = boot();
        k.current = CLIENT;
        k.tasks[CLIENT].nice = -5;
        k.account_dispatch(100);
        k.account_trap(8100, false);
        k.interrupt_trap(k.tasks[CLIENT].frame);
        assert_ne!(k.current, CLIENT);
        assert_eq!(k.dispatch_quantum(), 10_000);
        for _ in 0..k.slot_end {
            if k.current == CLIENT { break; }
            k.rotate();
        }
        assert_eq!(k.current, CLIENT);
        assert_eq!(k.dispatch_quantum(), 4000);
        assert_eq!(k.tasks[CLIENT].scheduling.inherited().dispatch_limit(-5), 12_000);

        k.account_dispatch(20_000);
        k.account_trap(21_000, false);
        assert_eq!(k.dispatch_quantum(), 3000);
        k.account_dispatch(30_000);
        k.account_trap(33_005, false);
        assert_eq!(k.dispatch_quantum(), 12_000);
    }

    #[test]
    fn ordinary_syscall_ends_a_partial_slice() {
        let mut k = boot();
        k.current = CLIENT;
        k.account_dispatch(0);
        k.account_trap(7000, false);
        assert_eq!(k.dispatch_quantum(), 3000);
        k.account_dispatch(8000);
        k.account_trap(8200, true);
        assert_eq!(k.dispatch_quantum(), 10_000);
    }

    #[test]
    fn round_robin_uses_the_unexpired_quantum_after_preemption() {
        let mut k = boot();
        let peer = 3;
        let high = 4;
        for slot in [CLIENT, peer] {
            k.set_scheduling(slot, Scheduling::new(SCHED_RR, 5).unwrap(), false);
        }
        k.rotate();
        assert_eq!(k.current, CLIENT);
        k.account_dispatch(0);
        k.account_trap(8000, false);
        assert_eq!(k.dispatch_quantum(), 2000);
        k.set_scheduling(high, Scheduling::new(SCHED_FIFO, 6).unwrap(), false);
        assert_eq!(k.realtime_next(), Some(high));
        k.tasks[high].state = State::Sleeping;
        k.rotate();
        assert_eq!(k.current, CLIENT);
        assert_eq!(k.dispatch_quantum(), 2000);
        k.account_dispatch(9000);
        k.account_trap(11_000, false);
        assert_eq!(k.realtime_next(), Some(peer));
    }

    #[test]
    fn queued_realtime_client_can_run_posix_and_active_backend() {
        let mut k = boot();
        let peer = 3;
        k.set_scheduling(CLIENT, Scheduling::new(SCHED_FIFO, 10).unwrap(), false);
        k.set_scheduling(peer, Scheduling::new(SCHED_FIFO, 9).unwrap(), false);
        k.tasks[CLIENT].state = State::Sending;
        k.calls.enqueue(CLIENT);
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.calls.remove(0);
        k.tasks[CLIENT].state = State::AwaitingReply;
        k.calls.bind(SERVER, CLIENT);
        k.tasks[SERVER].frame.regs[A] = k.tasks[ARCHIVE_SLOT].pid;
        k.call(ARCHIVE_SLOT, SERVER);
        assert_eq!(k.realtime_next(), Some(ARCHIVE_SLOT));
        k.receive(ARCHIVE_SLOT, super::super::Receive::Plain);
        assert_eq!(k.realtime_next(), Some(ARCHIVE_SLOT));
        k.tasks[ARCHIVE_SLOT].state = State::Receiving(super::super::Receive::Plain);
        k.tasks[SERVER].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.calls.release(SERVER);
        k.tasks[CLIENT].state = State::DeferredReply { restart: false };
        k.tasks[SERVER].state = State::Receiving(super::super::Receive::Plain);
        assert_eq!(k.realtime_next(), Some(peer));
        k.tasks[SERVER].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.tasks[CLIENT].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(CLIENT));
    }

    #[test]
    fn sporadic_syscall_limits_dispatch_and_timer_restores_nominal_priority() {
        use crate::scheduler::{BufferOperation, B, EX};
        use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_PROCESS_GET, SCHED_PROCESS_SET};

        let mut kernel = boot();
        let peer = 3;
        kernel.set_scheduling(peer, Scheduling::new(SCHED_FIFO, 5).unwrap(), false);
        kernel.current = CLIENT;
        kernel.sample_clock(100);
        let config = SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 15, period_us: 40 };
        let address = 0x20_000;
        let mut frame = kernel.tasks[CLIENT].frame;
        frame.regs[EX] = SCHEDULING_INFO;
        frame.regs[A] = 0;
        frame.regs[B..B + 4].copy_from_slice(&[SCHED_PROCESS_SET, SCHED_SPORADIC as u32, 10, address]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::ReadUser { address: from, output, .. } = op else { unreachable!() };
            assert_eq!(from, address);
            output.copy_from_slice(&config.encode());
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        assert_eq!(kernel.current, CLIENT);
        assert_eq!(kernel.timer_delay(), 15);

        kernel.account_dispatch(100);
        kernel.account_trap(115, false);
        kernel.sample_clock(115);
        kernel.rotate();
        assert_eq!(kernel.current, peer);
        assert_eq!(kernel.timer_delay(), 25);
        kernel.sample_clock(139);
        kernel.rotate();
        assert_eq!(kernel.current, peer);
        kernel.sample_clock(140);
        kernel.rotate();
        assert_eq!(kernel.current, CLIENT);
        assert_eq!(kernel.timer_delay(), 15);

        frame.regs[B..B + 4].copy_from_slice(&[SCHED_PROCESS_GET, 0, 0, address]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::WriteUser { address: to, bytes, .. } = op else { unreachable!() };
            assert_eq!(to, address);
            assert_eq!(bytes, config.encode());
            Ok(())
        });
        assert_eq!(kernel.tasks[CLIENT].frame.regs[EX], 0);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[..2], [SCHED_SPORADIC as u32, 10]);
    }

    fn sporadic_syscall_kernel() -> Kernel {
        let mut kernel = boot();
        kernel.sample_clock(100);
        let config = SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 15, period_us: 40 };
        kernel.set_scheduling(CLIENT, Scheduling::sporadic(10, config).unwrap(), false);
        kernel.set_scheduling(3, Scheduling::new(SCHED_FIFO, 5).unwrap(), false);
        kernel.rotate();
        assert_eq!(kernel.current, CLIENT);
        kernel.account_dispatch(100);
        kernel
    }

    fn account_ipc_trap(kernel: &mut Kernel, op: u32, endpoint: u32, words: [u32; 4], entered: u32, finished: u32) {
        use crate::scheduler::{B, EX};

        kernel.account_trap(entered, true);
        kernel.sample_clock(u64::from(entered));
        let mut frame = kernel.tasks[kernel.current].frame;
        frame.regs[EX] = op;
        frame.regs[A] = endpoint;
        frame.regs[B..B + 4].copy_from_slice(&words);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!());
        kernel.account_kernel(entered, u64::from(finished));
        kernel.account_dispatch(finished);
    }

    #[test]
    fn queued_sporadic_client_pays_for_admission_and_is_received_first() {
        use dcpu32_os_abi::CLOCK_MONOTONIC_US;

        let mut kernel = sporadic_syscall_kernel();
        let earlier = 4;
        kernel.tasks[earlier].frame.regs[A] = SERVER_PID;
        kernel.call(SERVER, earlier);
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [1, 2, 3, 4], 102, 103);
        assert_eq!(kernel.current, SERVER);
        assert_eq!(kernel.calls.owner(SERVER), None);
        assert_eq!(kernel.service_client(SERVER), None);
        assert_eq!(kernel.sporadic_admission(), Some(CLIENT));
        assert_eq!(kernel.dispatch_quantum(), 12);

        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 105, 107);
        assert_eq!(kernel.dispatch_quantum(), 8);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 7);
        assert_eq!(kernel.tasks[earlier].thread_cpu_us, 0);

        account_ipc_trap(&mut kernel, 2, 0, [0; 4], 110, 112);
        assert_eq!(kernel.calls.owner(SERVER), Some(CLIENT));
        assert_eq!(kernel.sporadic_admission(), None);
        assert_eq!(kernel.calls.pending(), [earlier]);
        assert_eq!(kernel.tasks[SERVER].frame.payload(), [1, 2, 3, 4]);
        assert_eq!(kernel.dispatch_quantum(), 3);
    }

    #[test]
    fn admission_stops_at_budget_exhaustion_and_is_revoked_when_the_call_is_removed() {
        let mut kernel = sporadic_syscall_kernel();
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        assert_eq!(kernel.current, SERVER);
        kernel.account_trap(115, false);
        kernel.sample_clock(115);
        kernel.rotate();
        assert_eq!(kernel.tasks[CLIENT].scheduling.assigned_priority(), 2);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.sporadic_admission(), None);
        assert_eq!(kernel.current, 3);
        assert_eq!(kernel.timer_delay(), 25);

        kernel.sample_clock(140);
        kernel.rotate();
        assert_eq!(kernel.current, SERVER);
        assert_eq!(kernel.sporadic_admission(), Some(CLIENT));
        assert_eq!(kernel.dispatch_quantum(), 15);
        kernel.calls.remove(0);
        assert_eq!(kernel.sporadic_admission(), None);
        assert_eq!(kernel.service_cpu_client(SERVER), None);
        assert_eq!(kernel.calls.owner(SERVER), None);
        kernel.rotate();
        assert_eq!(kernel.current, 3);
    }

    #[test]
    fn synchronous_posix_and_9p_work_share_the_callers_sporadic_budget() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{ARCHIVE_PID, CALL_EXCHANGE_BUFFER, CLOCK_MONOTONIC_US, SERVER_PID};

        let mut kernel = sporadic_syscall_kernel();
        for service in [SERVER, ARCHIVE_SLOT] {
            kernel.tasks[service].state = State::Receiving(Receive::Plain);
        }
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        assert_eq!(kernel.current, SERVER);
        assert_eq!(kernel.dispatch_quantum(), 12);

        account_ipc_trap(&mut kernel, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [24, 0, 0x60_000, 128], 106, 108);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.dispatch_quantum(), 7);
        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 111, 115);

        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.tasks[CLIENT].scheduling.assigned_priority(), 2);
        assert_eq!(kernel.current, 3);
        kernel.sample_clock(140);
        kernel.rotate();
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.dispatch_quantum(), 15);
    }

    #[test]
    fn queued_9p_work_charges_the_client_before_the_backend_receives() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{ARCHIVE_PID, CALL_EXCHANGE_BUFFER, CLOCK_MONOTONIC_US};

        let mut kernel = sporadic_syscall_kernel();
        kernel.tasks[SERVER].state = State::Receiving(Receive::Plain);
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        assert_eq!(kernel.current, SERVER);
        account_ipc_trap(&mut kernel, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [24, 0, 0x60_000, 128], 106, 108);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.tasks[SERVER].state, State::Sending);
        assert_eq!(kernel.calls.owner(SERVER), Some(CLIENT));
        assert_eq!(kernel.calls.owner(ARCHIVE_SLOT), None);
        assert_eq!(kernel.dispatch_quantum(), 7);

        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 110, 111);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 11);
        assert_eq!(kernel.dispatch_quantum(), 4);
        account_ipc_trap(&mut kernel, 2, 0, [0; 4], 112, 113);
        assert_eq!(kernel.calls.owner(ARCHIVE_SLOT), Some(SERVER));
        assert_eq!(kernel.dispatch_quantum(), 2);

        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 114, 115);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.tasks[CLIENT].scheduling.assigned_priority(), 2);
        assert_eq!(kernel.current, 3);
    }

    #[test]
    fn replacing_sporadic_budget_while_the_9p_backend_runs_preserves_order_and_charges_the_client() {
        use crate::scheduler::{BufferOperation, Receive};
        use dcpu32_os_abi::{sync::MUTEX_CEILING_SHIFT, ARCHIVE_PID, CALL_EXCHANGE_BUFFER};

        let mut kernel = sporadic_syscall_kernel();
        let ceiling = 20u32;
        kernel.acquire_ceiling(CLIENT, 0x20_000, 0, ceiling, &mut |operation| match operation {
            BufferOperation::ReadUser { output, .. } => {
                output.copy_from_slice(&(ceiling << MUTEX_CEILING_SHIFT).to_le_bytes());
                Ok(())
            }
            BufferOperation::ReleaseWord { .. } => Ok(()),
            _ => unreachable!(),
        });
        assert_eq!(kernel.mutex_priority_floor(CLIENT), ceiling as u8);
        for service in [SERVER, ARCHIVE_SLOT] {
            kernel.tasks[service].state = State::Receiving(Receive::Plain);
        }
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        account_ipc_trap(&mut kernel, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [24, 0, 0x60_000, 128], 106, 108);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.service_cpu_client(ARCHIVE_SLOT), Some(CLIENT));
        assert_eq!(kernel.dispatch_quantum(), 7);

        let order = kernel.tasks[CLIENT].scheduling.order;
        assert_ne!(order, 0);
        let params = SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 17, period_us: 40 };
        kernel.set_scheduling(CLIENT, Scheduling::sporadic(11, params).unwrap(), false);
        kernel.rotate();

        assert_eq!(kernel.tasks[CLIENT].scheduling.order, order);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.dispatch_quantum(), 17);
        kernel.account_trap(111, false);
        assert_eq!(kernel.dispatch_quantum(), 14);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 11);
    }

    #[test]
    fn queued_priority_cannot_raise_a_depleted_sporadic_transactions_backend() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{ARCHIVE_PID, CALL_EXCHANGE_BUFFER, SERVER_PID};

        let mut kernel = sporadic_syscall_kernel();
        let outsider = 4;
        for service in [SERVER, ARCHIVE_SLOT] {
            kernel.tasks[service].state = State::Receiving(Receive::Plain);
        }
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        account_ipc_trap(&mut kernel, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [24, 0, 0x60_000, 128], 106, 108);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        kernel.set_scheduling(outsider, Scheduling::new(SCHED_FIFO, 12).unwrap(), false);
        kernel.tasks[outsider].frame.regs[A] = SERVER_PID;
        kernel.call(SERVER, outsider);
        assert_eq!(kernel.tasks[outsider].state, State::Sending);

        kernel.account_trap(115, false);
        kernel.sample_clock(115);
        kernel.rotate();
        assert_eq!(kernel.tasks[CLIENT].scheduling.assigned_priority(), 2);
        assert_eq!(kernel.current, 3);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.tasks[outsider].thread_cpu_us, 0);

        kernel.sample_clock(140);
        kernel.rotate();
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.dispatch_quantum(), 15);
    }

    #[test]
    fn waiting_sporadic_priority_applies_only_when_the_broker_has_no_other_owner() {
        for deferred in [false, true] {
            let mut kernel = sporadic_syscall_kernel();
            let outsider = 4;
            let donor = kernel.tasks[CLIENT].scheduling;
            kernel.set_scheduling(outsider, donor.inherited(), false);
            kernel.set_scheduling(CLIENT, Scheduling::new(SCHED_FIFO, 3).unwrap(), false);
            kernel.tasks[CLIENT].state = State::AwaitingReply;
            kernel.calls.bind(SERVER, CLIENT);
            kernel.tasks[outsider].frame.regs[A] = dcpu32_os_abi::SERVER_PID;
            if deferred {
                kernel.tasks[outsider].state = State::DeferredReply { restart: false };
            } else {
                kernel.call(SERVER, outsider);
            }
            assert_eq!(kernel.realtime_next(), Some(3));

            kernel.calls.release(SERVER);
            kernel.tasks[CLIENT].state = State::Sleeping;
            assert_eq!(kernel.realtime_next(), Some(SERVER));
        }
    }

    #[test]
    fn deferring_the_posix_reply_ends_the_clients_sporadic_activation() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{CLOCK_MONOTONIC_US, DEFER_REPLY, SERVER_PID};

        let mut kernel = sporadic_syscall_kernel();
        kernel.tasks[SERVER].state = State::Receiving(Receive::Plain);
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        assert_eq!(kernel.current, SERVER);
        let client = kernel.tasks[CLIENT].pid;
        account_ipc_trap(&mut kernel, DEFER_REPLY, client, [0; 4], 105, 107);
        assert_eq!(kernel.calls.owner(SERVER), None);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 7);
        assert_eq!(kernel.sporadic_delay(), Some(33));

        assert_eq!(kernel.current, SERVER);
        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 114, 118);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 7);
        let (_, budget) = kernel.tasks[CLIENT].scheduling.sporadic.as_ref().unwrap();
        assert_eq!(budget.nominal_capacity(), 8);
        assert_eq!(budget.next_replenishment(), Some(140));
    }

    #[test]
    fn ready_deferred_completion_charges_cpu_without_reopening_the_reply_owner() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{
            process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU}, CLOCK_MONOTONIC_US, DEFER_REPLY, MAX_TASKS,
        };

        let mut kernel = sporadic_syscall_kernel();
        let pid = kernel.tasks[CLIENT].pid;
        kernel.tasks[SERVER].state = State::Receiving(Receive::Plain);
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        account_ipc_trap(&mut kernel, DEFER_REPLY, pid, [0; 4], 105, 107);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 7);
        assert_eq!(kernel.service_cpu_client(SERVER), None);

        account_ipc_trap(&mut kernel, SCHEDULING_INFO, SCHED_DEFERRED_CPU, [pid + MAX_TASKS as u32, 0, 0, 0], 108, 109);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 0);
        account_ipc_trap(&mut kernel, SCHEDULING_INFO, SCHED_DEFERRED_CPU, [pid, 0, 0, 0], 110, 111);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 1);
        assert_eq!(kernel.calls.owner(SERVER), None);
        assert_eq!(kernel.service_client(SERVER), None);
        assert_eq!(kernel.service_cpu_client(SERVER), Some(CLIENT));
        assert_eq!(kernel.dispatch_quantum(), 8);

        account_ipc_trap(&mut kernel, CLOCK_MONOTONIC_US, 0, [0; 4], 113, 116);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 12);
        assert_eq!(kernel.dispatch_quantum(), 3);
        account_ipc_trap(&mut kernel, 3, pid, [0, 42, 0, 0], 117, 119);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.tasks[CLIENT].frame.payload()[1], 42);
        assert_eq!(kernel.service_cpu_client(SERVER), None);
        assert_eq!(kernel.current, 3);
        kernel.tasks[CLIENT].state = State::DeferredReply { restart: false };
        assert_eq!(kernel.service_cpu_client(SERVER), None);
    }

    #[test]
    fn deferred_9p_work_adopts_sporadic_budget_when_selected_client_changes_policy() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{
            process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU}, ARCHIVE_PID, CALL_EXCHANGE_BUFFER, DEFER_REPLY,
        };

        let mut kernel = sporadic_syscall_kernel();
        let pid = kernel.tasks[CLIENT].pid;
        for service in [SERVER, ARCHIVE_SLOT] {
            kernel.tasks[service].state = State::Receiving(Receive::Plain);
        }
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        account_ipc_trap(&mut kernel, DEFER_REPLY, pid, [0; 4], 105, 107);
        assert_eq!(kernel.current, SERVER);
        kernel.set_scheduling(CLIENT, Scheduling::NORMAL, false);
        for slot in [3, 4] {
            kernel.tasks[slot].state = State::Sleeping;
        }
        account_ipc_trap(&mut kernel, SCHEDULING_INFO, SCHED_DEFERRED_CPU, [pid, 0, 0, 0], 108, 109);
        assert_eq!(kernel.tasks[SERVER].frame.payload()[0], 1);
        assert_eq!(kernel.service_cpu_client(SERVER), None);
        account_ipc_trap(&mut kernel, CALL_EXCHANGE_BUFFER, ARCHIVE_PID, [24, 0, 0x60_000, 128], 110, 112);
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.service_cpu_client(ARCHIVE_SLOT), Some(SERVER));

        let params = SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 17, period_us: 40 };
        kernel.set_scheduling(CLIENT, Scheduling::sporadic(11, params).unwrap(), false);
        kernel.rotate();
        assert_eq!(kernel.current, ARCHIVE_SLOT);
        assert_eq!(kernel.service_cpu_client(ARCHIVE_SLOT), Some(CLIENT));
        assert_eq!(kernel.dispatch_quantum(), 17);
        kernel.account_trap(115, false);
        assert_eq!(kernel.dispatch_quantum(), 14);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 10);
    }

    #[test]
    fn deferred_cancellation_revokes_the_selected_cpu_client() {
        use crate::scheduler::Receive;
        use dcpu32_os_abi::{process::{SCHEDULING_INFO, SCHED_DEFERRED_CPU}, DEFER_REPLY};

        let mut kernel = sporadic_syscall_kernel();
        let pid = kernel.tasks[CLIENT].pid;
        kernel.tasks[SERVER].state = State::Receiving(Receive::Plain);
        account_ipc_trap(&mut kernel, 1, SERVER_PID, [0; 4], 102, 103);
        account_ipc_trap(&mut kernel, DEFER_REPLY, pid, [0; 4], 105, 107);
        account_ipc_trap(&mut kernel, SCHEDULING_INFO, SCHED_DEFERRED_CPU, [pid, 0, 0, 0], 108, 109);
        assert_eq!(kernel.service_cpu_client(SERVER), Some(CLIENT));

        kernel.deferred_interrupts |= 1 << CLIENT;
        assert_eq!(kernel.service_cpu_client(SERVER), None);
        assert!(!kernel.set_deferred_cpu_client(pid));
        kernel.account_trap(114, false);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 7);
        assert_eq!(kernel.calls.owner(SERVER), None);
    }

    #[test]
    fn syscall_system_time_can_exhaust_a_sporadic_budget() {
        use crate::scheduler::EX;

        let mut kernel = sporadic_syscall_kernel();
        kernel.account_trap(104, true);
        kernel.sample_clock(104);
        let mut frame = kernel.tasks[CLIENT].frame;
        frame.regs[EX] = dcpu32_os_abi::CLOCK_MONOTONIC_US;
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!());
        kernel.account_kernel(104, 115);

        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.tasks[CLIENT].scheduling.assigned_priority(), 2);
        assert_eq!(kernel.current, 3);
        assert_eq!(kernel.sporadic_delay(), Some(25));
    }

    #[test]
    fn blocking_syscall_charges_system_time_before_closing_the_activation() {
        use crate::scheduler::{B, EX};

        let mut kernel = sporadic_syscall_kernel();
        kernel.account_trap(104, true);
        kernel.sample_clock(104);
        let mut frame = kernel.tasks[CLIENT].frame;
        frame.regs[EX] = dcpu32_os_abi::CLOCK_SLEEP_US;
        frame.regs[A] = 0;
        frame.regs[B..B + 4].copy_from_slice(&[20, 0, 0, 0]);
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |_| unreachable!());
        assert_eq!(kernel.tasks[CLIENT].state, State::Sleeping);
        kernel.account_kernel(104, 112);
        assert_eq!(kernel.current, 3);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 12);

        kernel.sample_clock(124);
        kernel.rotate();
        assert_eq!(kernel.current, CLIENT);
        assert_eq!(kernel.dispatch_quantum(), 3);
        kernel.sample_clock(140);
        kernel.rotate();
        assert_eq!(kernel.dispatch_quantum(), 15);
    }

    #[test]
    fn replacing_sporadic_parameters_starts_with_a_fresh_budget() {
        use crate::scheduler::{BufferOperation, B, EX};
        use dcpu32_os_abi::process::{SCHEDULING_INFO, SCHED_PROCESS_SET};

        let mut kernel = sporadic_syscall_kernel();
        kernel.account_trap(104, true);
        kernel.sample_clock(104);
        let mut frame = kernel.tasks[CLIENT].frame;
        frame.regs[EX] = SCHEDULING_INFO;
        frame.regs[A] = 0;
        frame.regs[B..B + 4].copy_from_slice(&[SCHED_PROCESS_SET, SCHED_SPORADIC as u32, 10, 0x20_000]);
        let params = SporadicParams { low_priority: 2, max_replenishments: 2, budget_us: 20, period_us: 40 };
        kernel.trap(frame, |_, _| unreachable!(), |_| unreachable!(), |op| {
            let BufferOperation::ReadUser { output, .. } = op else { unreachable!() };
            output.copy_from_slice(&params.encode());
            Ok(())
        });
        kernel.account_kernel(104, 115);
        assert_eq!(kernel.tasks[CLIENT].thread_cpu_us, 15);
        assert_eq!(kernel.current, CLIENT);
        assert_eq!(kernel.dispatch_quantum(), 20);
    }
}
