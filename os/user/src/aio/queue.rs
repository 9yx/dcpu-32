//! Request state and FIFO dispatch for one process.
use crate::{EAGAIN, EBUSY, ECANCELED, EINPROGRESS, EINVAL};

pub(crate) const CAPACITY: usize = 8;

#[derive(Debug, PartialEq, Eq)]
pub enum Cancellation {
    Canceled,
    Running,
    Done,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Target {
    pub(super) fd: i32,
    pub(super) description: u32,
}

enum State<Job> {
    Pending(Job),
    Running,
    Done(Result<usize, u32>),
}

struct Entry<Job> {
    key: usize,
    target: Target,
    order: u64,
    state: State<Job>,
}

pub(super) struct Queue<Job> {
    entries: [Option<Entry<Job>>; CAPACITY],
    order: u64,
}

impl<Job> Queue<Job> {
    pub(super) const fn new() -> Self {
        Self { entries: [const { None }; CAPACITY], order: 0 }
    }

    fn index(&self, key: usize) -> Result<usize, u32> {
        self.entries.iter().position(|entry| entry.as_ref().is_some_and(|entry| entry.key == key))
            .ok_or(EINVAL)
    }

    pub(super) fn check_submit(&self, key: usize) -> Result<usize, u32> {
        if key == 0 { return Err(EINVAL); }
        if self.index(key).is_ok() { return Err(EBUSY); }
        if self.order == u64::MAX { return Err(EAGAIN); }
        self.entries.iter().position(Option::is_none).ok_or(EAGAIN)
    }

    pub(super) fn check_batch(&self, keys: impl ExactSizeIterator<Item = usize> + Clone) -> Result<(), u32> {
        for (index, key) in keys.clone().enumerate() {
            if key == 0 || keys.clone().take(index).any(|earlier| earlier == key) || self.index(key).is_ok() {
                return Err(EINVAL);
            }
        }
        if self.entries.iter().filter(|entry| entry.is_none()).count() < keys.len()
            || self.order.checked_add(keys.len() as u64).is_none()
        {
            return Err(EAGAIN);
        }
        Ok(())
    }

    pub(super) fn submit(&mut self, slot: usize, key: usize, target: Target, job: Job) -> Result<(), u32> {
        let order = self.order.checked_add(1).ok_or(EAGAIN)?;
        self.entries[slot] = Some(Entry { key, target, order, state: State::Pending(job) });
        self.order = order;
        Ok(())
    }

    pub(super) fn fail_submission(&mut self, slot: usize, key: usize, error: u32) {
        self.entries[slot] = Some(Entry {
            key,
            target: Target { fd: -1, description: 0 },
            order: 0,
            state: State::Done(Err(error)),
        });
    }

    pub(super) fn start(&mut self) -> Option<(usize, Job)> {
        let entry = self.entries.iter_mut().flatten()
            .filter(|entry| matches!(entry.state, State::Pending(_)))
            .min_by_key(|entry| entry.order)?;
        let State::Pending(job) = core::mem::replace(&mut entry.state, State::Running) else {
            unreachable!();
        };
        Some((entry.key, job))
    }

    pub(super) fn finish(&mut self, key: usize, result: Result<usize, u32>) {
        let slot = self.index(key).expect("running request remains in the queue");
        let entry = self.entries[slot].as_mut().unwrap();
        assert!(matches!(entry.state, State::Running));
        entry.state = State::Done(result);
    }

    pub(super) fn status(&self, key: usize) -> Result<u32, u32> {
        let entry = self.entries[self.index(key)?].as_ref().unwrap();
        Ok(match entry.state {
            State::Pending(_) | State::Running => EINPROGRESS,
            State::Done(result) => result.err().unwrap_or(0),
        })
    }

    pub(super) fn take(&mut self, key: usize) -> Result<Result<usize, u32>, u32> {
        let slot = self.index(key)?;
        let State::Done(result) = self.entries[slot].as_ref().unwrap().state else {
            return Err(EINPROGRESS);
        };
        self.entries[slot] = None;
        Ok(result)
    }

    pub(super) fn cancel_matching(
        &mut self, matches: impl Fn(usize, Target) -> bool, mut release: impl FnMut(Job),
    ) -> Cancellation {
        let mut outcome = Cancellation::Done;
        for entry in self.entries.iter_mut().flatten().filter(|entry| matches(entry.key, entry.target)) {
            match entry.state {
                State::Running => outcome = Cancellation::Running,
                State::Done(_) => (),
                State::Pending(_) => {
                    let State::Pending(job) =
                        core::mem::replace(&mut entry.state, State::Done(Err(ECANCELED)))
                    else { unreachable!() };
                    release(job);
                    if outcome == Cancellation::Done {
                        outcome = Cancellation::Canceled;
                    }
                }
            }
        }
        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: Target = Target { fd: 3, description: 1 };

    #[test]
    fn dispatches_in_submission_order_across_slot_reuse() {
        let mut queue = Queue::new();
        for key in 1..=CAPACITY {
            let slot = queue.check_submit(key).unwrap();
            queue.submit(slot, key, FILE, key * 10).unwrap();
        }
        assert_eq!(queue.check_submit(1), Err(EBUSY));
        assert_eq!(queue.check_submit(CAPACITY + 1), Err(EAGAIN));
        assert_eq!(queue.start(), Some((1, 10)));
        assert_eq!(queue.status(1), Ok(EINPROGRESS));
        assert_eq!(queue.take(1), Err(EINPROGRESS));
        queue.finish(1, Ok(10));
        assert_eq!(queue.take(1), Ok(Ok(10)));
        assert_eq!(queue.take(1), Err(EINVAL));
        let slot = queue.check_submit(1).unwrap();
        queue.submit(slot, 1, FILE, 99).unwrap();
        assert_eq!(queue.start(), Some((2, 20)));
        assert_eq!(queue.cancel_matching(|key, _| key == 2, |_| panic!()), Cancellation::Running);
        assert_eq!(queue.cancel_matching(|key, _| key == 3, |job| assert_eq!(job, 30)), Cancellation::Canceled);
        assert_eq!(queue.cancel_matching(|key, _| key == 3, |_| panic!()), Cancellation::Done);
        assert_eq!(queue.status(3), Ok(ECANCELED));
        assert_eq!(queue.take(3), Ok(Err(ECANCELED)));
        for key in 4..=CAPACITY {
            assert_eq!(queue.start(), Some((key, key * 10)));
        }
        assert_eq!(queue.start(), Some((1, 99)));
        assert_eq!(queue.start(), None);
    }

    #[test]
    fn cancels_pending_requests_on_the_selected_fd_and_description() {
        let mut queue = Queue::new();
        let reopened = Target { description: 2, ..FILE };
        let duplicate = Target { fd: 4, ..FILE };
        for (key, target) in [(1, FILE), (2, FILE), (3, reopened), (4, duplicate), (5, FILE)] {
            let slot = queue.check_submit(key).unwrap();
            queue.submit(slot, key, target, key).unwrap();
        }
        assert_eq!(queue.start(), Some((1, 1)));
        let mut dropped = 0;
        let result = queue.cancel_matching(|_, target| target == FILE, |job| dropped |= 1 << job);
        assert_eq!(result, Cancellation::Running);
        assert_eq!(dropped, (1 << 2) | (1 << 5));
        assert_eq!(queue.take(2), Ok(Err(ECANCELED)));
        assert_eq!(queue.take(5), Ok(Err(ECANCELED)));
        assert_eq!(queue.start(), Some((3, 3)));
        assert_eq!(queue.start(), Some((4, 4)));
    }
}
