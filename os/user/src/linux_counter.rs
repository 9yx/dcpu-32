//! Standalone state for Linux `eventfd` and `timerfd` descriptors.
//!
//! The broker owns descriptor lifetime and wakeups. This module only keeps the
//! counter or timer state, so its rules can be tested on the host. Times are
//! microseconds on the clock selected by the caller.

use crate::{
    linux_events::{TFD_TIMER_ABSTIME, TFD_TIMER_CANCEL_ON_SET},
    EAGAIN, ECANCELED, EINVAL, EOVERFLOW,
};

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
        cancel_generation: Option<u64>,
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
            cancel_generation: None,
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
    pub(crate) fn poll(&self, now: u64, generation: u64) -> i16 {
        use crate::poll::{POLLIN, POLLOUT};
        match self {
            Self::Event { count, .. } => {
                i16::from(*count != 0) * POLLIN | i16::from(*count < MAX_COUNTER) * POLLOUT
            }
            Self::Timer {
                deadline,
                cancel_generation,
                ..
            } => {
                i16::from(
                    cancel_generation.is_some_and(|armed| armed != generation)
                        || deadline.is_some_and(|d| now >= d),
                ) * POLLIN
            }
        }
    }
    pub(crate) fn read(&mut self, now: u64, generation: u64) -> Result<u64, u32> {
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
                deadline,
                interval,
                cancel_generation,
                ..
            } => {
                if cancel_generation.is_some_and(|armed| armed != generation) {
                    *cancel_generation = Some(generation);
                    if deadline.is_some_and(|d| d <= now) {
                        *deadline = None;
                    }
                    return Err(ECANCELED);
                }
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
        (start_now, generation): (u64, u64),
        flags: u32,
        first: u64,
        period: u64,
    ) -> Result<(u64, u64), u32> {
        let absolute = flags & TFD_TIMER_ABSTIME != 0;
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
            cancel_generation,
            ..
        } = self
        else {
            return Err(EINVAL);
        };
        *armed_clock = selected;
        *deadline = new;
        *interval = period;
        let cancelable = selected == 0 && flags & TFD_TIMER_CANCEL_ON_SET != 0;
        let canceled = cancelable && cancel_generation.is_some_and(|armed| armed != generation);
        if first != 0 || !canceled {
            *cancel_generation = cancelable.then_some(generation);
        }
        // Linux installs a nonzero replacement before reporting an unread cancellation.
        if first != 0 && canceled {
            Err(ECANCELED)
        } else {
            Ok(old)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timer_expirations_and_atomic_rearm() {
        let mut t = Counter::timer(1).unwrap();
        assert_eq!(
            t.set_time(50, (50, 0), TFD_TIMER_ABSTIME, 20, 10),
            Ok((0, 0))
        );
        assert_eq!(t.get_time(52), Ok((8, 10)));
        assert_eq!(t.read(52, 0), Ok(4));
        assert_eq!(t.set_time(52, (52, 0), 0, u64::MAX, 0), Err(EOVERFLOW));
        assert_eq!(t.read(60, 0), Ok(1));
        assert_eq!(t.set_time(61, (61, 0), 0, 0, 0), Ok((9, 10)));
    }
    #[test]
    fn relative_realtime_timers_follow_elapsed_time() {
        let mut t = Counter::timer(0).unwrap();
        assert_eq!(t.arm_clock(false), 1);
        t.set_time(20, (20, 0), 0, 15, 0).unwrap();
        assert_eq!(t.clock(), 1);
        assert_eq!(t.arm_clock(true), 0);
        assert_eq!(
            t.set_time(25, (1000, 0), TFD_TIMER_ABSTIME, 1100, 0),
            Ok((10, 0))
        );
        assert_eq!(t.clock(), 0);
        assert_eq!(t.read(1101, 0), Ok(1));
    }

    #[test]
    fn clock_steps_wake_cancelable_realtime_timers_and_rearm_reports_unread_cancellation() {
        let flags = TFD_TIMER_ABSTIME | TFD_TIMER_CANCEL_ON_SET;
        let mut t = Counter::timer(0).unwrap();
        t.set_time(50, (50, 2), flags, 100, 10).unwrap();
        assert_eq!(t.poll(20, 3), crate::poll::POLLIN);
        assert_eq!(t.read(20, 3), Err(ECANCELED));
        assert_eq!(t.poll(20, 3), 0);
        assert_eq!(t.read(20, 3), Err(EAGAIN));
        assert_eq!(t.set_time(10, (10, 4), flags, 60, 0), Err(ECANCELED));
        assert_eq!(t.read(60, 4), Ok(1));
        t.set_time(60, (60, 4), TFD_TIMER_CANCEL_ON_SET, 20, 0)
            .unwrap();
        assert_eq!(t.read(61, 5), Err(EAGAIN));
    }

    #[test]
    fn semaphore_and_saturation() {
        let mut c = Counter::event(1, true);
        c.write(MAX_COUNTER - 1).unwrap();
        assert_eq!(c.write(1), Err(EAGAIN));
        assert_eq!(c.read(0, 0), Ok(1));
        assert_eq!(c.write(1), Ok(()));
        assert_eq!(c.write(u64::MAX), Err(EINVAL));
    }
}
