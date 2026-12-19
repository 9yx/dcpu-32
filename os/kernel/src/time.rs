//! Per-dispatch clock arithmetic independent of the hardware counter.
/// Immutable timing decision handed to a CPU before it starts running.
/// CPU time starts at user dispatch, wall time at the last clock sample.
#[derive(Clone, Copy)]
pub struct DispatchTimer {
    sample: u64,
    delay: u32,
    quantum: u32,
    weight: u32,
    expected: u32,
}

impl DispatchTimer {
    pub(crate) fn new(sample: u64, delay: u32, quantum: u32) -> Self {
        Self { sample, delay, quantum, weight: quantum, expected: quantum }
    }

    // Nice determines weight. Used CPU time and alarms only cap the grant.
    pub(crate) fn weighted(self, weight: u32) -> Self {
        Self { weight, expected: weight, ..self }
    }

    pub(crate) fn with_demand(self, expected: u32) -> Self { Self { expected, ..self } }
    pub(crate) fn expected_us(self) -> u32 { self.expected }

    pub(crate) fn weight(self) -> u32 { self.weight }

    pub(crate) fn limit(&mut self, share: u32) -> bool {
        let old = self.quantum;
        self.quantum = old.min(share);
        self.quantum < old
    }

    pub fn deadline(self, dispatch_at: u64) -> u64 {
        let latency = dispatch_at.wrapping_sub(self.sample);
        let budget = latency.saturating_add(u64::from(self.quantum));
        self.sample.wrapping_add(budget.min(u64::from(self.delay)))
    }

    /// Only time spent running consumes the CPU grant. The absolute
    /// wall deadline keeps advancing while another task owns this CPU.
    pub fn after_yield(mut self, used: u32, now: u64) -> Option<Self> {
        if used >= self.quantum || now.wrapping_sub(self.sample) >= u64::from(self.delay) {
            return None;
        }
        self.quantum -= used;
        Some(self)
    }
}

#[test]
fn yield_never_renews_a_shared_budget_or_wall_deadline() {
    let mut timer = DispatchTimer::new(1000, 9000, 10000);
    timer.limit(5000);
    let rest = timer.after_yield(2000, 6000).unwrap();
    assert_eq!(rest.deadline(6000), 9000);
    assert_eq!(rest.deadline(8000), 10000);
    assert!(timer.after_yield(5000, 6000).is_none());
    assert!(timer.after_yield(1, 10000).is_none());
    let wrapped = DispatchTimer::new(u64::MAX - 4, 8, 10);
    assert!(wrapped.after_yield(1, 3).is_none());
    assert_eq!(wrapped.after_yield(1, 1).unwrap().deadline(1), 3);
}

#[test]
fn wall_deadline_survives_counter_wrap_and_dispatch_latency() {
    let timer = DispatchTimer::new(u64::MAX - 4, 10, 3);
    assert_eq!(timer.deadline(u64::MAX - 1), 1);
    assert_eq!(timer.deadline(4), 5);
    assert_eq!(timer.deadline(7), 5);
}
