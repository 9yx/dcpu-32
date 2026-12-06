//! Execution capacity and replenishment for POSIX SCHED_SPORADIC.
//!
//! The run queue supplies monotonic timestamps and reports when a thread
//! enters the nominal-priority queue or leaves it to block.

const SS_REPL_MAX: usize = dcpu32_os_abi::process::SS_REPL_MAX as usize;

#[derive(Clone, Copy)]
struct Activation {
    deadline: u64,
    consumed: u64,
}

#[derive(Clone, Copy)]
pub(super) struct SporadicBudget {
    initial: u64,
    period: u64,
    available: u64,
    activation: Option<Activation>,
    replenishments: [Activation; SS_REPL_MAX],
    head: usize,
    pending: usize,
    max_pending: usize,
}

impl SporadicBudget {
    pub(super) fn new(initial: u64, period: u64, max_pending: usize) -> Option<Self> {
        if initial == 0 || initial > period || !(1..=SS_REPL_MAX).contains(&max_pending) {
            return None;
        }
        Some(Self {
            initial,
            period,
            available: initial,
            activation: None,
            replenishments: [Activation { deadline: 0, consumed: 0 }; SS_REPL_MAX],
            head: 0,
            pending: 0,
            max_pending,
        })
    }

    /// Available execution time at the nominal priority, in microseconds.
    pub(super) fn nominal_capacity(&self) -> u64 {
        if self.pending == self.max_pending { 0 } else { self.available }
    }

    pub(super) fn active_capacity(&self) -> u64 {
        if self.activation.is_some() { self.available } else { 0 }
    }

    pub(super) fn parameters(&self) -> (u64, u64, usize) {
        (self.initial, self.period, self.max_pending)
    }

    pub(super) fn reset(&mut self) {
        self.available = self.initial;
        self.activation = None;
        self.head = 0;
        self.pending = 0;
    }

    /// The caller can leave an activation open across any number of preemptions.
    pub(super) fn activate(&mut self, now: u64) {
        if self.nominal_capacity() != 0 && self.activation.is_none() {
            self.activation = Some(Activation {
                deadline: now.saturating_add(self.period),
                consumed: 0,
            });
        }
    }

    /// Charge only executed time. Returns true on exhaustion so the scheduler
    /// can requeue the thread at the low priority before applying due refills.
    pub(super) fn charge(&mut self, elapsed: u64) -> bool {
        let Some(activation) = self.activation.as_mut() else { return false };
        activation.consumed = activation.consumed.saturating_add(elapsed);
        self.available = self.available.saturating_sub(elapsed);
        if self.available == 0 {
            self.end_activation();
            return true;
        }
        false
    }

    /// Commit the execution accumulated since activation when the thread blocks
    /// or exhausts its capacity.
    pub(super) fn end_activation(&mut self) {
        if let Some(activation) = self.activation.take().filter(|entry| entry.consumed != 0) {
            // An activation can start only with a free entry. While it is open,
            // replenishment can free entries but nothing else can enqueue one.
            let tail = (self.head + self.pending) % self.max_pending;
            self.replenishments[tail] = activation;
            self.pending += 1;
        }
    }

    pub(super) fn next_replenishment(&self) -> Option<u64> {
        (self.pending != 0).then(|| self.replenishments[self.head].deadline)
    }

    /// Apply all due replenishments and report a promotion to nominal priority.
    pub(super) fn replenish(&mut self, now: u64) -> bool {
        let was_low = self.nominal_capacity() == 0;
        while self.next_replenishment().is_some_and(|deadline| deadline <= now) {
            let amount = self.replenishments[self.head].consumed;
            self.available = self.available.saturating_add(amount).min(self.initial);
            self.head = (self.head + 1) % self.max_pending;
            self.pending -= 1;
        }
        was_low && self.nominal_capacity() != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preemption_preserves_activation_and_charges_only_execution() {
        let mut budget = SporadicBudget::new(30, 100, 4).unwrap();
        budget.activate(10);
        assert!(!budget.charge(7));
        assert_eq!(budget.next_replenishment(), None);
        budget.activate(50);
        assert!(!budget.charge(5));
        budget.end_activation();
        assert_eq!(budget.nominal_capacity(), 18);
        assert_eq!(budget.next_replenishment(), Some(110));
        assert!(!budget.replenish(109));
        assert_eq!(budget.nominal_capacity(), 18);
        assert!(!budget.replenish(110));
        assert_eq!(budget.nominal_capacity(), 30);
    }

    #[test]
    fn a_full_queue_demotes_even_when_capacity_remains() {
        let mut budget = SporadicBudget::new(30, 100, 2).unwrap();
        for now in [10, 20] {
            budget.activate(now);
            assert!(!budget.charge(3));
            budget.end_activation();
        }
        assert_eq!(budget.nominal_capacity(), 0);
        budget.activate(40);
        assert!(!budget.charge(12));
        assert!(!budget.replenish(109));
        assert!(budget.replenish(110));
        assert_eq!(budget.nominal_capacity(), 27);
        budget.activate(110);
        assert!(!budget.charge(1));
        budget.end_activation();
        assert_eq!(budget.nominal_capacity(), 0);
        assert_eq!(budget.next_replenishment(), Some(120));
        assert!(budget.replenish(210));
        assert_eq!(budget.nominal_capacity(), 30);
        assert_eq!(budget.next_replenishment(), None);
    }

    #[test]
    fn exhaustion_replenishes_immediately_if_the_activation_deadline_passed() {
        let mut budget = SporadicBudget::new(5, 10, 1).unwrap();
        budget.activate(100);
        assert!(!budget.charge(2));
        assert!(budget.charge(4));
        assert_eq!(budget.nominal_capacity(), 0);
        assert_eq!(budget.next_replenishment(), Some(110));
        assert!(budget.replenish(115));
        assert_eq!(budget.nominal_capacity(), 5);
    }

    #[test]
    fn zero_execution_does_not_consume_a_replenishment_entry() {
        let mut budget = SporadicBudget::new(5, 10, 1).unwrap();
        budget.activate(100);
        budget.end_activation();
        assert_eq!(budget.next_replenishment(), None);
        assert_eq!(budget.nominal_capacity(), 5);
    }

    #[test]
    fn rejects_invalid_budget_period_and_queue_length() {
        assert!(SporadicBudget::new(0, 100, 1).is_none());
        assert!(SporadicBudget::new(101, 100, 1).is_none());
        assert!(SporadicBudget::new(100, 100, 0).is_none());
        assert!(SporadicBudget::new(100, 100, SS_REPL_MAX + 1).is_none());
        assert!(SporadicBudget::new(100, 100, SS_REPL_MAX).is_some());
    }
}
