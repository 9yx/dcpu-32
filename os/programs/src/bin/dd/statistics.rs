use core::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use dcpu32_programs::io::{number, write_all};
#[cfg(target_arch = "dcpu32")]
use dcpu32_user::signal::{raise, sigaction, SigAction, SA_RESETHAND, SIGINT};

#[derive(Default)]
pub struct Statistics {
    counts: [u64; 5],
}

static ACTIVE: AtomicUsize = AtomicUsize::new(0);
static SNAPSHOTS: [[AtomicU32; 10]; 2] = [const { [const { AtomicU32::new(0) }; 10] }; 2];

impl Statistics {
    pub fn input(&mut self, complete: bool) {
        self.counts[usize::from(!complete)] += 1;
        self.publish();
    }

    pub fn output(&mut self, complete: bool) {
        self.counts[2 + usize::from(!complete)] += 1;
        self.publish();
    }

    pub fn truncated(&mut self, count: u64) {
        if self.counts[4] != count {
            self.counts[4] = count;
            self.publish();
        }
    }

    pub fn report(&self) {
        let _ = self.write();
    }

    fn write(&self) -> Result<(), u32> {
        self.line(0, b" records in\n")?;
        self.line(2, b" records out\n")?;
        let truncated = self.counts[4];
        if truncated != 0 {
            write_all(2, number(truncated, &mut [0; 20]))?;
            write_all(2, if truncated == 1 { b" truncated record\n" } else { b" truncated records\n" })?;
        }
        Ok(())
    }

    fn line(&self, index: usize, suffix: &[u8]) -> Result<(), u32> {
        write_all(2, number(self.counts[index], &mut [0; 20]))?;
        write_all(2, b"+")?;
        write_all(2, number(self.counts[index + 1], &mut [0; 20]))?;
        write_all(2, suffix)
    }

    fn publish(&self) {
        // Only the main thread publishes. A signal sees either complete snapshot.
        let next = 1 - ACTIVE.load(Ordering::Relaxed);
        for (pair, &count) in SNAPSHOTS[next].chunks_exact(2).zip(&self.counts) {
            pair[0].store(count as u32, Ordering::Relaxed);
            pair[1].store((count >> 32) as u32, Ordering::Relaxed);
        }
        ACTIVE.store(next, Ordering::Release);
    }
}

#[cfg(target_arch = "dcpu32")]
pub fn install_interrupt_handler() -> Result<(), u32> {
    if !sigaction(SIGINT, None)?.is_ignored() {
        sigaction(SIGINT, Some(SigAction::handler(interrupted, 0, SA_RESETHAND)))?;
    }
    Ok(())
}

#[cfg(target_arch = "dcpu32")]
extern "C" fn interrupted(_: i32) {
    let source = &SNAPSHOTS[ACTIVE.load(Ordering::Acquire)];
    let mut snapshot = Statistics::default();
    for (count, pair) in snapshot.counts.iter_mut().zip(source.chunks_exact(2)) {
        *count = u64::from(pair[0].load(Ordering::Relaxed))
            | (u64::from(pair[1].load(Ordering::Relaxed)) << 32);
    }
    snapshot.report();
    let _ = raise(SIGINT);
}
