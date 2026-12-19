//! Fixed-size CPU batches. The assignment is independent of PSCI and MMIO.
//! Each job owns a disjoint stream, so no shared counter or lock is required.
pub const JOBS: usize = 32;

/// The selected task must be runnable on CPU 0 even if a remote mapping
/// is rejected. Cold launches still need all-or-nothing entry.
pub fn independent_start(selected_valid: bool, remote: u32, parked: u32) -> bool {
    selected_valid && remote.count_ones() >= 2 && remote & !parked == 0
}

#[test]
fn independent_start_requires_a_valid_fallback_and_every_target_online() {
    assert!(independent_start(true, 0x06, 0xfe));
    assert!(independent_start(true, 0x86, 0xfe));
    assert!(!independent_start(true, 0x86, 0x7e));
    assert!(!independent_start(false, 0x86, 0xfe));
    assert!(!independent_start(true, 0, 0xfe));
    assert!(!independent_start(true, 2, 0xfe));
}

pub fn jobs(cpu: usize, count: usize) -> impl Iterator<Item = usize> {
    (cpu..JOBS).step_by(count)
}

/// Two dependent halves of a deterministic integer workload.
#[inline(never)]
pub fn advance(mut x: u32) -> u32 {
    for _ in 0..8192 {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
    }
    x
}

pub fn reference() -> u32 {
    (1..=JOBS as u32).map(|id| advance(advance(id))).fold(0, u32::wrapping_add)
}

#[test]
fn assignments_cover_each_job_exactly_once() {
    for n in 1..=8 {
        let mut seen = [false; JOBS];
        let mut sum = 0u32;
        for cpu in 0..n {
            for id in jobs(cpu, n) {
                assert!(!seen[id]);
                seen[id] = true;
                sum = sum.wrapping_add(advance(advance(id as u32 + 1)));
            }
        }
        assert!(seen.into_iter().all(|v| v));
        assert_eq!(sum, reference());
    }
}

/// Maximum simultaneous nonempty [start, end) intervals on one timebase.
/// With at most eight lanes, checking each start avoids sorting or storage.
pub fn peak_overlap<T>(workers: &[T], interval: impl Fn(&T) -> (u64, u64)) -> u32 {
    workers.iter().map(|worker| {
        let (at, _) = interval(worker);
        workers.iter().filter(|other| {
            let (start, end) = interval(other);
            start <= at && at < end
        }).count() as u32
    }).max().unwrap_or(0)
}

#[test]
fn peak_distinguishes_assignment_from_concurrency() {
    let peak = |spans: &[(u64, u64)]| peak_overlap(spans, |&span| span);
    assert_eq!(peak(&[]), 0);
    assert_eq!(peak(&[(4, 4), (7, 5)]), 0);
    assert_eq!(peak(&[(5, 9), (1, 5), (9, 12)]), 1);
    assert_eq!(peak(&[(4, 7), (0, 9), (4, 5), (5, 6), (5, 5)]), 3);
    assert_eq!(peak(&[(u64::MAX - 1, u64::MAX); 7]), 7);
    let mut full = [(10, 20); 8];
    full[0] = (19, 21);
    assert_eq!(peak(&full), 8);
    full[0] = (20, 21);
    assert_eq!(peak(&full), 7);
}
