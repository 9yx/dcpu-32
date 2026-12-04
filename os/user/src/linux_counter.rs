//! Standalone state for Linux `eventfd` and `timerfd` descriptors.
//!
//! The broker owns descriptor lifetime and wakeups. This module only keeps the
//! counter or timer state, so its rules can be tested on the host. Times are
//! microseconds on the clock selected by the caller.

use crate::{EAGAIN, EINVAL, EOVERFLOW};

const MAX_COUNTER: u64 = u64::MAX - 1;

#[derive(Clone, Copy)]
pub(crate) enum Counter {
    Event {
        count: u64,
        semaphore: bool,
    },
    Timer {
        clock: i32,
        armed_clock: i32,
        deadline: Option<u64>,
        interval: u64,
    },
}
impl Counter {
    pub(crate) fn event(initial: u32, semaphore: bool) -> Self {
        Self::Event {
            count: initial.into(),
            semaphore,
        }
    }
    pub(crate) fn timer(clock: i32) -> Result<Self, u32> {
        if !matches!(clock, 0 | 1 | 7) {
            return Err(EINVAL);
        }
        Ok(Self::Timer {
            clock,
            armed_clock: 1,
            deadline: None,
            interval: 0,
        })
    }
    pub(crate) fn clock(&self) -> i32 {
        match self {
            Self::Event { .. } => 1,
            Self::Timer { armed_clock, .. } => *armed_clock,
        }
    }
    pub(crate) fn arm_clock(&self, absolute: bool) -> i32 {
        match self {
            Self::Timer { clock, .. } if absolute => *clock,
            _ => 1,
        }
    }
    pub(crate) fn poll(&self, now: u64) -> i16 {
        use crate::poll::{POLLIN, POLLOUT};
        match self {
            Self::Event { count, .. } => {
                i16::from(*count != 0) * POLLIN | i16::from(*count < MAX_COUNTER) * POLLOUT
            }
            Self::Timer { deadline, .. } => i16::from(deadline.is_some_and(|d| now >= d)) * POLLIN,
        }
    }
    pub(crate) fn read(&mut self, now: u64) -> Result<u64, u32> {
        match self {
            Self::Event { count, semaphore } => {
                if *count == 0 {
                    return Err(EAGAIN);
                }
                if *semaphore {
                    *count -= 1;
                    Ok(1)
                } else {
                    Ok(core::mem::take(count))
                }
            }
            Self::Timer {
                deadline, interval, ..
            } => {
                let due = deadline.filter(|&d| d <= now).ok_or(EAGAIN)?;
                let n = if *interval == 0 {
                    1
                } else {
                    (now - due) / *interval + 1
                };
                *deadline = if *interval == 0 {
                    None
                } else {
                    interval.checked_mul(n).and_then(|d| due.checked_add(d))
                };
                Ok(n)
            }
        }
    }
    pub(crate) fn write(&mut self, n: u64) -> Result<(), u32> {
        let Self::Event { count, .. } = self else {
            return Err(EINVAL);
        };
        if n == u64::MAX {
            return Err(EINVAL);
        }
        if n > MAX_COUNTER - *count {
            return Err(EAGAIN);
        }
        *count += n;
        Ok(())
    }
    pub(crate) fn get_time(&self, now: u64) -> Result<(u64, u64), u32> {
        let Self::Timer {
            interval, deadline, ..
        } = self
        else {
            return Err(EINVAL);
        };
        let remaining = match *deadline {
            None => 0,
            Some(d) if now < d => d - now,
            Some(d) if *interval != 0 => interval - (now - d) % interval,
            _ => 0,
        };
        Ok((remaining, *interval))
    }
    pub(crate) fn set_time(
        &mut self,
        now: u64,
        start_now: u64,
        absolute: bool,
        first: u64,
        period: u64,
    ) -> Result<(u64, u64), u32> {
        let old = self.get_time(now)?;
        let new = if first == 0 {
            None
        } else if absolute {
            Some(first)
        } else {
            Some(start_now.checked_add(first).ok_or(EOVERFLOW)?)
        };
        let selected = self.arm_clock(absolute);
        let Self::Timer {
            interval,
            deadline,
            armed_clock,
            ..
        } = self
        else {
            return Err(EINVAL);
        };
        *armed_clock = selected;
        *deadline = new;
        *interval = period;
        Ok(old)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_expirations_and_atomic_rearm() {
        let mut t = Counter::timer(1).unwrap();
        assert_eq!(t.set_time(50, 50, true, 20, 10), Ok((0, 0)));
        assert_eq!(t.get_time(52), Ok((8, 10)));
        assert_eq!(t.read(52), Ok(4));
        assert_eq!(t.set_time(52, 52, false, u64::MAX, 0), Err(EOVERFLOW));
        assert_eq!(t.read(60), Ok(1));
        assert_eq!(t.set_time(61, 61, false, 0, 0), Ok((9, 10)));
    }
    #[test]
    fn relative_realtime_timers_follow_elapsed_time() {
        let mut t = Counter::timer(0).unwrap();
        assert_eq!(t.arm_clock(false), 1);
        t.set_time(20, 20, false, 15, 0).unwrap();
        assert_eq!(t.clock(), 1);
        assert_eq!(t.arm_clock(true), 0);
        assert_eq!(t.set_time(25, 1000, true, 1100, 0), Ok((10, 0)));
        assert_eq!(t.clock(), 0);
        assert_eq!(t.read(1101), Ok(1));
    }

    #[test]
    fn semaphore_and_saturation() {
        let mut c = Counter::event(1, true);
        c.write(MAX_COUNTER - 1).unwrap();
        assert_eq!(c.write(1), Err(EAGAIN));
        assert_eq!(c.read(0), Ok(1));
        assert_eq!(c.write(1), Ok(()));
        assert_eq!(c.write(u64::MAX), Err(EINVAL));
    }
}
