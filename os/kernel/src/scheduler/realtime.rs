//! POSIX realtime run order and priority inheritance for synchronous IPC.
use super::{backend_slots, Kernel, SERVER, State, A};
use dcpu32_os_abi::process::{SCHED_FIFO, SCHED_OTHER, SCHED_RR, SCHED_RT_MAX};

const RR_QUANTUM_US: u32 = 10_000;

#[derive(Clone, Copy)]
pub(super) struct Scheduling {
    pub policy: i32,
    pub priority: u8,
    order: i64,
    remaining: u32,
}

impl Scheduling {
    pub const NORMAL: Self = Self { policy: SCHED_OTHER, priority: 0, order: 0, remaining: RR_QUANTUM_US };

    pub fn new(policy: i32, priority: i32) -> Option<Self> {
        match (policy, priority) {
            (SCHED_OTHER, 0) => Some(Self::NORMAL),
            (SCHED_FIFO | SCHED_RR, 1..=SCHED_RT_MAX) => {
                Some(Self { policy, priority: priority as u8, ..Self::NORMAL })
            }
            _ => None,
        }
    }

    pub fn inherited(self) -> Self {
        Self { order: 0, remaining: RR_QUANTUM_US, ..self }
    }

    pub fn interval(self, nice: i8) -> u32 {
        match self.policy {
            SCHED_RR => RR_QUANTUM_US,
            SCHED_FIFO => 0,
            _ => super::clock::quantum_us(nice),
        }
    }

    pub fn dispatch_limit(self, nice: i8) -> u32 {
        if self.policy == SCHED_RR { self.remaining } else { super::clock::quantum_us(nice) }
    }
}

pub(super) struct RealtimeQueue {
    tasks: u32,
    head: i64,
    tail: i64,
}

impl RealtimeQueue {
    pub const EMPTY: Self = Self { tasks: 0, head: 0, tail: 0 };
}

type Rank = (u8, core::cmp::Reverse<i64>);

impl Kernel {
    pub(super) fn highest_deferred_priority(&self, candidates: u32) -> u32 {
        let (_, inherited) = self.inherited_mutex_priorities();
        let mut candidates = candidates & !self.deferred_interrupts;
        let mut selected = 0;
        let mut priority = 0;
        while candidates != 0 {
            let slot = candidates.trailing_zeros() as usize;
            let bit = 1 << slot;
            candidates &= !bit;
            let task = &self.tasks[slot];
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
        let preserve_order = old.priority != scheduling.priority && {
            let (_, inherited) = self.inherited_mutex_priorities();
            self.mutex_priority_floor(slot).max(inherited[slot]) > old.priority
        };
        let scheduling = if preserve_order {
            Scheduling { order: old.order, ..scheduling }
        } else {
            scheduling
        };
        self.tasks[slot].scheduling = scheduling;
        if scheduling.priority == 0 {
            self.realtime_queue.tasks &= !(1 << slot);
            return;
        }
        self.realtime_queue.tasks |= 1 << slot;
        if !preserve_order && self.tasks[slot].runnable() {
            if change_priority_only && scheduling.priority < old.priority {
                self.realtime_queue.head -= 1;
                self.tasks[slot].scheduling.order = self.realtime_queue.head;
            } else {
                self.realtime_tail(slot);
            }
        }
    }

    pub(super) fn track_inherited_scheduling(&mut self, slot: usize) {
        if self.tasks[slot].scheduling.priority != 0 {
            self.realtime_queue.tasks |= 1 << slot;
        }
    }

    pub(super) fn realtime_tail(&mut self, slot: usize) {
        if self.mutex_priority_floor(slot) != 0 {
            self.realtime_queue.tail += 1;
            let scheduling = &mut self.tasks[slot].scheduling;
            scheduling.order = self.realtime_queue.tail;
            scheduling.remaining = RR_QUANTUM_US;
        }
    }

    pub(super) fn charge_round_robin(&mut self, slot: usize, elapsed: u32) {
        let scheduling = &mut self.tasks[slot].scheduling;
        if scheduling.policy == SCHED_RR {
            scheduling.remaining = scheduling.remaining.saturating_sub(elapsed);
            if scheduling.remaining == 0 {
                self.realtime_tail(slot);
            }
        }
    }

    fn rank(&self, slot: usize, inherited: u8) -> Rank {
        let scheduling = self.tasks[slot].scheduling;
        (self.mutex_priority_floor(slot).max(inherited), core::cmp::Reverse(scheduling.order))
    }

    pub(super) fn realtime_next(&mut self) -> Option<usize> {
        let mut remaining = self.realtime_queue.tasks | self.priority_ceiling.active();
        if remaining == 0 {
            return None;
        }
        let (boosted, inherited) = self.inherited_mutex_priorities();
        remaining |= boosted;
        let mut best = ((0, core::cmp::Reverse(0)), None);
        let mut service_rank = (0, core::cmp::Reverse(0));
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
            if task.runnable() && !self.eligible(slot){continue}
            if task.runnable() {
                if task.scheduling.order == 0 && self.mutex_priority_floor(slot) != 0 {
                    self.realtime_tail(slot);
                }
                let rank = self.rank(slot, inherited[slot]);
                if rank > best.0 {
                    best = (rank, Some(slot));
                }
            } else {
                // Capture the position for IPC donation before requeuing on wake.
                if !task.stopped
                    && (self.reply_owner[SERVER] == Some(slot)
                        || matches!(task.state, State::DeferredReply { .. })
                        || (task.state == State::Sending && self.pending[..self.pending_count].contains(&slot)))
                {
                    service_rank = service_rank.max(self.rank(slot, inherited[slot]));
                }
                self.tasks[slot].scheduling.order = 0;
            }
        }
        if service_rank > best.0 {
            // Complete the active transaction before entering the next receive.
            // A backend receives the same rank while serving the POSIX endpoint.
            for slot in backend_slots(self.services).chain([SERVER]) {
                let server = &self.tasks[SERVER];
                let queued = server.state == State::Sending && server.frame.regs[A] == self.tasks[slot].pid;
                if self.tasks[slot].runnable()
                    && (slot == SERVER || self.reply_owner[slot] == Some(SERVER) || queued)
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
    use crate::scheduler::{ARCHIVE_SLOT, CLIENT};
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
        k.pending[0] = CLIENT;
        k.pending_count = 1;
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.pending_count = 0;
        k.tasks[CLIENT].state = State::AwaitingReply;
        k.reply_owner[SERVER] = Some(CLIENT);
        k.tasks[SERVER].state = State::Sending;
        k.tasks[SERVER].frame.regs[A] = k.tasks[ARCHIVE_SLOT].pid;
        assert_eq!(k.realtime_next(), Some(ARCHIVE_SLOT));
        k.tasks[SERVER].state = State::AwaitingReply;
        k.reply_owner[ARCHIVE_SLOT] = Some(SERVER);
        assert_eq!(k.realtime_next(), Some(ARCHIVE_SLOT));
        k.tasks[ARCHIVE_SLOT].state = State::Receiving(super::super::Receive::Plain);
        k.tasks[SERVER].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.reply_owner[SERVER] = None;
        k.tasks[CLIENT].state = State::DeferredReply { restart: false };
        k.tasks[SERVER].state = State::Receiving(super::super::Receive::Plain);
        assert_eq!(k.realtime_next(), Some(peer));
        k.tasks[SERVER].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(SERVER));
        k.tasks[CLIENT].state = State::Ready;
        assert_eq!(k.realtime_next(), Some(CLIENT));
    }
}
