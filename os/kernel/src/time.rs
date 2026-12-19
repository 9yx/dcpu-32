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
}

#[test]
fn wall_deadline_survives_counter_wrap_and_dispatch_latency() {
    let timer = DispatchTimer::new(u64::MAX - 4, 10, 3);
    assert_eq!(timer.deadline(u64::MAX - 1), 1);
    assert_eq!(timer.deadline(4), 5);
    assert_eq!(timer.deadline(7), 5);
}
