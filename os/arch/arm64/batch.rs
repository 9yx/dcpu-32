//! Fixed-size CPU batches. The assignment is independent of PSCI and MMIO.
//! Each job owns a disjoint stream, so no shared counter or lock is required.
pub const JOBS: usize = 32;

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
